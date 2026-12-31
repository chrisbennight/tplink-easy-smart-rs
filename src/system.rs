//! Device identity and management settings.
//!
//! ```
//! use tplink_easy_smart::{Reading, Record, system::{Query, System}};
//! let read = Query::Information.record();
//! assert_eq!(read.kind, 2);
//! let row = Record {kind: 1, value: b"DemoSwitch\0"};
//! assert_eq!(row.reading()?, Reading::System(System::Model(b"DemoSwitch")));
//! # Ok::<(), tplink_easy_smart::DecodeError>(())
//! ```

use crate::{DecodeError, ReadReply, Record};
use std::{fmt, net::Ipv4Addr};

/// Request one supported table or individual property. Discovery can
/// return additional fields that a direct query cannot retrieve.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[repr(u16)]
pub enum Query {
    Information = 2,
    Addressing = 9,
    PortCount = 10,
    ManagementVlan = 11,
    Led = 12,
    AutoSave = 13,
}

impl Query {
    pub fn record(self) -> Record<'static> {
        Record {
            kind: self as u16,
            value: &[],
        }
    }
}

/// Raw text ends at the first NUL. The original record retains any padding.
/// Flags keep their wire codes. Zero means off and one means on.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[non_exhaustive]
pub enum System<'a> {
    Model(&'a [u8]),
    Description(&'a [u8]),
    Mac([u8; 6]),
    Address(Ipv4Addr),
    Netmask(Ipv4Addr),
    Gateway(Ipv4Addr),
    Firmware(&'a [u8]),
    Hardware(&'a [u8]),
    Dhcp(u8),
    PortCount(u8),
    ManagementVlan(u16),
    Led(u8),
    AutoSave(u8),
    FactoryDefault(u8),
    FlashType(u32),
}

fn fixed<const N: usize>(r: Record<'_>) -> Result<[u8; N], DecodeError> {
    r.value
        .try_into()
        .map_err(|_| DecodeError::UnexpectedLength {
            kind: r.kind,
            expected: N,
            actual: r.value.len(),
        })
}

fn text(bytes: &[u8]) -> &[u8] {
    bytes.split(|&x| x == 0).next().unwrap_or_default()
}

pub(super) fn decode(row: Record<'_>) -> Result<System<'_>, DecodeError> {
    use System::*;
    let byte = || fixed::<1>(row).map(|v| v[0]);
    let ip = || fixed::<4>(row).map(Ipv4Addr::from);
    Ok(match row.kind {
        1 => Model(text(row.value)),
        2 => Description(text(row.value)),
        3 => Mac(fixed(row)?),
        4 => Address(ip()?),
        5 => Netmask(ip()?),
        6 => Gateway(ip()?),
        7 => Firmware(text(row.value)),
        8 => Hardware(text(row.value)),
        9 => Dhcp(byte()?),
        10 => PortCount(byte()?),
        11 => ManagementVlan(u16::from_be_bytes(fixed(row)?)),
        12 => Led(byte()?),
        13 => AutoSave(byte()?),
        14 => FactoryDefault(byte()?),
        15 => FlashType(u32::from_be_bytes(fixed(row)?)),
        _ => unreachable!("only called for system records 1 through 15"),
    })
}

/// The two addressing bundles have different required companion settings.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AddressProfile {
    /// Keep the description when changing the address.
    Information,
    /// Keep the management VLAN when changing the address.
    ManagementVlan,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Addressing {
    Dhcp,
    Static {
        address: Ipv4Addr,
        netmask: Ipv4Addr,
        /// Use the unspecified address when no gateway is configured.
        gateway: Ipv4Addr,
    },
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[non_exhaustive]
pub enum ChangeError {
    Missing(u16),
    Duplicate(u16),
    Invalid(DecodeError),
    InvalidName,
    InvalidVlan,
    InvalidDhcp,
    InvalidAddress,
    InvalidMask,
    InvalidGateway,
}
impl fmt::Display for ChangeError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "Invalid system change ({self:?})")
    }
}
impl std::error::Error for ChangeError {}

fn current<'a>(reply: &ReadReply<'a>, kind: u16) -> Result<Record<'a>, ChangeError> {
    let mut rows = reply.records.iter().filter(|r| r.kind == kind);
    let row = *rows.next().ok_or(ChangeError::Missing(kind))?;
    if rows.next().is_some() {
        return Err(ChangeError::Duplicate(kind));
    }
    row.reading().map_err(ChangeError::Invalid)?;
    Ok(row)
}

fn unicast(ip: Ipv4Addr) -> bool {
    !matches!(ip.octets()[0], 0 | 127 | 224..=255)
}

impl Addressing {
    fn from_reply(reply: &ReadReply<'_>) -> Result<Self, ChangeError> {
        match current(reply, 9)?.value[0] {
            1 => Ok(Self::Dhcp),
            0 => {
                let ip = |kind| {
                    fixed::<4>(current(reply, kind)?)
                        .map(Ipv4Addr::from)
                        .map_err(ChangeError::Invalid)
                };
                Ok(Self::Static {
                    address: ip(4)?,
                    netmask: ip(5)?,
                    gateway: ip(6)?,
                })
            }
            _ => Err(ChangeError::InvalidDhcp),
        }
    }

    fn validate(self) -> Result<(), ChangeError> {
        let Self::Static {
            address,
            netmask,
            gateway,
        } = self
        else {
            return Ok(());
        };
        let mask = u32::from(netmask);
        if mask == 0 || mask.leading_ones() + mask.trailing_zeros() != 32 {
            return Err(ChangeError::InvalidMask);
        }
        let network = u32::from(address) & mask;
        let host = |ip| {
            let bits = u32::from(ip);
            unicast(ip)
                && bits & mask == network
                && (mask.trailing_zeros() <= 1 || (bits != network && bits != (network | !mask)))
        };
        if !host(address) {
            return Err(ChangeError::InvalidAddress);
        }
        if !gateway.is_unspecified() && (gateway == address || !host(gateway)) {
            return Err(ChangeError::InvalidGateway);
        }
        Ok(())
    }
}

/// An offline SET request. Changing the address or VLAN can cut off access.
/// Read current settings first, serialize changes, and rediscover by MAC
/// before checking an address change. Never retry an uncertain change.
pub struct Change {
    device: Option<[u8; 6]>,
    read: Query,
    writes: Vec<(u16, Vec<u8>)>,
}

impl Change {
    pub fn led(enabled: bool) -> Self {
        Self {
            device: None,
            read: Query::Led,
            writes: vec![(12, vec![enabled.into()])],
        }
    }

    /// Send the new description together with the existing address settings.
    pub fn rename(reply: &ReadReply<'_>, name: &str) -> Result<Self, ChangeError> {
        let address = Addressing::from_reply(reply)?;
        Self::information(reply, name.as_bytes(), address)
    }

    /// Select the appropriate bundle for the device. The other configuration
    /// fields in that bundle come from the supplied current reply.
    pub fn address(
        reply: &ReadReply<'_>,
        profile: AddressProfile,
        address: Addressing,
    ) -> Result<Self, ChangeError> {
        match profile {
            AddressProfile::Information => {
                Self::information(reply, text(current(reply, 2)?.value), address)
            }
            AddressProfile::ManagementVlan => {
                let vlan =
                    u16::from_be_bytes(fixed(current(reply, 11)?).map_err(ChangeError::Invalid)?);
                Self::network(reply, address, vlan)
            }
        }
    }

    /// For devices with a management VLAN in their IP configuration.
    /// Check VLAN membership and the management path before applying.
    pub fn management_vlan(reply: &ReadReply<'_>, vlan: u16) -> Result<Self, ChangeError> {
        Self::network(reply, Addressing::from_reply(reply)?, vlan)
    }

    fn information(
        reply: &ReadReply<'_>,
        name: &[u8],
        address: Addressing,
    ) -> Result<Self, ChangeError> {
        if !(1..=32).contains(&name.len())
            || name.starts_with(b"-")
            || name.ends_with(b"-")
            || !name.iter().all(|b| b.is_ascii_alphanumeric() || *b == b'-')
        {
            return Err(ChangeError::InvalidName);
        }
        let mut value = name.to_vec();
        value.push(0);
        let mut writes = vec![(2, value)];
        // The Information page includes the current lease even in DHCP mode.
        let lease = if address == Addressing::Dhcp {
            Some([
                current(reply, 4)?.value,
                current(reply, 5)?.value,
                current(reply, 6)?.value,
            ])
        } else {
            None
        };
        Self::append_address(&mut writes, address, lease)?;
        Ok(Self {
            device: Some(reply.switch_mac),
            read: Query::Information,
            writes,
        })
    }

    fn network(reply: &ReadReply<'_>, address: Addressing, vlan: u16) -> Result<Self, ChangeError> {
        if !(1..=4094).contains(&vlan) {
            return Err(ChangeError::InvalidVlan);
        }
        let mut writes = Vec::new();
        Self::append_address(&mut writes, address, None)?;
        writes.push((11, vlan.to_be_bytes().to_vec()));
        Ok(Self {
            device: Some(reply.switch_mac),
            read: Query::Addressing,
            writes,
        })
    }

    fn append_address(
        writes: &mut Vec<(u16, Vec<u8>)>,
        address: Addressing,
        lease: Option<[&[u8]; 3]>,
    ) -> Result<(), ChangeError> {
        address.validate()?;
        let triple = match address {
            Addressing::Dhcp => lease.unwrap_or([&[0; 4]; 3]).map(<[u8]>::to_vec),
            Addressing::Static {
                address,
                netmask,
                gateway,
            } => [address, netmask, gateway].map(|ip| ip.octets().to_vec()),
        };
        writes.push((9, vec![u8::from(address == Addressing::Dhcp)]));
        writes.extend([4, 5, 6].into_iter().zip(triple));
        Ok(())
    }

    /// Send all records together in this order.
    pub fn records(&self) -> Vec<Record<'_>> {
        self.writes
            .iter()
            .map(|(kind, value)| Record { kind: *kind, value })
            .collect()
    }

    pub fn selector(&self) -> Record<'static> {
        self.read.record()
    }

    /// Verify a fresh address read at a rediscovered endpoint. Require the
    /// reported address to agree with the UDP source, even when using DHCP.
    pub fn matches_at(&self, source: Ipv4Addr, reply: &ReadReply<'_>) -> Result<bool, DecodeError> {
        if self.device.is_none() || !self.matches(reply)? {
            return Ok(false);
        }
        Ok(current(reply, 4).is_ok_and(|row| row.value == source.octets()))
    }

    /// The caller must match the reply to the intended switch. A DHCP lease
    /// can differ from the previously reported address, mask and gateway.
    pub fn matches(&self, reply: &ReadReply<'_>) -> Result<bool, DecodeError> {
        if self.device.is_some_and(|device| reply.switch_mac != device) {
            return Ok(false);
        }
        let dhcp = self.writes.iter().any(|(k, v)| *k == 9 && v == &[1]);
        let mut lease_address = None;
        let mut lease_mask = None;
        for (kind, value) in &self.writes {
            let row = match current(reply, *kind) {
                Ok(r) => r,
                Err(ChangeError::Invalid(error)) => return Err(error),
                Err(_) => return Ok(false),
            };
            let matches = match kind {
                2 => text(row.value) == text(value),
                4 if dhcp => {
                    lease_address = Some(Ipv4Addr::from(fixed::<4>(row)?));
                    continue;
                }
                5 if dhcp => {
                    lease_mask = Some(Ipv4Addr::from(fixed::<4>(row)?));
                    continue;
                }
                6 if dhcp => continue,
                _ => row.value == value,
            };
            if !matches {
                return Ok(false);
            }
        }
        if dhcp {
            let (Some(address), Some(netmask)) = (lease_address, lease_mask) else {
                return Ok(false);
            };
            return Ok(Addressing::Static {
                address,
                netmask,
                gateway: Ipv4Addr::UNSPECIFIED,
            }
            .validate()
            .is_ok());
        }
        Ok(true)
    }
}
