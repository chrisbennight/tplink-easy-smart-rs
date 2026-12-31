use super::{Change, ChangeError, Query};
use crate::ReadReply;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[repr(u8)]
pub enum QosMode {
    Port = 0,
    Dot1p = 1,
    /// Some models also consider 802.1p tags in this mode.
    Dscp = 2,
}

#[derive(Debug, Default, Clone, Copy, PartialEq, Eq)]
pub struct Storm {
    pub unknown_unicast: bool,
    pub multicast: bool,
    pub broadcast: bool,
}

impl Change {
    pub fn qos_mode(mode: QosMode) -> Self {
        Self::single(Query::QosMode, vec![mode as u8])
    }

    /// Supply fresh mode and priority replies from the SET target. Re-send all
    /// ports, replacing only the specified one-based ports with raw priorities 0–3.
    pub fn priorities(
        mode: &ReadReply<'_>,
        current: &ReadReply<'_>,
        port_count: u8,
        edits: &[(u8, u8)],
    ) -> Result<Self, ChangeError> {
        if mode.switch_mac != current.switch_mac {
            return Err(ChangeError::DifferentSwitch);
        }
        let mut modes = mode
            .records
            .iter()
            .filter(|r| r.kind == Query::QosMode as u16);
        if modes.next().map(|r| r.value) != Some(&[0][..]) || modes.next().is_some() {
            return Err(ChangeError::WrongMode);
        }
        if edits.is_empty() {
            return Err(ChangeError::InvalidPriority);
        }
        let mut levels = vec![None; usize::from(port_count)];
        for row in current
            .records
            .iter()
            .filter(|r| r.kind == Query::Priorities as u16)
        {
            let &[port, priority @ 0..=3] = row.value else {
                return Err(ChangeError::IncompleteSnapshot);
            };
            if port == 0 || port > port_count {
                return Err(ChangeError::InvalidPort);
            }
            if levels[usize::from(port - 1)].replace(priority).is_some() {
                return Err(ChangeError::DuplicatePort);
            }
        }
        if levels.contains(&None) {
            return Err(ChangeError::IncompleteSnapshot);
        }
        for (i, &(port, priority)) in edits.iter().enumerate() {
            if port == 0 || port > port_count {
                return Err(ChangeError::InvalidPort);
            }
            if priority > 3 {
                return Err(ChangeError::InvalidPriority);
            }
            if edits[..i].iter().any(|&(p, _)| p == port) {
                return Err(ChangeError::DuplicatePort);
            }
            levels[usize::from(port - 1)] = Some(priority);
        }
        let writes = (1..=port_count)
            .zip(levels.into_iter().flatten())
            .map(|(port, priority)| (Query::Priorities as u16, vec![port, priority]))
            .collect();
        Ok(Self {
            table: None,
            read: Query::Priorities,
            writes,
        })
    }

    /// Zero removes the ingress limit. For a nonzero limit, supply a fresh
    /// storm-control reply. Check its switch MAC against the SET target
    /// before sending or an active storm limit could be silently cleared.
    pub fn ingress(
        port: u8,
        kbps: u32,
        storm: Option<&ReadReply<'_>>,
    ) -> Result<Self, ChangeError> {
        Self::rate(Query::Ingress, port, kbps, &[], storm)
    }

    pub fn egress(port: u8, kbps: u32) -> Result<Self, ChangeError> {
        Self::rate(Query::Egress, port, kbps, &[], None)
    }

    /// To disable, use zero and no selected traffic classes. Enabling requires
    /// a fresh ingress reply. Check its switch MAC against the SET target
    /// before sending or an active ingress limit could be silently cleared.
    pub fn storm_control(
        port: u8,
        kbps: u32,
        traffic: Storm,
        ingress: Option<&ReadReply<'_>>,
    ) -> Result<Self, ChangeError> {
        if (kbps == 0) != (traffic == Storm::default()) {
            return Err(ChangeError::InvalidRate);
        }
        Self::rate(
            Query::StormControl,
            port,
            kbps,
            &[
                traffic.unknown_unicast.into(),
                traffic.multicast.into(),
                traffic.broadcast.into(),
            ],
            ingress,
        )
    }

    fn rate(
        query: Query,
        port: u8,
        kbps: u32,
        classes: &[u8],
        current: Option<&ReadReply<'_>>,
    ) -> Result<Self, ChangeError> {
        if port == 0 {
            return Err(ChangeError::InvalidPort);
        }
        if kbps > 1_000_000 || !kbps.is_multiple_of(64) {
            return Err(ChangeError::InvalidRate);
        }
        if kbps != 0 && query != Query::Egress {
            let other = if query == Query::Ingress {
                Query::StormControl
            } else {
                Query::Ingress
            };
            let reply = current.ok_or(ChangeError::IncompleteSnapshot)?;
            let mut seen = false;
            for row in reply.records.iter().filter(|r| r.kind == other as u16) {
                row.reading().map_err(|_| ChangeError::IncompleteSnapshot)?;
                if row.value[0] == port {
                    if seen {
                        return Err(ChangeError::DuplicatePort);
                    }
                    if row.value[1..].iter().any(|&byte| byte != 0) {
                        return Err(ChangeError::LimiterConflict);
                    }
                    seen = true;
                }
            }
            if !seen {
                return Err(ChangeError::IncompleteSnapshot);
            }
        }
        let mut value = vec![port, (kbps != 0).into()];
        value.extend(classes);
        value.extend(kbps.to_be_bytes());
        Ok(Self::single(query, value))
    }
}
