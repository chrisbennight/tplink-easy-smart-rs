//! Conversions between core readings and the values Python sees.

use easy_smart::{
    DecodeError, ReadReply, Reading,
    client::Device,
    poe::{self, DeviceClass, Setting},
    switching::{Speed, Switching},
    system::System,
};
use pyo3::prelude::*;
use std::{collections::BTreeMap, fmt::Debug};

macro_rules! data {
    ($(struct $name:ident { $($field:ident: $kind:ty,)* })*) => {$(
        #[pyclass(frozen, get_all, eq)]
        #[derive(Clone, Debug, Default, PartialEq)]
        pub struct $name { $(pub $field: $kind,)* }

        #[pymethods]
        impl $name {
            fn __repr__(&self) -> String {
                format!("{self:?}")
            }
        }
    )*};
}

data! {
    struct SwitchInfo {
        mac: String,
        address: String,
        netmask: Option<String>,
        gateway: Option<String>,
        dhcp: Option<bool>,
        model: Option<String>,
        name: Option<String>,
        hardware: Option<String>,
        firmware: Option<String>,
    }

    struct Port {
        port: u8,
        enabled: Option<bool>,
        speed: String,
        flow_control: Option<bool>,
        link: String,
        link_mbps: Option<u16>,
        flow_control_active: Option<bool>,
    }

    struct Counters {
        port: u8,
        tx_good: u32,
        tx_bad: u32,
        rx_good: u32,
        rx_bad: u32,
    }

    struct PoeBudget {
        limit_w: f64,
        minimum_w: f64,
        maximum_w: f64,
        used_w: f64,
        remaining_w: f64,
    }

    struct PoePort {
        port: u8,
        enabled: Option<bool>,
        priority: String,
        limit_w: Option<Limit>,
        status: String,
        power_w: f64,
        current_ma: u16,
        voltage_v: f64,
        device_class: Option<u8>,
    }

    struct PoeRecoveryPort {
        port: u8,
        enabled: Option<bool>,
        target: Option<String>,
        startup_s: u16,
        interval_s: u16,
        failure_threshold: u16,
        break_s: u16,
        failures: u16,
        reboots: u16,
        total_pings: u16,
    }

    struct Snapshot {
        info: SwitchInfo,
        ports: Vec<Port>,
        counters: Option<Vec<Counters>>,
        poe_budget: Option<PoeBudget>,
        poe_ports: Option<Vec<PoePort>>,
        poe_recovery_enabled: Option<bool>,
        poe_recovery_ports: Option<Vec<PoeRecoveryPort>>,
        poe_extended: Option<BTreeMap<u8, Option<bool>>>,
        led: Option<bool>,
    }

    struct CableResult {
        port: u8,
        condition: String,
        distance: Option<i32>,
    }
}

/// A limit in watts, or the word "auto".
#[derive(Clone, Debug, PartialEq, FromPyObject, IntoPyObject)]
pub enum Limit {
    Watts(f64),
    Word(String),
}

pub const SPEEDS: [(Speed, &str, Option<u16>); 6] = [
    (Speed::Auto, "auto", None),
    (Speed::Half10, "10-half", Some(10)),
    (Speed::Full10, "10-full", Some(10)),
    (Speed::Half100, "100-half", Some(100)),
    (Speed::Full100, "100-full", Some(100)),
    (Speed::Full1000, "1000-full", Some(1000)),
];

/// Turn a core variant into text, such as `ShortCircuit` to `short-circuit`
/// and `Unknown(12)` to `unknown-12`.
pub fn name(value: impl Debug) -> String {
    let mut text = String::new();
    for c in format!("{value:?}").chars() {
        match c {
            '(' => text.push('-'),
            ')' => (),
            _ if c.is_ascii_uppercase() && !text.is_empty() => {
                text.extend(['-', c.to_ascii_lowercase()]);
            }
            _ => text.push(c.to_ascii_lowercase()),
        }
    }
    text
}

fn speed(code: u8) -> (String, Option<u16>) {
    match SPEEDS.iter().find(|(speed, ..)| *speed as u8 == code) {
        Some((_, name, mbps)) => ((*name).into(), *mbps),
        None => (format!("unknown-{code}"), None),
    }
}

pub fn flag(code: impl Into<Setting>) -> Option<bool> {
    match code.into() {
        Setting::Disabled => Some(false),
        Setting::Enabled => Some(true),
        Setting::Unknown(_) => None,
    }
}

fn tenths(value: u16) -> f64 {
    f64::from(value) / 10.0
}

pub fn info(device: Device, reply: &ReadReply<'_>) -> SwitchInfo {
    let mut info = SwitchInfo {
        mac: device.mac.map(|byte| format!("{byte:02x}")).join(":"),
        address: device.address.ip().to_string(),
        ..Default::default()
    };
    let text = |bytes| Some(String::from_utf8_lossy(bytes).into_owned());
    // One odd field must not hide the switch, so it stays None.
    for record in &reply.records {
        let Ok(Reading::System(field)) = record.reading() else {
            continue;
        };
        match field {
            System::Netmask(ip) => info.netmask = Some(ip.to_string()),
            System::Gateway(ip) => info.gateway = Some(ip.to_string()),
            System::Dhcp(code) => info.dhcp = flag(code),
            System::Model(value) => info.model = text(value),
            System::Description(value) => info.name = text(value),
            System::Hardware(value) => info.hardware = text(value),
            System::Firmware(value) => info.firmware = text(value),
            _ => (),
        }
    }
    info
}

impl Snapshot {
    /// Add the tables in one reply. Return how many records were recognized.
    pub fn add(&mut self, reply: &ReadReply<'_>) -> Result<usize, DecodeError> {
        let mut used = 0;
        for record in &reply.records {
            let reading = record.reading()?;
            used += 1;
            if let Some(power) = reading.power() {
                let ports = self.poe_ports.get_or_insert_default();
                ports.push(power.into());
                continue;
            }
            match reading {
                Reading::Switching(Switching::Port {
                    port,
                    admin_state,
                    configured_speed,
                    link_speed,
                    configured_flow,
                    active_flow,
                    ..
                }) => {
                    let (link, link_mbps) = match link_speed {
                        0 => ("down".into(), None),
                        code => speed(code),
                    };
                    self.ports.push(Port {
                        port,
                        enabled: flag(admin_state),
                        speed: speed(configured_speed).0,
                        flow_control: flag(configured_flow),
                        link,
                        link_mbps,
                        flow_control_active: flag(active_flow),
                    });
                }
                Reading::Ethernet {
                    port,
                    tx_good,
                    tx_bad,
                    rx_good,
                    rx_bad,
                    ..
                } => self.counters.get_or_insert_default().push(Counters {
                    port,
                    tx_good,
                    tx_bad,
                    rx_good,
                    rx_bad,
                }),
                Reading::Budget {
                    limit_dw,
                    minimum_dw,
                    maximum_dw,
                    used_dw,
                    remaining_dw,
                } => {
                    self.poe_budget = Some(PoeBudget {
                        limit_w: tenths(limit_dw),
                        minimum_w: tenths(minimum_dw),
                        maximum_w: tenths(maximum_dw),
                        used_w: tenths(used_dw),
                        remaining_w: tenths(remaining_dw),
                    });
                }
                Reading::Recovery { enabled } => self.poe_recovery_enabled = flag(enabled),
                Reading::PortRecovery(row) => {
                    let ports = self.poe_recovery_ports.get_or_insert_default();
                    ports.push(row.into());
                }
                Reading::Extend { port, enabled } => {
                    let ports = self.poe_extended.get_or_insert_default();
                    ports.insert(port, flag(enabled));
                }
                Reading::System(System::Led(code)) => self.led = flag(code),
                _ => used -= 1,
            }
        }
        Ok(used)
    }
}

impl From<poe::Power> for PoePort {
    fn from(row: poe::Power) -> Self {
        Self {
            port: row.port,
            enabled: flag(row.permission),
            priority: name(row.priority),
            limit_w: match row.limit {
                poe::Limit::Automatic => Some(Limit::Word("auto".into())),
                poe::Limit::Deciwatts(dw) => Some(Limit::Watts(tenths(dw))),
                poe::Limit::Unknown(_) => None,
            },
            status: name(row.delivery),
            power_w: tenths(row.power_dw),
            current_ma: row.current_ma,
            voltage_v: tenths(row.voltage_dv),
            device_class: match row.device_class {
                DeviceClass::Class0 => Some(0),
                DeviceClass::Class1 => Some(1),
                DeviceClass::Class2 => Some(2),
                DeviceClass::Class3 => Some(3),
                DeviceClass::Class4 => Some(4),
                DeviceClass::Unavailable | DeviceClass::Unknown(_) => None,
            },
        }
    }
}

impl From<poe::PortRecovery> for PoeRecoveryPort {
    fn from(row: poe::PortRecovery) -> Self {
        Self {
            port: row.port,
            enabled: flag(row.enabled),
            target: (!row.target.is_unspecified()).then(|| row.target.to_string()),
            startup_s: row.startup_secs,
            interval_s: row.interval_secs,
            failure_threshold: row.failure_threshold,
            break_s: row.break_secs,
            failures: row.failures,
            reboots: row.reboots,
            total_pings: row.total_pings,
        }
    }
}
