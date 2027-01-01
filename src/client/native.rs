//! Legacy TP-Link session compatibility. See THIRD-PARTY-NOTICES.md.
//! Keep these operations private to the documented switch profiles.

use super::{Error, SessionProtection};
use rsa::{BoxedUint, PublicKey, hazmat::rsa_encrypt};
use zeroize::Zeroizing;

// Public big-endian device parameters published by tplink-escp 0.3.0.
const SMALL: [u8; 8] = [0xb3, 0xfa, 0xb9, 0xd6, 0x64, 0x6d, 0x4e, 0xbf];
const BIG: [u8; 128] = [
    0xe5, 0xdd, 0xbb, 0x5f, 0x41, 0x34, 0x29, 0x37, 0xaa, 0x6d, 0xb4, 0xe4, 0xab, 0xe1, 0x45, 0x25,
    0x1a, 0x91, 0x31, 0xb2, 0x98, 0x3b, 0xc9, 0xca, 0x3f, 0xf6, 0xe2, 0x28, 0xc5, 0xc5, 0x4d, 0xa4,
    0x60, 0xa2, 0x32, 0xea, 0xe9, 0x7d, 0x5c, 0x90, 0x12, 0xe7, 0xd1, 0x16, 0x69, 0xeb, 0x70, 0x03,
    0xf6, 0xa6, 0x52, 0x64, 0xf1, 0x16, 0x29, 0x4b, 0xd6, 0xc7, 0x89, 0x7c, 0x62, 0xd2, 0x93, 0x7d,
    0xc5, 0xeb, 0x0d, 0x3f, 0x04, 0x42, 0x51, 0xba, 0x40, 0xf4, 0xe2, 0x4e, 0x41, 0x1c, 0x5f, 0x6c,
    0x7b, 0x66, 0x95, 0x94, 0x03, 0x4b, 0x22, 0x88, 0xf7, 0x2f, 0x16, 0x10, 0x52, 0x34, 0x4c, 0x18,
    0xf9, 0x4a, 0x33, 0xfb, 0x90, 0xac, 0xf9, 0xb1, 0xd9, 0xba, 0x98, 0x47, 0x33, 0xa2, 0xd7, 0x60,
    0xdb, 0xd7, 0xc5, 0xba, 0x8c, 0x87, 0xac, 0xa2, 0x81, 0x19, 0x7e, 0x7b, 0xe7, 0xcc, 0x1a, 0x1d,
];

/// Choose the public device parameter and length convention explicitly.
/// Selection never triggers negotiation, fallback or a network request.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub enum OfferFormat {
    /// escp-go's short profile. Advertise only significant 16-bit words.
    GoShort,
    /// tplink-escp's short profile. Always advertise four words.
    FixedShort,
    /// tplink-escp's long profile. Always advertise 64 words.
    FixedLong,
}

/// A single-use provider for legacy ESCP interoperability. Use only on
/// an isolated management network. The protocol lacks message integrity.
/// Supply a fresh instance to [super::TokenlessReader::open] or
/// [super::Session::login_protected] for the corresponding device.
///
/// ```
/// use tplink_easy_smart::client::{
///     Client, Device, Error, NativeProtection, OfferFormat, TokenlessReader,
/// };
/// use std::time::Duration;
///
/// async fn open(client: &mut Client<'_>, device: Device)
///     -> Result<TokenlessReader<'static>, Error>
/// {
///     let provider = NativeProtection::new(OfferFormat::GoShort)?;
///     TokenlessReader::open(client, device, provider, Duration::from_secs(3)).await
/// }
/// ```
pub struct NativeProtection {
    offer: Zeroizing<Vec<u8>>,
    state: Box<Zeroizing<[u8; 8]>>,
}

impl NativeProtection {
    /// Prepare the offer and per-packet state locally. Only ASCII letters
    /// and digits are accepted from the system random generator.
    pub fn new(format: OfferFormat) -> Result<Self, Error> {
        let mut key = Zeroizing::new([0u8; 8]);
        let mut random = Zeroizing::new([0u8; 32]);
        let mut remaining = key.iter_mut();
        while remaining.len() > 0 {
            getrandom::fill(&mut *random).map_err(|_| Error::ProtectionFailed)?;
            for byte in random.iter().filter(|b| b.is_ascii_alphanumeric()) {
                let Some(slot) = remaining.next() else { break };
                *slot = *byte;
            }
        }
        Self::prepare(format, &key)
    }

    fn prepare(format: OfferFormat, key: &[u8; 8]) -> Result<Self, Error> {
        let offer = setup(format, key)?;
        // escp-go rc4State with the switch's eight-entry session state.
        // The session alphabet is ASCII, so signed and unsigned bytes agree.
        let mut state = Box::new(Zeroizing::new(std::array::from_fn(|i| i as u8)));
        let mut j = 0;
        for (i, &byte) in key.iter().enumerate() {
            j = (j + usize::from(state[i]) + usize::from(byte)) % state.len();
            state.swap(i, j);
        }
        Ok(Self { offer, state })
    }
}

impl SessionProtection for NativeProtection {
    fn setup_value(&self) -> &[u8] {
        &self.offer
    }

    fn transform(&self, packet: &mut [u8]) -> bool {
        // escp-go RC4Session starts from the same initial state for each
        // datagram. RustCrypto's standard RC4 uses a different state size.
        let mut state = self.state.as_ref().clone();
        let n = state.len();
        let (mut i, mut j) = (0, 0);
        for byte in packet {
            i = (i + 1) % n;
            j = (j + usize::from(state[i])) % n;
            state.swap(i, j);
            *byte ^= state[usize::from(state[i] + state[j]) % n];
        }
        true
    }
}

fn setup(format: OfferFormat, key: &[u8; 8]) -> Result<Zeroizing<Vec<u8>>, Error> {
    let modulus: &[u8] = match format {
        OfferFormat::GoShort | OfferFormat::FixedShort => &SMALL,
        OfferFormat::FixedLong => &BIG,
    };
    let bits = modulus.len() * 8;
    let n = BoxedUint::from_be_slice(modulus, bits as u32).map_err(|_| Error::ProtectionFailed)?;
    let message = Zeroizing::new(
        BoxedUint::from_le_slice(key, bits as u32).map_err(|_| Error::ProtectionFailed)?,
    );
    if *message >= n {
        return Err(Error::ProtectionFailed);
    }
    // This legacy protocol specifies a raw public operation on a fixed
    // device parameter. No caller-supplied key, size or exponent is accepted.
    let public = PublicKey::new_with_size_limits(n, BoxedUint::from(65537u32), bits..=bits)
        .map_err(|_| Error::ProtectionFailed)?;
    let ciphertext =
        Zeroizing::new(rsa_encrypt(&public, &message).map_err(|_| Error::ProtectionFailed)?);
    let mut value = Zeroizing::new(vec![0; 2 + modulus.len()]);
    let bytes = Zeroizing::new(ciphertext.to_le_bytes());
    value[2..].copy_from_slice(&bytes);
    let mut words = modulus.len() / 2;
    if format == OfferFormat::GoShort {
        while words > 1 && value[2 * words..=2 * words + 1] == [0, 0] {
            words -= 1;
        }
    }
    value[1] = words as u8;
    Ok(value)
}

#[cfg(test)]
mod tests {
    use super::*;

    // Noncredential vectors produced by tplink-escp 0.3.0. escp-go
    // v0.11.0 independently agreed on the short offer and both packets.
    // See docs/transport.md for the exact inputs.
    const SHORT_OFFER: [u8; 10] = [0x00, 0x04, 0x9e, 0x57, 0xe9, 0x13, 0xf2, 0xc7, 0x20, 0x46];
    const LONG_OFFER: [u8; 130] = [
        0x00, 0x40, 0x38, 0x46, 0x69, 0x9c, 0x77, 0xb1, 0x1a, 0xc4, 0xbf, 0x89, 0x90, 0x57, 0x4f,
        0x5d, 0x34, 0xfa, 0x4a, 0x8d, 0x68, 0x09, 0xef, 0xf0, 0x2e, 0x63, 0xc9, 0xa3, 0x76, 0x5a,
        0xb7, 0x4f, 0xb3, 0x2d, 0x2e, 0x8c, 0x65, 0x59, 0x38, 0x89, 0xc4, 0xc0, 0xf6, 0xd2, 0xfb,
        0xc2, 0x07, 0x55, 0x79, 0x6f, 0x7a, 0xe1, 0x5b, 0x35, 0xba, 0xab, 0xab, 0x84, 0xf1, 0xd2,
        0x50, 0x29, 0x09, 0x61, 0x75, 0x49, 0x0c, 0xc1, 0x20, 0x63, 0x5d, 0x90, 0x85, 0x68, 0xbb,
        0xd3, 0x99, 0x89, 0xe0, 0x6d, 0x8b, 0xb6, 0xc7, 0xb7, 0x5a, 0xd7, 0x5a, 0xd1, 0xf2, 0x8e,
        0xe7, 0x4d, 0xa5, 0x48, 0xe5, 0x9d, 0x1c, 0xea, 0x18, 0x19, 0x48, 0x73, 0xa0, 0xbc, 0x02,
        0xf9, 0x64, 0xed, 0x26, 0x29, 0x59, 0xc2, 0xf0, 0x9c, 0x6e, 0xcc, 0x99, 0x3e, 0x01, 0x8a,
        0x4a, 0xb0, 0x17, 0x98, 0xd9, 0x2d, 0x9f, 0xd9, 0x9c, 0x38,
    ];
    const GET: [u8; 40] = [
        0x01, 0x01, 0x02, 0x00, 0x00, 0x00, 0x00, 0x02, 0x02, 0x00, 0x00, 0x00, 0x00, 0x01, 0x00,
        0x03, 0x00, 0x00, 0x00, 0x00, 0x00, 0x28, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00,
        0x00, 0x00, 0x10, 0x00, 0x00, 0x00, 0xff, 0xff, 0x00, 0x00,
    ];
    const ACK: [u8; 36] = [
        0x01, 0x04, 0x02, 0x00, 0x00, 0x00, 0x00, 0x02, 0x02, 0x00, 0x00, 0x00, 0x00, 0x01, 0x00,
        0x03, 0x00, 0x00, 0x10, 0x02, 0x00, 0x24, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00,
        0x00, 0x00, 0xff, 0xff, 0x00, 0x00,
    ];
    const GET_WIRE: [u8; 40] = [
        0x04, 0x05, 0x05, 0x06, 0x06, 0x04, 0x04, 0x05, 0x03, 0x00, 0x01, 0x02, 0x00, 0x03, 0x06,
        0x06, 0x03, 0x06, 0x07, 0x03, 0x00, 0x2e, 0x04, 0x03, 0x03, 0x06, 0x07, 0x01, 0x06, 0x00,
        0x05, 0x01, 0x13, 0x01, 0x02, 0x07, 0xf9, 0xfd, 0x02, 0x07,
    ];
    const ACK_WIRE: [u8; 36] = [
        0x04, 0x00, 0x05, 0x06, 0x06, 0x04, 0x04, 0x05, 0x03, 0x00, 0x01, 0x02, 0x00, 0x03, 0x06,
        0x06, 0x03, 0x06, 0x17, 0x01, 0x00, 0x22, 0x04, 0x03, 0x03, 0x06, 0x07, 0x01, 0x06, 0x00,
        0x05, 0x01, 0xfc, 0xfe, 0x02, 0x07,
    ];

    #[test]
    fn independent_offers_and_complete_datagrams() {
        let fixture = std::array::from_fn(|i| i as u8);
        for (format, expected) in [
            (OfferFormat::FixedShort, SHORT_OFFER.as_slice()),
            (OfferFormat::FixedLong, LONG_OFFER.as_slice()),
            (OfferFormat::GoShort, SHORT_OFFER.as_slice()),
        ] {
            let provider = NativeProtection::prepare(format, &fixture).unwrap();
            assert!(provider.setup_value() == expected);
            let mut request = GET;
            assert!(provider.transform(&mut request));
            assert!(request == GET_WIRE);
            let mut response = ACK_WIRE;
            assert!(provider.transform(&mut response));
            assert!(response == ACK);
        }
    }

    #[test]
    fn short_profiles_differ_on_significant_word_count() {
        // All-zero synthetic input makes the reference framing difference
        // deterministic. Real session material never contains NUL bytes.
        let go = setup(OfferFormat::GoShort, &[0; 8]).unwrap();
        let fixed = setup(OfferFormat::FixedShort, &[0; 8]).unwrap();
        assert_eq!((go.len(), fixed.len()), (10, 10));
        assert_eq!((go[1], fixed[1]), (1, 4));
        assert!(go[2..] == fixed[2..]);
    }
}
