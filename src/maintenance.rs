//! Explicit maintenance actions. These build individual SET records offline.
//! Sending them can interrupt service or erase settings. Acknowledgements do
//! not confirm completion. Never retry an action after an uncertain response.
//!
//! ```
//! use tplink_easy_smart::maintenance::CableTest;
//! let test = CableTest::new(3, 8).unwrap();
//! assert_eq!(test.record().value, &[3, 1, 0, 0, 0, 0]);
//! ```

use crate::Record;
use std::io;

/// Choose the documented sender's payload for manual save and factory reset.
/// Verify device compatibility before sending. Never retry using the other form.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub enum ActionProfile {
    /// Easy Smart Configuration Utility 1.3.20.0.
    Utility,
    /// TPLinkSwitchLibrary at c008d81.
    SwitchLibrary,
}

impl ActionProfile {
    fn value(self) -> &'static [u8] {
        match self {
            Self::Utility => &[],
            Self::SwitchLibrary => &[1],
        }
    }
}

/// Persist current settings on devices with manual saving.
pub fn save(profile: ActionProfile) -> Record<'static> {
    Record {
        kind: 0x0900,
        value: profile.value(),
    }
}

/// Clear the switch's counters. A read of this type polls counters instead.
pub fn clear_statistics() -> Record<'static> {
    Record {
        kind: 0x4000,
        value: &[],
    }
}

/// Restart the switch, optionally saving its settings first.
pub fn reboot(save_settings: bool) -> Record<'static> {
    Record {
        kind: 0x0305,
        value: if save_settings { &[1] } else { &[0] },
    }
}

/// Erase the switch's configuration and restore factory defaults.
pub fn factory_reset(profile: ActionProfile) -> Record<'static> {
    Record {
        kind: 0x0500,
        value: profile.value(),
    }
}

/// A cable test on one port. It can temporarily interrupt that port.
pub struct CableTest([u8; 6]);

impl CableTest {
    /// Supply the number of ports eligible for testing on this device.
    pub fn new(port: u8, port_count: u8) -> Option<Self> {
        (1..=port_count)
            .contains(&port)
            .then_some(Self([port, 1, 0, 0, 0, 0]))
    }

    pub fn record(&self) -> Record<'_> {
        Record {
            kind: 0x4200,
            value: &self.0,
        }
    }

    /// Pass the matched SET reply. Require exactly one cable result for the
    /// requested port and ignore unrelated record types.
    pub fn result(&self, records: &[Record<'_>]) -> io::Result<CableResult> {
        let mut rows = records.iter().filter(|row| row.kind == 0x4200);
        let Some([port, status, a, b, c, d]) = rows.next().map(|row| row.value) else {
            return Err(invalid("missing or malformed cable result"));
        };
        if *port != self.0[0] || rows.next().is_some() {
            return Err(invalid("unexpected port or repeated cable result"));
        }
        let condition = match *status {
            0 => Condition::NoResult,
            1 => Condition::Normal,
            2 => Condition::Open,
            3 => Condition::Short,
            4 => Condition::OpenAndShort,
            5 => Condition::CrossCable,
            raw => Condition::Unknown(raw),
        };
        Ok(CableResult {
            port: *port,
            condition,
            distance: i32::from_be_bytes([*a, *b, *c, *d]),
        })
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct CableResult {
    pub port: u8,
    pub condition: Condition,
    /// Raw distance. The SG10XE screen treats -1 as unavailable.
    pub distance: i32,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[non_exhaustive]
pub enum Condition {
    NoResult,
    Normal,
    Open,
    Short,
    OpenAndShort,
    CrossCable,
    Unknown(u8),
}

fn invalid(message: &'static str) -> io::Error {
    io::Error::new(io::ErrorKind::InvalidData, message)
}

/// Expected shape of a backup for a known device and firmware.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct BackupProfile {
    length: usize,
    chunk: usize,
    marker: [u8; 4],
}

impl BackupProfile {
    /// Community observations on TL-SG108E V6.
    pub const SG108E_V6: Self = Self {
        length: 2258,
        chunk: 1400,
        marker: [0x23, 0x89, 0x23, 0x89],
    };

    /// Supply independently known file size, full fragment length and prefix.
    /// Never derive these limits from the download being checked.
    pub fn new(length: usize, chunk: usize, marker: [u8; 4]) -> Option<Self> {
        (length <= isize::MAX as usize && (marker.len()..=length).contains(&chunk)).then_some(
            Self {
                length,
                chunk,
                marker,
            },
        )
    }

    /// Build a restore record from saved bytes. Supply trusted source metadata
    /// and freshly read target metadata. The file prefix and length cannot
    /// establish provenance, validate its contents or prove compatibility.
    /// Arrange local recovery before sending. This does no packet framing.
    pub fn restore<'a>(
        self,
        file: &'a [u8],
        source: RestoreDevice<'_>,
        target: RestoreDevice<'_>,
    ) -> io::Result<Record<'a>> {
        if source != target
            || source.mac == [0; 6]
            || source.mac[0] & 1 != 0
            || [source.model, source.hardware, source.firmware]
                .iter()
                .any(|field| field.is_empty() || field.contains(&0))
        {
            return Err(io::Error::new(
                io::ErrorKind::InvalidInput,
                "missing or mismatched restore identity",
            ));
        }
        if file.len() > 8000 || file.len() != self.length || !file.starts_with(&self.marker) {
            return Err(invalid("invalid restore size or prefix"));
        }
        Ok(Record {
            kind: 0x0301,
            value: file,
        })
    }

    /// Create a fresh assembler for each request to this switch.
    pub fn start(self, switch_mac: [u8; 6]) -> Backup {
        Backup {
            profile: self,
            switch_mac,
            data: Some(Vec::new()),
        }
    }
}

/// Record these identity fields with the protected file when saving a backup.
/// Text fields omit NUL padding. Only same-device, same-version restores are supported.
#[derive(Clone, Copy, PartialEq, Eq)]
pub struct RestoreDevice<'a> {
    pub mac: [u8; 6],
    pub model: &'a [u8],
    pub hardware: &'a [u8],
    pub firmware: &'a [u8],
}

/// One backup attempt. Discard on cancellation, timeout or transport error.
/// No debug formatting because backup data may contain sensitive settings.
pub struct Backup {
    profile: BackupProfile,
    switch_mac: [u8; 6],
    data: Option<Vec<u8>>,
}

impl Backup {
    /// Concatenate the matched 0300 values per packet. Push once per packet in arrival order.
    /// An invalid fragment permanently invalidates this attempt.
    pub fn push(&mut self, fragment: &[u8]) -> io::Result<()> {
        let mut bytes = self
            .data
            .take()
            .ok_or_else(|| invalid("previous backup error"))?;
        let expected = (self.profile.length - bytes.len()).min(self.profile.chunk);
        if expected == 0
            || fragment.len() != expected
            || (bytes.is_empty() && !fragment.starts_with(&self.profile.marker))
        {
            return Err(invalid("invalid backup fragment"));
        }
        bytes
            .try_reserve_exact(expected)
            .map_err(io::Error::other)?;
        bytes.extend_from_slice(fragment);
        self.data = Some(bytes);
        Ok(())
    }

    /// Call only after both transport requests finish successfully. Require
    /// identical complete downloads from two separate attempts on one switch.
    pub fn confirm(self, other: Self) -> io::Result<Configuration> {
        let (Some(a), Some(b)) = (self.data, other.data) else {
            return Err(invalid("failed backup attempt"));
        };
        if self.profile != other.profile
            || self.switch_mac != other.switch_mac
            || a.len() != self.profile.length
            || a != b
        {
            return Err(invalid("incomplete or inconsistent backups"));
        }
        Ok(Configuration {
            switch_mac: self.switch_mac,
            bytes: a,
        })
    }
}

/// Two matching downloads. Protect the contents as sensitive data.
pub struct Configuration {
    switch_mac: [u8; 6],
    bytes: Vec<u8>,
}

impl Configuration {
    pub fn as_bytes(&self) -> &[u8] {
        &self.bytes
    }

    /// MAC supplied to both backup attempts.
    pub fn switch_mac(&self) -> [u8; 6] {
        self.switch_mac
    }
}
