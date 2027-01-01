//! Power over Ethernet, automatic recovery and extended range.
//!
//! Each selector requests a table. The switch may include a global setting
//! with the port rows. Keep a missing record distinct from a disabled setting.
//!
//! ```
//! use tplink_easy_smart::{Record, poe::{Change, Delivery, PortUpdate, Priority}};
//!
//! let row = Record {
//!     kind: 0x3600,
//!     value: &[24, 1, 2, 1, 44, 0, 37, 0, 69, 2, 28, 1, 74, 2],
//! };
//! let power = row.reading()?.power().unwrap();
//! assert_eq!(power.delivery, Delivery::Supplying);
//! let change = Change::port(power, PortUpdate {
//!     priority: Some(Priority::High), ..Default::default()
//! })?;
//! assert_eq!(change.record().value, &[24, 1, 0, 1, 44]);
//! # Ok::<(), Box<dyn std::error::Error>>(())
//! ```

use crate::{DecodeError, ReadReply, Reading, Record};
use std::{fmt, net::Ipv4Addr};

/// Read a table and any global setting included by the switch.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[repr(u16)]
pub enum Query {
    Power = 0x3600,
    Recovery = 0x3800,
    Extend = 0x3900,
}

impl Query {
    pub fn record(self) -> Record<'static> {
        Record {
            kind: self as u16,
            value: &[],
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Setting {
    Disabled,
    Enabled,
    Unknown(u8),
}

impl From<u8> for Setting {
    fn from(value: u8) -> Self {
        match value {
            0 => Self::Disabled,
            1 => Self::Enabled,
            other => Self::Unknown(other),
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Priority {
    High,
    Middle,
    Low,
    Unknown(u8),
}

/// Physical supply status reported by the switch, independent of Ethernet link state.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Delivery {
    Off,
    Starting,
    Supplying,
    Overload,
    ShortCircuit,
    NonstandardDevice,
    HighVoltage,
    LowVoltage,
    HardwareFault,
    Overtemperature,
    Unknown(u8),
}

/// Class detected on the powered device. Code 330 means class 0 here.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DeviceClass {
    Class0,
    Class1,
    Class2,
    Class3,
    Class4,
    Unavailable,
    Unknown(u16),
}

/// Class presets and manual limits use the same deciwatt values.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Limit {
    Automatic,
    Deciwatts(u16),
    Unknown(u16),
}

/// Typed interpretation of a port power reading on the utility profile.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Power {
    pub port: u8,
    pub permission: Setting,
    pub priority: Priority,
    pub limit: Limit,
    pub power_dw: u16,
    pub current_ma: u16,
    pub voltage_dv: u16,
    pub device_class: DeviceClass,
    pub delivery: Delivery,
}

impl Reading<'_> {
    /// Interpret the codes in [`Reading::PortPower`]. Keep the raw reading for other profiles.
    pub fn power(self) -> Option<Power> {
        let Reading::PortPower {
            port,
            admin_state,
            priority,
            limit_code,
            power_dw,
            current_ma,
            voltage_dv,
            device_class_code,
            delivery_state,
        } = self
        else {
            return None;
        };
        Some(Power {
            port,
            permission: admin_state.into(),
            priority: match priority {
                0 => Priority::High,
                1 => Priority::Middle,
                2 => Priority::Low,
                code => Priority::Unknown(code),
            },
            limit: match limit_code {
                330 => Limit::Automatic,
                1..=300 => Limit::Deciwatts(limit_code),
                code => Limit::Unknown(code),
            },
            power_dw,
            current_ma,
            voltage_dv,
            device_class: match device_class_code {
                330 => DeviceClass::Class0,
                40 => DeviceClass::Class1,
                70 => DeviceClass::Class2,
                154 => DeviceClass::Class3,
                300 => DeviceClass::Class4,
                331 => DeviceClass::Unavailable,
                code => DeviceClass::Unknown(code),
            },
            delivery: match delivery_state {
                0 => Delivery::Off,
                1 => Delivery::Starting,
                2 => Delivery::Supplying,
                3 => Delivery::Overload,
                4 => Delivery::ShortCircuit,
                5 => Delivery::NonstandardDevice,
                6 => Delivery::HighVoltage,
                7 => Delivery::LowVoltage,
                8 => Delivery::HardwareFault,
                9 => Delivery::Overtemperature,
                code => Delivery::Unknown(code),
            },
        })
    }
}

/// The switch monitors a powered device only when both recovery settings are enabled.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct PortRecovery {
    pub port: u8,
    /// The utility displays 0.0.0.0 as an unset target.
    pub target: Ipv4Addr,
    pub startup_secs: u16,
    pub interval_secs: u16,
    pub failure_threshold: u16,
    pub break_secs: u16,
    pub failures: u16,
    pub reboots: u16,
    pub total_pings: u16,
    pub enabled: Setting,
}

/// Omitted settings retain the port's current values.
#[derive(Debug, Default, Clone, Copy, PartialEq, Eq)]
pub struct PortUpdate {
    pub enabled: Option<bool>,
    pub priority: Option<Priority>,
    pub limit: Option<Limit>,
}

/// Use a fresh recovery row from the device whose settings will change.
#[derive(Debug, Default, Clone, Copy, PartialEq, Eq)]
pub struct RecoveryUpdate {
    pub target: Option<Ipv4Addr>,
    pub startup_secs: Option<u16>,
    pub interval_secs: Option<u16>,
    pub failure_threshold: Option<u16>,
    pub break_secs: Option<u16>,
    pub enabled: Option<bool>,
}

/// The utility cannot express this change for the selected profile.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[non_exhaustive]
pub enum ChangeError {
    MissingBudget,
    BudgetOutOfRange,
    InvalidPort,
    UnknownPriority,
    InvalidLimit,
    InvalidTarget,
    InvalidStartup,
    InvalidInterval,
    InvalidThreshold,
    InvalidBreak,
}

impl fmt::Display for ChangeError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "Invalid PoE change ({self:?})")
    }
}
impl std::error::Error for ChangeError {}

/// Use the requested flag, or the code the switch reported.
fn flag(current: Setting, desired: Option<bool>) -> u8 {
    match (desired, current) {
        (Some(value), _) => value.into(),
        (None, Setting::Disabled) => 0,
        (None, Setting::Enabled) => 1,
        (None, Setting::Unknown(code)) => code,
    }
}

/// One validated configuration record. This does not send any traffic.
/// A power or recovery change may interrupt a connected device.
#[derive(Clone)]
pub struct Change {
    kind: u16,
    value: Vec<u8>,
}

impl fmt::Debug for Change {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        self.record().fmt(f)
    }
}

impl Change {
    /// Validate a budget in deciwatts against the reported inclusive range.
    pub fn budget(current: Reading<'_>, limit_dw: u16) -> Result<Self, ChangeError> {
        let Reading::Budget {
            minimum_dw,
            maximum_dw,
            ..
        } = current
        else {
            return Err(ChangeError::MissingBudget);
        };
        if !(minimum_dw..=maximum_dw).contains(&limit_dw) {
            return Err(ChangeError::BudgetOutOfRange);
        }
        Ok(Self {
            kind: 0x3500,
            value: limit_dw.to_be_bytes().to_vec(),
        })
    }

    /// Change a port's power settings. Omitted fields keep the reported codes,
    /// including unknown ones.
    pub fn port(current: Power, update: PortUpdate) -> Result<Self, ChangeError> {
        if current.port == 0 {
            return Err(ChangeError::InvalidPort);
        }
        if matches!(update.priority, Some(Priority::Unknown(_))) {
            return Err(ChangeError::UnknownPriority);
        }
        if !matches!(
            update.limit,
            None | Some(Limit::Automatic | Limit::Deciwatts(1..=300))
        ) {
            return Err(ChangeError::InvalidLimit);
        }
        let enabled = flag(current.permission, update.enabled);
        let priority = match update.priority.unwrap_or(current.priority) {
            Priority::High => 0,
            Priority::Middle => 1,
            Priority::Low => 2,
            Priority::Unknown(code) => code,
        };
        let limit: u16 = match update.limit.unwrap_or(current.limit) {
            Limit::Automatic => 330,
            Limit::Deciwatts(code) | Limit::Unknown(code) => code,
        };
        let mut value = vec![current.port, enabled, priority];
        value.extend(limit.to_be_bytes());
        Ok(Self {
            kind: Query::Power as u16,
            value,
        })
    }

    /// Enabling global recovery also activates every enabled per-port rule.
    pub fn recovery(enabled: bool) -> Self {
        Self {
            kind: 0x3700,
            value: vec![u8::from(enabled)],
        }
    }

    /// The target must be the actual powered device. A wrong address can
    /// cause repeated power cycling. Omitted fields come from the supplied row
    /// unchecked. Recovery needs a target. Use 0.0.0.0 to clear it while off.
    pub fn port_recovery(
        current: PortRecovery,
        update: RecoveryUpdate,
    ) -> Result<Self, ChangeError> {
        if current.port == 0 {
            return Err(ChangeError::InvalidPort);
        }
        let enabled = flag(current.enabled, update.enabled);
        let target = update.target.unwrap_or(current.target);
        let supplied = update.target.is_some();
        let invalid = if target.is_unspecified() {
            enabled == 1 && (supplied || update.enabled.is_some())
        } else {
            supplied && matches!(target.octets()[0], 0 | 127 | 224..=255)
        };
        if invalid {
            return Err(ChangeError::InvalidTarget);
        }
        let mut value = vec![current.port];
        value.extend(target.octets());
        for (number, current, bounds, error) in [
            (
                update.startup_secs,
                current.startup_secs,
                30..=600,
                ChangeError::InvalidStartup,
            ),
            (
                update.interval_secs,
                current.interval_secs,
                10..=120,
                ChangeError::InvalidInterval,
            ),
            (
                update.failure_threshold,
                current.failure_threshold,
                1..=10,
                ChangeError::InvalidThreshold,
            ),
            (
                update.break_secs,
                current.break_secs,
                3..=120,
                ChangeError::InvalidBreak,
            ),
        ] {
            if number.is_some_and(|number| !bounds.contains(&number)) {
                return Err(error);
            }
            value.extend(number.unwrap_or(current).to_be_bytes());
        }
        value.push(enabled);
        Ok(Self {
            kind: Query::Recovery as u16,
            value,
        })
    }

    /// Set extended range on a port that the device advertises for this feature.
    pub fn extend(port: u8, enabled: bool) -> Result<Self, ChangeError> {
        if port == 0 {
            return Err(ChangeError::InvalidPort);
        }
        Ok(Self {
            kind: Query::Extend as u16,
            value: vec![port, u8::from(enabled)],
        })
    }

    /// Borrow the value for a change request.
    pub fn record(&self) -> Record<'_> {
        Record {
            kind: self.kind,
            value: &self.value,
        }
    }

    /// Read this table again for verification.
    pub fn selector(&self) -> Record<'static> {
        match self.kind {
            0x3500 | 0x3600 => Query::Power.record(),
            0x3700 | 0x3800 => Query::Recovery.record(),
            _ => Query::Extend.record(),
        }
    }

    /// Check the configuration in a fresh reply from the same switch.
    /// A missing or repeated target cannot confirm the result. Changing
    /// measurements and counters have no bearing on the configuration.
    pub fn matches(&self, reply: &ReadReply<'_>) -> Result<bool, DecodeError> {
        let mut found = false;
        for row in reply.records.iter().filter(|row| row.kind == self.kind) {
            row.reading()?;
            let bytes = row.value;
            if matches!(self.kind, 0x3600 | 0x3800 | 0x3900) && bytes[0] != self.value[0] {
                continue;
            }
            if found {
                return Ok(false);
            }
            found = true;
            let equal = match self.kind {
                // Six counter bytes precede the final enable flag in a reply.
                0x3800 => bytes[..13] == self.value[..13] && bytes[19] == self.value[13],
                _ => bytes.starts_with(&self.value),
            };
            if !equal {
                return Ok(false);
            }
        }
        Ok(found)
    }
}
