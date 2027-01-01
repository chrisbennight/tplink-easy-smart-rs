//! Interoperability with TP-Link Easy Smart switches.
//!
//! Match an unpacked read reply to the request and decode its PoE budget.
//! Use [`records`] directly if you already separated the record area.
//!
//! ```
//! use tplink_easy_smart::{ReadReply, Reading};
//!
//! let packet = [
//!     1, 2, 2, 0, 0, 0, 0, 1, 2, 0, 0, 0, 0, 2, 0, 7,
//!     0, 0, 0, 0, 0, 50, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0,
//!     0x35, 0x00, 0, 10, 9, 196, 0, 10, 9, 196, 0, 91, 9, 105,
//!     0xff, 0xff, 0, 0,
//! ];
//! let reply = ReadReply::parse(&packet, 7, Some([2, 0, 0, 0, 0, 1]))?;
//! let Reading::Budget { used_dw, .. } = reply.records[0].reading()? else {
//!     panic!("expected a PoE budget");
//! };
//! assert_eq!(used_dw, 91); // 9.1 W
//! # Ok::<(), tplink_easy_smart::DecodeError>(())
//! ```

use std::fmt;

pub mod account;
pub mod firmware;
pub mod maintenance;
pub mod poe;
pub mod profile;
pub mod switching;
pub mod system;

/// A borrowed type-length-value record. Repeated types retain their order.
#[derive(Clone, Copy, PartialEq, Eq)]
pub struct Record<'a> {
    pub kind: u16,
    pub value: &'a [u8],
}

// A record can contain sensitive configuration data.
impl fmt::Debug for Record<'_> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Record")
            .field("kind", &self.kind)
            .field("length", &self.value.len())
            .finish()
    }
}

/// Errors contain only metadata about the reply or record.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[non_exhaustive]
pub enum DecodeError {
    TruncatedReplyHeader,
    UnsupportedVersion(u8),
    UnexpectedOperation(u8),
    ReplyLength {
        declared: u16,
        actual: usize,
    },
    SequenceMismatch,
    SwitchMismatch,
    MoreFragments,
    DeviceError(i32),
    UnexpectedSessionStatus(i32),
    MissingTerminator,
    InvalidTerminator,
    TruncatedHeader,
    TruncatedValue {
        kind: u16,
        declared: u16,
        available: usize,
    },
    UnexpectedLength {
        kind: u16,
        expected: usize,
        actual: usize,
    },
}

impl fmt::Display for DecodeError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "Easy Smart decode error ({self:?})")
    }
}

impl std::error::Error for DecodeError {}

/// A successful single-packet reply with framing checked for every record.
/// Values borrow the input packet. Interpret individual records with [`Record::reading`].
#[derive(Debug, PartialEq, Eq)]
pub struct ReadReply<'a> {
    pub switch_mac: [u8; 6],
    pub host_mac: [u8; 6],
    pub sequence: u16,
    pub records: Vec<Record<'a>>,
}

impl<'a> ReadReply<'a> {
    /// Pass the unpacked packet without padding and the request sequence.
    /// Use `None` for discovery to accept any switch, or supply the expected MAC.
    /// Both operations share reply code 2. The caller checks the network source.
    ///
    /// Only use this for operations known to fit one packet. A nonzero fragment
    /// field is rejected, but a final fragment alone looks like a whole reply.
    pub fn parse(
        packet: &'a [u8],
        expected_sequence: u16,
        expected_switch: Option<[u8; 6]>,
    ) -> Result<Self, DecodeError> {
        Self::parse_for(
            packet,
            expected_sequence,
            expected_switch,
            wire::ReplyKind::Read,
        )
    }

    fn parse_for(
        packet: &'a [u8],
        expected_sequence: u16,
        expected_switch: Option<[u8; 6]>,
        kind: wire::ReplyKind,
    ) -> Result<Self, DecodeError> {
        let (h, payload) = packet
            .split_first_chunk::<32>()
            .ok_or(DecodeError::TruncatedReplyHeader)?;
        if h[0] != 1 {
            return Err(DecodeError::UnsupportedVersion(h[0]));
        }
        if h[1] != kind.operation() {
            return Err(DecodeError::UnexpectedOperation(h[1]));
        }
        let declared = u16::from_be_bytes([h[20], h[21]]);
        if usize::from(declared) != packet.len() {
            return Err(DecodeError::ReplyLength {
                declared,
                actual: packet.len(),
            });
        }
        let sequence = u16::from_be_bytes([h[14], h[15]]);
        if sequence != expected_sequence {
            return Err(DecodeError::SequenceMismatch);
        }
        let mut switch_mac = [0; 6];
        switch_mac.copy_from_slice(&h[2..8]);
        if expected_switch.is_some_and(|mac| mac != switch_mac) {
            return Err(DecodeError::SwitchMismatch);
        }
        if h[22..24] != [0, 0] && kind != wire::ReplyKind::Backup {
            return Err(DecodeError::MoreFragments);
        }
        let records = records(payload).collect::<Result<_, _>>()?;
        let code = i32::from_be_bytes([h[16], h[17], h[18], h[19]]);
        if kind == wire::ReplyKind::SessionControl {
            if code != 4098 {
                return Err(DecodeError::UnexpectedSessionStatus(code));
            }
        } else if code != 0 {
            return Err(DecodeError::DeviceError(code));
        }
        let mut host_mac = [0; 6];
        host_mac.copy_from_slice(&h[8..14]);
        Ok(Self {
            switch_mac,
            host_mac,
            sequence,
            records,
        })
    }
}

/// Iterate over a decoded payload excluding its message header and padding.
///
/// The final four bytes must be the empty 0xffff record. A framing error
/// ends iteration. Stopping early leaves the remaining bytes unchecked.
pub fn records(payload: &[u8]) -> impl Iterator<Item = Result<Record<'_>, DecodeError>> {
    let mut remaining = Some(payload);
    std::iter::from_fn(move || {
        let payload = remaining.take()?;
        let Some((header, rest)) = payload.split_first_chunk::<4>() else {
            return Some(Err(if payload.is_empty() {
                DecodeError::MissingTerminator
            } else {
                DecodeError::TruncatedHeader
            }));
        };
        let kind = u16::from_be_bytes([header[0], header[1]]);
        let declared = u16::from_be_bytes([header[2], header[3]]);
        if kind == u16::MAX {
            return (declared != 0 || !rest.is_empty())
                .then_some(Err(DecodeError::InvalidTerminator));
        }
        let Some((value, tail)) = rest.split_at_checked(usize::from(declared)) else {
            return Some(Err(DecodeError::TruncatedValue {
                kind,
                declared,
                available: rest.len(),
            }));
        };
        remaining = Some(tail);
        Some(Ok(Record { kind, value }))
    })
}

/// Readings keep device codes unchanged, including unknown codes. Power is
/// in deciwatts (dw), voltage in decivolts (dv) and current in milliamps (ma).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[non_exhaustive]
pub enum Reading<'a> {
    Ethernet {
        port: u8,
        admin_state: u8,
        link_speed_code: u8,
        tx_good: u32,
        tx_bad: u32,
        rx_good: u32,
        rx_bad: u32,
    },
    Budget {
        limit_dw: u16,
        minimum_dw: u16,
        maximum_dw: u16,
        used_dw: u16,
        remaining_dw: u16,
    },
    PortPower {
        port: u8,
        admin_state: u8,
        priority: u8,
        limit_code: u16,
        power_dw: u16,
        current_ma: u16,
        voltage_dv: u16,
        device_class_code: u16,
        delivery_state: u8,
    },
    Recovery {
        enabled: poe::Setting,
    },
    PortRecovery(poe::PortRecovery),
    Extend {
        port: u8,
        enabled: poe::Setting,
    },
    Switching(switching::Switching<'a>),
    System(system::System<'a>),
    Other(Record<'a>),
}

impl<'a> Record<'a> {
    /// Interpret a read reply. Other operations can reuse these types with
    /// different layouts. The raw record remains available on a length error.
    pub fn reading(self) -> Result<Reading<'a>, DecodeError> {
        let v = self.value;
        let check = |expected| {
            if v.len() == expected {
                Ok(())
            } else {
                Err(DecodeError::UnexpectedLength {
                    kind: self.kind,
                    expected,
                    actual: v.len(),
                })
            }
        };
        let word = |i: usize| u16::from_be_bytes([v[i], v[i + 1]]);
        let count = |i: usize| u32::from_be_bytes([v[i], v[i + 1], v[i + 2], v[i + 3]]);
        Ok(match self.kind {
            1..=15 => Reading::System(system::decode(self)?),
            0x3500 => {
                check(10)?;
                Reading::Budget {
                    limit_dw: word(0),
                    minimum_dw: word(2),
                    maximum_dw: word(4),
                    used_dw: word(6),
                    remaining_dw: word(8),
                }
            }
            0x3600 => {
                check(14)?;
                Reading::PortPower {
                    port: v[0],
                    admin_state: v[1],
                    priority: v[2],
                    limit_code: word(3),
                    power_dw: word(5),
                    current_ma: word(7),
                    voltage_dv: word(9),
                    device_class_code: word(11),
                    delivery_state: v[13],
                }
            }
            0x3700 => {
                check(1)?;
                Reading::Recovery {
                    enabled: v[0].into(),
                }
            }
            0x3800 => {
                check(20)?;
                Reading::PortRecovery(poe::PortRecovery {
                    port: v[0],
                    target: [v[1], v[2], v[3], v[4]].into(),
                    startup_secs: word(5),
                    interval_secs: word(7),
                    failure_threshold: word(9),
                    break_secs: word(11),
                    failures: word(13),
                    reboots: word(15),
                    total_pings: word(17),
                    enabled: v[19].into(),
                })
            }
            0x3900 => {
                check(2)?;
                Reading::Extend {
                    port: v[0],
                    enabled: v[1].into(),
                }
            }
            0x4000 => {
                check(19)?;
                Reading::Ethernet {
                    port: v[0],
                    admin_state: v[1],
                    link_speed_code: v[2],
                    tx_good: count(3),
                    tx_bad: count(7),
                    rx_good: count(11),
                    rx_bad: count(15),
                }
            }
            _ => return switching::decode(self),
        })
    }
}

pub mod client;
mod wire;
