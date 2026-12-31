//! Interoperability with TP-Link Easy Smart switches.
//!
//! Decode the record area of an already unpacked read reply. Collect the
//! entire iterator to check framing before using any values.
//!
//! ```
//! use tplink_easy_smart::{records, Reading};
//!
//! let payload = [
//!     0x35, 0x00, 0, 10, 9, 196, 0, 10, 9, 196, 0, 91, 9, 105,
//!     0xff, 0xff, 0, 0,
//! ];
//! let rows = records(&payload).collect::<Result<Vec<_>, _>>()?;
//! let Reading::Budget { used_dw, .. } = rows[0].reading()? else {
//!     panic!("expected a PoE budget");
//! };
//! assert_eq!(used_dw, 91); // 9.1 W
//! # Ok::<(), tplink_easy_smart::DecodeError>(())
//! ```

use std::fmt;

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

/// Errors contain only metadata about the record.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[non_exhaustive]
pub enum DecodeError {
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
        write!(f, "invalid Easy Smart record data ({self:?})")
    }
}

impl std::error::Error for DecodeError {}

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
            _ => Reading::Other(self),
        })
    }
}
