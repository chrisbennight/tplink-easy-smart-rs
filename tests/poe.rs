use std::net::Ipv4Addr;
use tplink_easy_smart::{
    DecodeError, ReadReply, Reading, Record,
    poe::{
        Change, ChangeError, Delivery, DeviceClass, Limit, PortUpdate, Priority, Query,
        RecoveryUpdate, Setting,
    },
};

const PORT: [u8; 14] = [24, 1, 2, 1, 74, 0, 37, 0, 69, 2, 28, 1, 74, 2];
const RECOVERY: [u8; 20] = [
    24, 192, 0, 2, 154, 2, 88, 0, 30, 0, 5, 0, 10, 0, 2, 1, 3, 3, 232, 1,
];

fn reply(records: Vec<Record<'_>>) -> ReadReply<'_> {
    ReadReply {
        switch_mac: [0; 6],
        host_mac: [0; 6],
        sequence: 1,
        records,
    }
}

#[test]
fn permission_delivery_and_class_are_independent() {
    let mut bytes = PORT;
    for (code, class) in [
        (330_u16, DeviceClass::Class0),
        (40, DeviceClass::Class1),
        (70, DeviceClass::Class2),
        (154, DeviceClass::Class3),
        (300, DeviceClass::Class4),
        (331, DeviceClass::Unavailable),
        (400, DeviceClass::Unknown(400)),
    ] {
        bytes[11..13].copy_from_slice(&code.to_be_bytes());
        let power = Record {
            kind: 0x3600,
            value: &bytes,
        }
        .reading()
        .unwrap()
        .power()
        .unwrap();
        assert_eq!(power.device_class, class);
        assert_eq!(power.limit, Limit::Automatic);
        assert_eq!(
            (power.power_dw, power.current_ma, power.voltage_dv),
            (37, 69, 540)
        );
    }
    for (index, state) in [
        Delivery::Off,
        Delivery::Starting,
        Delivery::Supplying,
        Delivery::Overload,
        Delivery::ShortCircuit,
        Delivery::NonstandardDevice,
        Delivery::HighVoltage,
        Delivery::LowVoltage,
        Delivery::HardwareFault,
        Delivery::Overtemperature,
        Delivery::Unknown(10),
    ]
    .into_iter()
    .enumerate()
    {
        bytes[13] = index as u8;
        let power = Record {
            kind: 0x3600,
            value: &bytes,
        }
        .reading()
        .unwrap()
        .power()
        .unwrap();
        assert_eq!(power.permission, Setting::Enabled);
        assert_eq!(power.delivery, state);
    }
}

#[test]
fn budget_uses_device_limits_and_ignores_changing_telemetry() {
    let row = Record {
        kind: 0x3500,
        value: &[9, 196, 0, 10, 9, 196, 0, 91, 9, 105],
    };
    let current = row.reading().unwrap();
    for invalid in [9, 2501] {
        assert_eq!(
            Change::budget(current, invalid).unwrap_err(),
            ChangeError::BudgetOutOfRange
        );
    }
    assert_eq!(
        Change::budget(current, 2500).unwrap().record().value,
        [9, 196]
    );
    let change = Change::budget(current, 10).unwrap();
    assert_eq!(
        change.selector(),
        Record {
            kind: 0x3600,
            value: &[]
        }
    );
    assert_eq!(
        change.record(),
        Record {
            kind: 0x3500,
            value: &[0, 10]
        }
    );
    assert!(!change.matches(&reply(vec![row])).unwrap());
    let new = Record {
        kind: 0x3500,
        value: &[0, 10, 0, 10, 9, 196, 0, 1, 0, 9],
    };
    assert!(change.matches(&reply(vec![new])).unwrap());
}

#[test]
fn power_changes_preserve_settings_but_do_not_replay_measurements() {
    let power = Record {
        kind: 0x3600,
        value: &PORT,
    }
    .reading()
    .unwrap()
    .power()
    .unwrap();
    let change = Change::port(
        power,
        PortUpdate {
            enabled: Some(false),
            ..Default::default()
        },
    )
    .unwrap();
    assert_eq!(
        change.record(),
        Record {
            kind: 0x3600,
            value: &[24, 0, 2, 1, 74]
        }
    );
    let after = Record {
        kind: 0x3600,
        value: &[24, 0, 2, 1, 74, 0, 0, 0, 0, 0, 0, 1, 75, 0],
    };
    let other = Record {
        kind: 0x3600,
        value: &[1; 14],
    };
    assert!(change.matches(&reply(vec![other, after])).unwrap());
    assert!(!change.matches(&reply(vec![other])).unwrap());
    assert!(!change.matches(&reply(vec![after, after])).unwrap());
    let update = PortUpdate {
        priority: Some(Priority::Middle),
        limit: Some(Limit::Deciwatts(300)),
        ..Default::default()
    };
    assert_eq!(
        Change::port(power, update).unwrap().record().value,
        [24, 1, 1, 1, 44]
    );
    for dw in [0, 301, 330] {
        assert_eq!(
            Change::port(
                power,
                PortUpdate {
                    limit: Some(Limit::Deciwatts(dw)),
                    ..update
                }
            )
            .unwrap_err(),
            ChangeError::InvalidLimit
        );
    }
    let mut future = power;
    future.priority = Priority::Unknown(6);
    let off = PortUpdate {
        enabled: Some(false),
        ..Default::default()
    };
    assert_eq!(
        Change::port(future, off).unwrap().record().value,
        [24, 0, 6, 1, 74]
    );
}

#[test]
fn recovery_and_extend_have_distinct_global_and_port_settings() {
    let global = Change::recovery(false);
    assert_eq!(
        global.record(),
        Record {
            kind: 0x3700,
            value: &[0]
        }
    );
    assert_eq!(
        global.selector(),
        Record {
            kind: 0x3800,
            value: &[]
        }
    );
    assert_eq!(
        global.record().reading().unwrap(),
        Reading::Recovery {
            enabled: Setting::Disabled
        }
    );
    let ext = Change::extend(24, true).unwrap();
    assert_eq!(
        ext.selector(),
        Record {
            kind: 0x3900,
            value: &[]
        }
    );
    assert_eq!(
        ext.record().reading().unwrap(),
        Reading::Extend {
            port: 24,
            enabled: Setting::Enabled
        }
    );
    assert_eq!(
        Change::extend(0, false).unwrap_err(),
        ChangeError::InvalidPort
    );
    let future = Record {
        kind: 0x3900,
        value: &[24, 8],
    };
    assert_eq!(
        future.reading().unwrap(),
        Reading::Extend {
            port: 24,
            enabled: Setting::Unknown(8)
        }
    );
    assert!(!ext.matches(&reply(vec![future])).unwrap());
    assert!(ext.matches(&reply(vec![ext.record()])).unwrap());
    assert!(global.matches(&reply(vec![global.record()])).unwrap());
}

#[test]
fn recovery_readback_checks_only_settings_and_requires_unique_target() {
    let row = Record {
        kind: 0x3800,
        value: &RECOVERY,
    };
    let Reading::PortRecovery(current) = row.reading().unwrap() else {
        panic!()
    };
    assert_eq!(current.port, 24);
    assert_eq!(current.target, Ipv4Addr::new(192, 0, 2, 154));
    assert_eq!(
        (
            current.startup_secs,
            current.interval_secs,
            current.failure_threshold,
            current.break_secs
        ),
        (600, 30, 5, 10)
    );
    assert_eq!(
        (current.failures, current.reboots, current.total_pings),
        (2, 259, 1000)
    );
    assert_eq!(current.enabled, Setting::Enabled);
    let change = Change::port_recovery(
        current,
        RecoveryUpdate {
            interval_secs: Some(120),
            ..Default::default()
        },
    )
    .unwrap();
    assert_eq!(change.selector(), Query::Recovery.record());
    assert_eq!(
        change.record(),
        Record {
            kind: 0x3800,
            value: &[24, 192, 0, 2, 154, 2, 88, 0, 120, 0, 5, 0, 10, 1]
        }
    );
    assert!(!change.matches(&reply(vec![row])).unwrap());
    let mut after = RECOVERY;
    after[8] = 120;
    after[13..19].fill(0);
    let updated = Record {
        kind: 0x3800,
        value: &after,
    };
    assert!(change.matches(&reply(vec![updated])).unwrap());
    assert!(!change.matches(&reply(vec![updated, updated])).unwrap());
    assert!(change.matches(&reply(vec![change.record()])).is_err());
    after[19] = 0;
    assert!(
        !change
            .matches(&reply(vec![Record {
                kind: 0x3800,
                value: &after
            }]))
            .unwrap()
    );
}

#[test]
fn recovery_validates_target_and_timers() {
    let Reading::PortRecovery(current) = (Record {
        kind: 0x3800,
        value: &RECOVERY,
    })
    .reading()
    .unwrap() else {
        panic!()
    };
    let base = RecoveryUpdate::default();
    for target in [[0, 0, 0, 0], [127, 0, 0, 1], [224, 1, 2, 3]] {
        let update = RecoveryUpdate {
            target: Some(target.into()),
            ..base
        };
        assert_eq!(
            Change::port_recovery(current, update).unwrap_err(),
            ChangeError::InvalidTarget
        );
    }
    for (update, error) in [
        (
            RecoveryUpdate {
                startup_secs: Some(29),
                ..base
            },
            ChangeError::InvalidStartup,
        ),
        (
            RecoveryUpdate {
                interval_secs: Some(121),
                ..base
            },
            ChangeError::InvalidInterval,
        ),
        (
            RecoveryUpdate {
                failure_threshold: Some(11),
                ..base
            },
            ChangeError::InvalidThreshold,
        ),
        (
            RecoveryUpdate {
                break_secs: Some(2),
                ..base
            },
            ChangeError::InvalidBreak,
        ),
    ] {
        assert_eq!(Change::port_recovery(current, update).unwrap_err(), error);
    }
}

#[test]
fn unsupported_layouts_are_rejected() {
    for (kind, expected) in [(0x3700, 1), (0x3800, 20), (0x3900, 2)] {
        for actual in [0, expected - 1, expected + 1] {
            let row = Record {
                kind,
                value: &[0; 21][..actual],
            };
            assert_eq!(
                row.reading(),
                Err(DecodeError::UnexpectedLength {
                    kind,
                    expected,
                    actual
                })
            );
        }
    }
}
