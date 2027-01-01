//! Ethernet, multicast, VLAN and traffic settings in unpacked read replies.
//! Port masks use bit zero for port 1. Unknown numeric codes are preserved.

mod change;
pub use change::{Change, ChangeError, Management, PortUpdate, QosMode, Speed, Storm};

use crate::{DecodeError, Reading, Record};
use std::net::Ipv4Addr;

/// Request one table at a time. A reply can include related records.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[non_exhaustive]
#[repr(u16)]
pub enum Query {
    Ports = 0x1000,
    Snooping = 0x1100,
    ReportSuppression = 0x1102,
    MulticastGroups = 0x1101,
    Aggregation = 0x1200,
    MtuVlan = 0x2000,
    PortVlans = 0x2100,
    TaggedMode = 0x2200,
    TaggedVlans = 0x2201,
    PortVlanIds = 0x2202,
    TaggedManagement = 0x2208,
    QosMode = 0x3000,
    Priorities = 0x3001,
    Ingress = 0x3100,
    Egress = 0x3101,
    StormControl = 0x3200,
    Mirror = 0x4100,
    LoopPrevention = 0x4300,
}

impl Query {
    /// Construct an empty value for use with a read operation only.
    pub fn record(self) -> Record<'static> {
        Record {
            kind: self as u16,
            value: &[],
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct MulticastGroup {
    pub address: Ipv4Addr,
    pub vlan: u16,
    pub members: u32,
}

/// A single IGMP record may contain zero or more complete rows.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Groups<'a>(&'a [[u8; 10]]);

impl Groups<'_> {
    pub fn iter(&self) -> impl ExactSizeIterator<Item = MulticastGroup> {
        self.0
            .iter()
            .map(|&[a, b, c, d, v, w, i, j, k, l]| MulticastGroup {
                address: Ipv4Addr::new(a, b, c, d),
                vlan: u16::from_be_bytes([v, w]),
                members: u32::from_be_bytes([i, j, k, l]),
            })
    }
}

/// Decoded wire values. Flags use 0 and 1 on known devices.
/// For rate controls, models differ on whether the flag byte is meaningful.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[non_exhaustive]
pub enum Switching<'a> {
    Port {
        port: u8,
        admin_state: u8,
        group: u8,
        configured_speed: u8,
        link_speed: u8,
        configured_flow: u8,
        active_flow: u8,
    },
    Snooping(u8),
    MulticastGroups(Groups<'a>),
    ReportSuppression(u8),
    Aggregation {
        group: u8,
        members: u32,
    },
    MtuVlan {
        enabled: u8,
        uplink: u8,
    },
    PortVlanMode(u8),
    PortVlan {
        vlan: u8,
        members: u32,
    },
    PortVlanLimit(u8),
    TaggedMode(u8),
    TaggedVlan {
        vlan: u16,
        members: u32,
        tagged: u32,
        name: &'a [u8],
    },
    PortVlanId {
        port: u8,
        pvid: u16,
    },
    TaggedVlanLimit(u8),
    MtuManagement(u8),
    MtuManagementMask(u32),
    PortManagement(u8),
    PortManagementMask(u32),
    TaggedManagement(u8),
    ManagementVlan(u16),
    QosMode(u8),
    Priority {
        port: u8,
        priority: u8,
    },
    Ingress {
        port: u8,
        flag: u8,
        kbps: u32,
    },
    Egress {
        port: u8,
        flag: u8,
        kbps: u32,
    },
    StormControl {
        port: u8,
        flag: u8,
        unknown_unicast: u8,
        multicast: u8,
        broadcast: u8,
        kbps: u32,
    },
    Mirror {
        enabled: u8,
        destination: u8,
        ingress: u32,
        egress: u32,
    },
    LoopPrevention(u8),
}

pub(super) fn decode(r: Record<'_>) -> Result<Reading<'_>, DecodeError> {
    use Switching::*;
    let v = r.value;
    let wrong_length = |expected| DecodeError::UnexpectedLength {
        kind: r.kind,
        expected,
        actual: v.len(),
    };
    let exact = |expected| {
        if v.len() == expected {
            Ok(())
        } else {
            Err(wrong_length(expected))
        }
    };
    let code = || {
        exact(1)?;
        Ok(v[0])
    };
    let word = |i: usize| u16::from_be_bytes([v[i], v[i + 1]]);
    let dword = |i: usize| u32::from_be_bytes([v[i], v[i + 1], v[i + 2], v[i + 3]]);
    Ok(Reading::Switching(match r.kind {
        0x1000 => {
            exact(7)?;
            Port {
                port: v[0],
                admin_state: v[1],
                group: v[2],
                configured_speed: v[3],
                link_speed: v[4],
                configured_flow: v[5],
                active_flow: v[6],
            }
        }
        0x1100 => Snooping(code()?),
        0x1101 => {
            let (groups, tail) = v.as_chunks::<10>();
            if !tail.is_empty() {
                return Err(wrong_length(groups.len() * 10 + 10));
            }
            MulticastGroups(Groups(groups))
        }
        0x1102 => ReportSuppression(code()?),
        0x1200 => {
            exact(5)?;
            Aggregation {
                group: v[0],
                members: dword(1),
            }
        }
        0x2000 => {
            exact(2)?;
            MtuVlan {
                enabled: v[0],
                uplink: v[1],
            }
        }
        0x2100 => PortVlanMode(code()?),
        0x2101 => {
            exact(5)?;
            PortVlan {
                vlan: v[0],
                members: dword(1),
            }
        }
        0x2102 => PortVlanLimit(code()?),
        0x2200 => TaggedMode(code()?),
        0x2201 => {
            let text = v.get(10..).ok_or_else(|| wrong_length(10))?;
            TaggedVlan {
                vlan: word(0),
                members: dword(2),
                tagged: dword(6),
                name: text.split(|&b| b == 0).next().unwrap_or_default(),
            }
        }
        0x2202 => {
            exact(3)?;
            PortVlanId {
                port: v[0],
                pvid: word(1),
            }
        }
        0x2203 => TaggedVlanLimit(code()?),
        0x2204 => MtuManagement(code()?),
        0x2205 => {
            exact(4)?;
            MtuManagementMask(dword(0))
        }
        0x2206 => PortManagement(code()?),
        0x2207 => {
            exact(4)?;
            PortManagementMask(dword(0))
        }
        0x2208 => TaggedManagement(code()?),
        0x2209 => {
            exact(2)?;
            ManagementVlan(word(0))
        }
        0x3000 => QosMode(code()?),
        0x3001 => {
            exact(2)?;
            Priority {
                port: v[0],
                priority: v[1],
            }
        }
        0x3100 => {
            exact(6)?;
            Ingress {
                port: v[0],
                flag: v[1],
                kbps: dword(2),
            }
        }
        0x3101 => {
            exact(6)?;
            Egress {
                port: v[0],
                flag: v[1],
                kbps: dword(2),
            }
        }
        0x3200 => {
            exact(9)?;
            StormControl {
                port: v[0],
                flag: v[1],
                unknown_unicast: v[2],
                multicast: v[3],
                broadcast: v[4],
                kbps: dword(5),
            }
        }
        0x4100 => {
            exact(10)?;
            Mirror {
                enabled: v[0],
                destination: v[1],
                ingress: dword(2),
                egress: dword(6),
            }
        }
        0x4300 => LoopPrevention(code()?),
        _ => return Ok(Reading::Other(r)),
    }))
}
