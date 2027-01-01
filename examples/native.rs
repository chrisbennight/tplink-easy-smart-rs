//! Exercise the native provider offline. No credentials, static protocol
//! configuration, runtime, or socket are needed for this example.
use tplink_easy_smart::client::{Error, NativeProtection, OfferFormat, SessionProtection};

fn main() -> Result<(), Error> {
    let provider = NativeProtection::new(OfferFormat::GoShort)?;
    assert_eq!(provider.setup_value().len(), 10);

    // Synthetic version 1 GET for the port table, including its end marker.
    let packet = [
        1, 1, 2, 0, 0, 0, 0, 2, 2, 0, 0, 0, 0, 1, 0, 3, 0, 0, 0, 0, 0, 40, 0, 0, 0, 0, 0, 0, 0, 0,
        0, 0, 0x10, 0, 0, 0, 255, 255, 0, 0,
    ];
    let mut datagram = packet;
    assert!(provider.transform(&mut datagram));
    assert!(provider.transform(&mut datagram));
    assert!(datagram == packet);
    Ok(())
}
