use super::{Change, ChangeError, Query};
use crate::{ReadReply, Reading, switching::Switching};
use std::collections::BTreeMap;

/// Optional management restrictions differ between VLAN modes.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Management {
    MtuEnabled(bool),
    MtuPorts(u32),
    PortBasedEnabled(bool),
    PortBasedPorts(u32),
    TaggedEnabled(bool),
    TaggedVlan(u16),
}

#[derive(PartialEq, Eq)]
struct Entry {
    members: u32,
    tagged: u32,
    name: Vec<u8>,
}

// Store the expected table so a missing row alone cannot prove deletion.
#[derive(PartialEq, Eq)]
pub(super) struct Table {
    switch_mac: [u8; 6],
    limit: u8,
    entries: BTreeMap<u16, Entry>,
}

impl Table {
    pub(super) fn read(reply: &ReadReply<'_>, query: Query) -> Result<Self, ChangeError> {
        use ChangeError::IncompleteSnapshot;
        let mut mode = None;
        let mut limit = None;
        let mut entries = BTreeMap::new();
        let kinds = match query {
            Query::PortVlans => [0x2100, 0x2101, 0x2102],
            Query::TaggedVlans => [0x2200, 0x2201, 0x2203],
            _ => return Err(IncompleteSnapshot),
        };
        for record in reply.records.iter().filter(|r| kinds.contains(&r.kind)) {
            let Reading::Switching(value) =
                record.reading().map_err(ChangeError::MalformedRecord)?
            else {
                return Err(IncompleteSnapshot);
            };
            let (id, entry) = match value {
                Switching::TaggedMode(v) | Switching::PortVlanMode(v) => {
                    if mode.replace(v).is_some() {
                        return Err(IncompleteSnapshot);
                    }
                    continue;
                }
                Switching::TaggedVlanLimit(v) | Switching::PortVlanLimit(v) => {
                    if limit.replace(v).is_some() {
                        return Err(IncompleteSnapshot);
                    }
                    continue;
                }
                Switching::PortVlan { vlan, members } => (
                    u16::from(vlan),
                    Entry {
                        members,
                        tagged: 0,
                        name: Vec::new(),
                    },
                ),
                Switching::TaggedVlan {
                    vlan,
                    members,
                    tagged,
                    name,
                } => (
                    vlan,
                    Entry {
                        members,
                        tagged,
                        name: name.to_vec(),
                    },
                ),
                _ => return Err(IncompleteSnapshot),
            };
            if !(1..=4094).contains(&id) || entries.insert(id, entry).is_some() {
                return Err(IncompleteSnapshot);
            }
        }
        if mode != Some(1) {
            return Err(ChangeError::WrongMode);
        }
        let limit = limit.ok_or(IncompleteSnapshot)?;
        if query == Query::PortVlans {
            let mut assigned = 0;
            for (&id, entry) in &entries {
                if id > u16::from(limit) || assigned & entry.members != 0 {
                    return Err(IncompleteSnapshot);
                }
                assigned |= entry.members;
            }
        }
        if !entries.contains_key(&1) || entries.len() > usize::from(limit) {
            return Err(IncompleteSnapshot);
        }
        Ok(Self {
            switch_mac: reply.switch_mac,
            limit,
            entries,
        })
    }

    fn members(&self) -> u32 {
        self.entries.values().fold(0, |mask, e| mask | e.members)
    }
}

impl Change {
    /// Enabling any VLAN mode can erase the other modes' tables.
    /// Supply the uplink port for MTU isolation, or None to disable.
    pub fn mtu_vlan(uplink: Option<u8>) -> Result<Self, ChangeError> {
        if uplink == Some(0) {
            return Err(ChangeError::InvalidPort);
        }
        Ok(Self::single(
            Query::MtuVlan,
            vec![uplink.is_some().into(), uplink.unwrap_or(1)],
        ))
    }

    /// This can erase tagged VLANs and interrupt management.
    pub fn port_vlan_mode(enabled: bool) -> Self {
        Self::single(Query::PortVlans, vec![enabled.into()])
    }

    /// This can erase port groups and interrupt management.
    pub fn tagged_mode(enabled: bool) -> Self {
        Self::single(Query::TaggedMode, vec![enabled.into()])
    }

    /// Replace one group. Removed members return to group 1. Zero removes the group.
    pub fn port_vlan(
        current: &ReadReply<'_>,
        group: u8,
        members: u32,
    ) -> Result<Self, ChangeError> {
        let mut table = Table::read(current, Query::PortVlans)?;
        let id = u16::from(group);
        if group < 2 || group > table.limit {
            return Err(ChangeError::InvalidVlan);
        }
        if members & !table.members() != 0 {
            return Err(ChangeError::InvalidMembership);
        }
        let old = table.entries.remove(&id);
        if members == 0 && old.is_none() {
            return Err(ChangeError::InvalidVlan);
        }
        let default = table
            .entries
            .get_mut(&1)
            .ok_or(ChangeError::IncompleteSnapshot)?;
        if let Some(entry) = old {
            default.members |= entry.members;
        }
        if default.members & !members == 0 {
            return Err(ChangeError::InvalidMembership);
        }
        table.entries.retain(|_, entry| {
            let was_empty = entry.members == 0;
            entry.members &= !members;
            was_empty || entry.members != 0
        });
        if members != 0 {
            table.entries.insert(
                id,
                Entry {
                    members,
                    tagged: 0,
                    name: vec![],
                },
            );
        }
        let mut value = vec![group];
        value.extend(members.to_be_bytes());
        Ok(Self {
            read: Query::PortVlans,
            writes: vec![(0x2101, value)],
            table: Some(table),
        })
    }

    /// Replace one tagged VLAN. Both masks zero and an empty name delete it.
    /// Keep every port in at least one VLAN and check PVIDs before removal.
    pub fn tagged_vlan(
        current: &ReadReply<'_>,
        id: u16,
        members: u32,
        tagged: u32,
        name: &str,
    ) -> Result<Self, ChangeError> {
        if !(1..=4094).contains(&id) {
            return Err(ChangeError::InvalidVlan);
        }
        if name.len() > 10
            || !name
                .bytes()
                .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_'))
        {
            return Err(ChangeError::InvalidName);
        }
        let mut table = Table::read(current, Query::TaggedVlans)?;
        let ports = table.members();
        if tagged & !members != 0 || (members == 0 && !name.is_empty()) {
            return Err(ChangeError::InvalidMembership);
        }
        if members == 0 {
            if id == 1 || table.entries.remove(&id).is_none() {
                return Err(ChangeError::InvalidVlan);
            }
        } else {
            table.entries.insert(
                id,
                Entry {
                    members,
                    tagged,
                    name: name.as_bytes().to_vec(),
                },
            );
            if table.entries.len() > usize::from(table.limit) {
                return Err(ChangeError::TableFull);
            }
        }
        if table.members() != ports || ports == 0 {
            return Err(ChangeError::InvalidMembership);
        }
        let mut value = id.to_be_bytes().to_vec();
        value.extend(members.to_be_bytes());
        value.extend(tagged.to_be_bytes());
        value.extend(name.as_bytes());
        value.push(0);
        Ok(Self {
            read: Query::TaggedVlans,
            writes: vec![(0x2201, value)],
            table: Some(table),
        })
    }

    /// Set one or more port defaults in a single request using an active tagged table.
    pub fn pvids(current: &ReadReply<'_>, edits: &[(u8, u16)]) -> Result<Self, ChangeError> {
        let table = Table::read(current, Query::TaggedVlans)?;
        if edits.is_empty() {
            return Err(ChangeError::InvalidPort);
        }
        let mut seen = 0u32;
        let mut writes = Vec::new();
        for &(port, id) in edits {
            if !(1..=32).contains(&port) || table.members() & (1 << (port - 1)) == 0 {
                return Err(ChangeError::InvalidPort);
            }
            if !table.entries.contains_key(&id) {
                return Err(ChangeError::InvalidVlan);
            }
            let bit = 1 << (port - 1);
            if seen & bit != 0 {
                return Err(ChangeError::DuplicatePort);
            }
            seen |= bit;
            let [high, low] = id.to_be_bytes();
            writes.push((0x2202, vec![port, high, low]));
        }
        Ok(Self {
            read: Query::PortVlanIds,
            writes,
            table: None,
        })
    }

    /// Management restrictions can lock out the caller. Verify the access path first.
    pub fn management(setting: Management) -> Result<Self, ChangeError> {
        use Management::*;
        let (read, kind, value) = match setting {
            MtuEnabled(v) => (Query::MtuVlan, 0x2204, vec![v.into()]),
            MtuPorts(0) | PortBasedPorts(0) => return Err(ChangeError::InvalidMembership),
            MtuPorts(mask) => (Query::MtuVlan, 0x2205, mask.to_be_bytes().to_vec()),
            PortBasedEnabled(v) => (Query::PortVlans, 0x2206, vec![v.into()]),
            PortBasedPorts(mask) => (Query::PortVlans, 0x2207, mask.to_be_bytes().to_vec()),
            TaggedEnabled(v) => (Query::TaggedManagement, 0x2208, vec![v.into()]),
            TaggedVlan(id @ 1..=4094) => {
                (Query::TaggedManagement, 0x2209, id.to_be_bytes().to_vec())
            }
            TaggedVlan(_) => return Err(ChangeError::InvalidVlan),
        };
        Ok(Self {
            read,
            writes: vec![(kind, value)],
            table: None,
        })
    }
}
