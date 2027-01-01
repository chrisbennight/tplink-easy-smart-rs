use crate::Record;
use rc4::{KeyInit, Rc4, StreamCipher};
use std::io;

#[derive(Clone, Copy, PartialEq, Eq)]
pub(crate) enum ReplyKind {
    Read,
    Ack,
    Backup,
    SessionControl,
}

impl ReplyKind {
    pub(crate) fn operation(self) -> u8 {
        match self {
            Self::Read => 2,
            Self::Ack | Self::Backup | Self::SessionControl => 4,
        }
    }
}

// Maximum IPv4 UDP payload with a minimal IP header.
const MAX_PACKET: usize = 65_535 - 20 - 8;

pub(crate) fn validate(records: &[Record<'_>]) -> io::Result<usize> {
    let mut length = 36; // Header and end marker.
    for record in records {
        length += 4 + record.value.len();
        if record.kind == u16::MAX || length > MAX_PACKET {
            return Err(io::Error::new(
                io::ErrorKind::InvalidInput,
                "reserved record type or oversized UDP request",
            ));
        }
    }
    Ok(length)
}

pub(crate) fn request(
    switch: Option<[u8; 6]>,
    host: [u8; 6],
    sequence: u16,
    records: &[Record<'_>],
    token: u16,
    write: bool,
) -> io::Result<Vec<u8>> {
    // Reserve once so adding records cannot leave credential copies in
    // discarded allocations before the packet is wrapped.
    let mut bytes = Vec::with_capacity(validate(records)?);
    bytes.resize(32, 0);
    bytes[0] = 1;
    if let Some(mac) = switch {
        bytes[1] = if write { 3 } else { 1 };
        bytes[2..8].copy_from_slice(&mac);
    }
    bytes[8..14].copy_from_slice(&host);
    bytes[14..16].copy_from_slice(&sequence.to_be_bytes());
    bytes[26..28].copy_from_slice(&token.to_be_bytes());
    for record in records {
        bytes.extend(record.kind.to_be_bytes());
        bytes.extend((record.value.len() as u16).to_be_bytes());
        bytes.extend(record.value);
    }
    bytes.extend([0xff, 0xff, 0, 0]);
    let length = bytes.len() as u16;
    bytes[20..22].copy_from_slice(&length.to_be_bytes());
    Ok(bytes)
}

// Static ESCP starts a fresh stream for each datagram in either direction.
pub(crate) fn apply_static(key: &[u8], packet: &mut [u8]) -> io::Result<()> {
    let mut cipher = Rc4::new_from_slice(key)
        .map_err(|_| io::Error::new(io::ErrorKind::InvalidInput, "invalid static key length"))?;
    cipher.apply_keystream(packet);
    Ok(())
}
