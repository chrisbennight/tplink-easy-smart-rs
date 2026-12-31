use super::{Error, Packet};
use crate::{
    Record,
    maintenance::{self, BackupProfile, CableResult, CableTest, RestoreDevice},
};
use std::io;

/// Explicit maintenance requests. Check device support and arrange recovery
/// before any action that could interrupt management access.
#[non_exhaustive]
pub enum Action<'a> {
    Save,
    ClearStatistics,
    CableTest(&'a CableTest),
    Reboot {
        save_settings: bool,
    },
    FactoryReset,
    /// Supply trusted original metadata and freshly checked target metadata.
    Restore {
        profile: BackupProfile,
        file: &'a [u8],
        source: RestoreDevice<'a>,
        target: RestoreDevice<'a>,
    },
}

/// Acknowledgement of receipt. Check the resulting state separately.
#[derive(Debug, PartialEq, Eq)]
#[non_exhaustive]
pub enum Acknowledgement {
    Accepted,
    Cable(CableResult),
}

impl Action<'_> {
    pub(super) fn record(&self, mac: [u8; 6]) -> io::Result<Record<'_>> {
        Ok(match self {
            Self::Save => maintenance::save(),
            Self::ClearStatistics => maintenance::clear_statistics(),
            Self::CableTest(test) => test.record(),
            Self::Reboot { save_settings } => maintenance::reboot(*save_settings),
            Self::FactoryReset => maintenance::factory_reset(),
            Self::Restore {
                profile,
                file,
                source,
                target,
            } => {
                if target.mac != mac {
                    return Err(io::Error::new(
                        io::ErrorKind::InvalidInput,
                        "restore target differs from the session device",
                    ));
                }
                profile.restore(file, *source, *target)?
            }
        })
    }

    pub(super) fn acknowledgement(&self, packet: &Packet) -> Result<Acknowledgement, Error> {
        if let Self::CableTest(test) = self {
            let records = crate::records(&packet.bytes[32..])
                .collect::<Result<Vec<_>, _>>()
                .map_err(Error::Reply)?;
            return Ok(Acknowledgement::Cable(test.result(&records)?));
        }
        Ok(Acknowledgement::Accepted)
    }
}
