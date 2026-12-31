//! Screen choices in Easy Smart Configuration Utility 1.3.20.0.
//! These describe client behavior only. Confirm device capabilities separately.
//!
//! ```
//! use tplink_easy_smart::profile::{Profile, PowerScreens};
//! let p = Profile::lookup(b"TL-SG1428PE 3.0", None).unwrap();
//! assert_eq!(p.power, PowerScreens::All);
//! assert!(p.report_suppression);
//! ```

/// Which power screens appear in the utility's menu.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub enum PowerScreens {
    None,
    Configuration,
    ConfigurationAndRecovery,
    RecoveryAndExtend,
    All,
    /// Configuration and recovery appear. Extend depends on the firmware build.
    UnknownExtend,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub struct Profile {
    /// Select the two-flag IGMP change when true and snooping alone otherwise.
    pub report_suppression: bool,
    pub power: PowerScreens,
    pub led: bool,
    /// SG10XE variants of the cable test and port default VLAN screens.
    pub sg10xe: bool,
    /// The SG1016DE VLAN screens include management restrictions.
    /// None means the choice depends on a missing firmware version.
    pub vlan_management: Option<bool>,
}

impl Profile {
    /// Use the exact utility hardware label, e.g. `TL-SG108E 6.0`.
    /// Unknown labels have no profile. Supply the complete firmware text when known.
    pub fn lookup(hardware: &[u8], firmware: Option<&[u8]>) -> Option<Self> {
        use PowerScreens as Power;
        let (model, rev) = std::str::from_utf8(hardware).ok()?.split_once(' ')?;
        let firmware = firmware
            .and_then(|f| std::str::from_utf8(f).ok())
            .filter(|s| !s.is_empty());
        let mut profile = Self {
            report_suppression: true,
            power: Power::None,
            led: false,
            sg10xe: false,
            vlan_management: Some(false),
        };
        match (model, rev) {
            ("TL-SG1016DE" | "TL-SG1024DE", "1.0") => profile.report_suppression = false,
            ("TL-SG1016DE" | "TL-SG1024DE", "2.0" | "3.0")
            | ("TL-SG116E", "1.0" | "1.20" | "2.0") => {}
            ("TL-SG1016DE" | "TL-SG1024DE", "4.0" | "4.20" | "6.0")
            | ("TL-SG116E" | "TL-SG616E", "2.20")
            | ("DS116GE" | "DS1016GE" | "DS1024GE", "1.0") => profile.led = true,
            ("TL-SG1016DE" | "TL-SG1024DE", "7.0") => {
                profile.led = true;
                profile.vlan_management = firmware.map(|f| f.contains("1.0.2"));
            }
            ("TL-SG1016PE" | "TL-SG1218MPE", "1.0") => profile.power = Power::Configuration,
            ("TL-SG1016PE", "2.0") => {
                profile.led = true;
                let build = firmware
                    .and_then(|s| s.split_whitespace().nth(2))
                    .filter(|d| d.len() == 8 && d.bytes().all(|b| b.is_ascii_digit()));
                profile.power = match build {
                    Some(date) if date < "20200420" => Power::ConfigurationAndRecovery,
                    Some(_) => Power::All,
                    None => Power::UnknownExtend,
                };
            }
            ("TL-SG1016PE", "3.0" | "3.20" | "4.0" | "5.0" | "5.20" | "6.0") => {
                profile.led = true;
                profile.power = Power::All;
            }
            ("TL-SG1218MPE", "2.0" | "3.20" | "4.0" | "4.20" | "5.0")
            | ("TL-SG1428PE", "1.0" | "1.20" | "2.0" | "2.20" | "3.0") => {
                profile.power = Power::All
            }
            ("TL-SG105E" | "TL-SG108E", "1.0" | "2.0" | "3.0" | "4.0")
            | ("TL-SG108PE", "1.0" | "2.0")
            | ("TL-RP108GE", "1.0")
            | ("RP108GE", "1.20" | "1.30" | "2.0") => profile.sg10xe = true,
            ("TL-SG105E" | "TL-SG605E", "5.0")
            | ("TL-SG108E", "5.0" | "6.0")
            | ("TL-SG608E", "6.0")
            | ("DS105GE" | "DS108GE", "1.0") => {
                profile.sg10xe = true;
                profile.led = true;
            }
            ("TL-SG105PE", "1.0" | "2.0")
            | ("TL-SG105MPE", "1.0")
            | ("TL-SG108PE", "3.0" | "4.0" | "4.20" | "5.0")
            | ("TL-SG1210MPE", "1.0" | "2.0" | "3.0") => {
                profile.sg10xe = true;
                profile.led = true;
                profile.power = Power::RecoveryAndExtend;
            }
            _ => return None,
        }
        Some(profile)
    }
}
