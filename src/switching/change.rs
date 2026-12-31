mod traffic;
mod vlan;
pub use traffic::{QosMode, Storm};
pub use vlan::Management;

use super::Query;
use crate::{DecodeError, ReadReply, Record};
use std::fmt;

/// Port settings that can be requested. Link down is a reported state only.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[repr(u8)]
pub enum Speed {
    Auto = 1,
    Half10 = 2,
    Full10 = 3,
    Half100 = 4,
    Full100 = 5,
    Full1000 = 6,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub enum ChangeError {
    InvalidPort,
    ForcedFlowControl,
    InvalidGroup,
    SingleMember,
    MissingSources,
    DestinationIsSource,
    InvalidPriority,
    InvalidRate,
    LimiterConflict,
    IncompleteSnapshot,
    MalformedRecord(DecodeError),
    WrongMode,
    DifferentSwitch,
    DuplicatePort,
    InvalidVlan,
    InvalidName,
    InvalidMembership,
    TableFull,
}

impl fmt::Display for ChangeError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "Invalid switching change ({self:?})")
    }
}

impl std::error::Error for ChangeError {}

/// One SET and its readback. This prepares records without sending anything.
/// Check ports, model limits and management reachability before applying.
pub struct Change {
    read: Query,
    writes: Vec<(u16, Vec<u8>)>,
    table: Option<vlan::Table>,
}

impl Change {
    fn single(query: Query, value: Vec<u8>) -> Self {
        Self {
            table: None,
            read: query,
            writes: vec![(query as u16, value)],
        }
    }

    /// Replace all configurable fields for a port. Disabling an uplink can cut access.
    pub fn port(port: u8, enabled: bool, speed: Speed, flow: bool) -> Result<Self, ChangeError> {
        if port == 0 {
            return Err(ChangeError::InvalidPort);
        }
        if flow && !matches!(speed, Speed::Auto | Speed::Full1000) {
            return Err(ChangeError::ForcedFlowControl);
        }
        Ok(Self::single(
            Query::Ports,
            vec![port, enabled.into(), 0, speed as u8, 0, flow.into(), 0],
        ))
    }

    /// A zero mask removes the group. Port ranges and maximum membership vary by device.
    pub fn aggregation(group: u8, members: u32) -> Result<Self, ChangeError> {
        if group == 0 {
            return Err(ChangeError::InvalidGroup);
        }
        if members.count_ones() == 1 {
            return Err(ChangeError::SingleMember);
        }
        let mut value = vec![group];
        value.extend(members.to_be_bytes());
        Ok(Self::single(Query::Aggregation, value))
    }

    /// Reserve the destination for monitoring. It can lose normal connectivity.
    pub fn mirror(destination: u8, ingress: u32, egress: u32) -> Result<Self, ChangeError> {
        if !(1..=32).contains(&destination) {
            return Err(ChangeError::InvalidPort);
        }
        let sources = ingress | egress;
        if sources == 0 {
            return Err(ChangeError::MissingSources);
        }
        if sources & (1 << (destination - 1)) != 0 {
            return Err(ChangeError::DestinationIsSource);
        }
        let mut value = vec![1, destination];
        value.extend(ingress.to_be_bytes());
        value.extend(egress.to_be_bytes());
        Ok(Self::single(Query::Mirror, value))
    }

    pub fn disable_mirror() -> Self {
        Self::single(Query::Mirror, vec![0; 10])
    }

    /// Use only on profiles whose utility sends the snooping flag alone.
    pub fn snooping(enabled: bool) -> Self {
        Self::single(Query::Snooping, vec![enabled.into()])
    }

    /// Change IGMP snooping and report suppression in the same request.
    pub fn igmp(snooping: bool, report_suppression: bool) -> Self {
        Self {
            table: None,
            read: Query::Snooping,
            writes: vec![
                (Query::Snooping as u16, vec![snooping.into()]),
                (
                    Query::ReportSuppression as u16,
                    vec![report_suppression.into()],
                ),
            ],
        }
    }

    pub fn loop_prevention(enabled: bool) -> Self {
        Self::single(Query::LoopPrevention, vec![enabled.into()])
    }

    /// Send all returned records together in one authenticated write.
    pub fn records(&self) -> Vec<Record<'_>> {
        self.writes
            .iter()
            .map(|(kind, value)| Record { kind: *kind, value })
            .collect()
    }

    /// Request this record separately after a successful write.
    pub fn selector(&self) -> Record<'static> {
        self.read.record()
    }

    /// Compare a fresh, matched reply. Missing or duplicate targets cannot verify a change.
    pub fn matches(&self, reply: &ReadReply<'_>) -> Result<bool, DecodeError> {
        if let Some(expected) = &self.table {
            return match vlan::Table::read(reply, self.read) {
                Ok(actual) => Ok(&actual == expected),
                Err(ChangeError::MalformedRecord(error)) => Err(error),
                Err(_) => Ok(false),
            };
        }
        if self.read == Query::Priorities
            && reply
                .records
                .iter()
                .filter(|r| r.kind == Query::Priorities as u16)
                .count()
                != self.writes.len()
        {
            return Ok(false);
        }
        for (kind, wanted) in &self.writes {
            let mut found = false;
            for record in reply.records.iter().filter(|r| r.kind == *kind) {
                record.reading()?;
                let actual = record.value;
                if matches!(
                    self.read,
                    Query::Ports
                        | Query::Aggregation
                        | Query::PortVlanIds
                        | Query::Priorities
                        | Query::Ingress
                        | Query::Egress
                        | Query::StormControl
                ) && actual[0] != wanted[0]
                {
                    continue;
                }
                // Group and negotiated link state are read-only in a port write.
                let equal = if self.read == Query::Ports {
                    [1, 3, 5].into_iter().all(|i| actual[i] == wanted[i])
                } else {
                    actual == wanted
                };
                if found || !equal {
                    return Ok(false);
                }
                found = true;
            }
            if !found {
                return Ok(false);
            }
        }
        Ok(true)
    }
}
