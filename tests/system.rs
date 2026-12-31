use std::net::Ipv4Addr;
use tplink_easy_smart::{
    DecodeError, ReadReply, Reading, Record,
    system::{AddressProfile, Addressing, Change, ChangeError, Query, System},
};

const NAME: Record<'static> = Record {
    kind: 2,
    value: b"Lab-01\0",
};
const DHCP_OFF: Record<'static> = Record {
    kind: 9,
    value: &[0],
};
const IP: Record<'static> = Record {
    kind: 4,
    value: &[192, 0, 2, 17],
};
const MASK: Record<'static> = Record {
    kind: 5,
    value: &[255, 255, 255, 0],
};
const GW: Record<'static> = Record {
    kind: 6,
    value: &[192, 0, 2, 1],
};
const VLAN: Record<'static> = Record {
    kind: 11,
    value: &[1, 44],
};

fn reply(records: Vec<Record<'_>>) -> ReadReply<'_> {
    ReadReply {
        switch_mac: [2, 0, 0, 0, 0, 1],
        host_mac: [2, 0, 0, 0, 0, 2],
        sequence: 5,
        records,
    }
}

#[test]
fn identity_is_borrowed_and_retains_unknown_flag_codes() {
    for (kind, value, expected) in [
        (1, &b"Model\0\0"[..], System::Model(b"Model")),
        (2, b"Lab-01", System::Description(b"Lab-01")),
        (3, &[2, 0, 0, 0, 0, 1], System::Mac([2, 0, 0, 0, 0, 1])),
        (4, IP.value, System::Address([192, 0, 2, 17].into())),
        (5, MASK.value, System::Netmask([255, 255, 255, 0].into())),
        (6, GW.value, System::Gateway([192, 0, 2, 1].into())),
        (7, b"build\0", System::Firmware(b"build")),
        (8, &[0xff, 0], System::Hardware(&[0xff])),
        (9, &[1], System::Dhcp(1)),
        (10, &[28], System::PortCount(28)),
        (11, VLAN.value, System::ManagementVlan(300)),
        (12, &[3], System::Led(3)),
        (13, &[0], System::AutoSave(0)),
        (14, &[1], System::FactoryDefault(1)),
        (15, &[1, 2, 3, 4], System::FlashType(0x01020304)),
    ] {
        assert_eq!(
            Record { kind, value }.reading(),
            Ok(Reading::System(expected))
        );
    }
    for (kind, expected) in [(3, 6), (4, 4), (9, 1), (11, 2), (15, 4)] {
        for actual in [expected - 1, expected + 1] {
            assert_eq!(
                Record {
                    kind,
                    value: &[0; 7][..actual]
                }
                .reading(),
                Err(DecodeError::UnexpectedLength {
                    kind,
                    expected,
                    actual
                })
            );
        }
    }
}

#[test]
fn rename_preserves_address_settings_and_needs_a_matching_readback() {
    let current = reply(vec![NAME, DHCP_OFF, IP, MASK, GW]);
    let rename = Change::rename(&current, "Core-7").unwrap();
    let renamed = Record {
        kind: 2,
        value: b"Core-7\0",
    };
    assert_eq!(rename.selector(), Query::Information.record());
    assert_eq!(rename.records(), [renamed, DHCP_OFF, IP, MASK, GW]);
    assert!(!rename.matches(&current).unwrap());
    let mut after = reply(vec![renamed, IP, MASK, GW, DHCP_OFF]);
    assert!(rename.matches(&after).unwrap());
    after.switch_mac[5] = 7;
    assert!(!rename.matches(&after).unwrap());
    after.switch_mac = current.switch_mac;
    after.records.push(IP);
    assert!(!rename.matches(&after).unwrap());
    assert!(matches!(
        Change::rename(&after, "Lab"),
        Err(ChangeError::Duplicate(4))
    ));
    assert!(matches!(
        Change::rename(&reply(vec![IP, MASK, DHCP_OFF]), "Lab"),
        Err(ChangeError::Missing(6))
    ));
    for name in [
        "",
        "-name",
        "name-",
        "has space",
        "embedded\0end",
        &"a".repeat(33),
    ] {
        assert!(matches!(
            Change::rename(&current, name),
            Err(ChangeError::InvalidName)
        ));
    }
    assert!(Change::rename(&current, &"a".repeat(32)).is_ok());
}

#[test]
fn dhcp_profiles_preserve_different_fields() {
    let current = reply(vec![NAME, IP, MASK, GW, DHCP_OFF, VLAN]);
    let dhcp = Record {
        kind: 9,
        value: &[1],
    };
    let information =
        Change::address(&current, AddressProfile::Information, Addressing::Dhcp).unwrap();
    assert_eq!(information.records(), [NAME, dhcp, IP, MASK, GW]);
    let change =
        Change::address(&current, AddressProfile::ManagementVlan, Addressing::Dhcp).unwrap();
    assert_eq!(
        change.selector(),
        Record {
            kind: 9,
            value: &[]
        }
    );
    assert_eq!(
        change.records(),
        [
            dhcp,
            Record {
                kind: 4,
                value: &[0; 4]
            },
            Record {
                kind: 5,
                value: &[0; 4]
            },
            Record {
                kind: 6,
                value: &[0; 4]
            },
            VLAN
        ]
    );
    assert!(!change.matches(&reply(change.records())).unwrap());
    let lease = Record {
        kind: 4,
        value: &[192, 0, 2, 81],
    };
    for (ip, mask, expected) in [
        ([192, 0, 2, 255], [255, 255, 255, 0], false),
        ([192, 0, 2, 0], [255, 255, 255, 0], false),
        ([192, 0, 2, 255], [255, 255, 0, 0], true),
        ([192, 0, 2, 15], [255, 0, 255, 0], false),
    ] {
        let result = reply(vec![
            dhcp,
            Record {
                kind: 4,
                value: &ip,
            },
            Record {
                kind: 5,
                value: &mask,
            },
            GW,
            VLAN,
        ]);
        assert_eq!(change.matches(&result).unwrap(), expected);
    }
    let after = reply(vec![dhcp, lease, MASK, GW, VLAN]);
    assert!(change.matches(&after).unwrap());
    assert!(change.matches_at([192, 0, 2, 81].into(), &after).unwrap());
    assert!(!change.matches_at([192, 0, 2, 17].into(), &after).unwrap());
    let mut unrelated = reply(after.records.clone());
    unrelated.switch_mac[5] = 99;
    assert!(
        !change
            .matches_at([192, 0, 2, 81].into(), &unrelated)
            .unwrap()
    );
    assert!(!information.matches(&after).unwrap());
    assert!(
        information
            .matches(&reply(vec![NAME, dhcp, lease, MASK, GW]))
            .unwrap()
    );
    assert!(matches!(
        Change::address(
            &reply(vec![NAME]),
            AddressProfile::ManagementVlan,
            Addressing::Dhcp
        ),
        Err(ChangeError::Missing(11))
    ));
}

#[test]
fn management_vlan_and_static_address_are_explicit() {
    let current = reply(vec![NAME, IP, MASK, GW, DHCP_OFF, VLAN]);
    let vlan = Change::management_vlan(&current, 4094).unwrap();
    assert_eq!(
        vlan.records(),
        [
            DHCP_OFF,
            IP,
            MASK,
            GW,
            Record {
                kind: 11,
                value: &[15, 254]
            }
        ]
    );
    assert!(!vlan.matches(&current).unwrap());
    assert!(vlan.matches(&reply(vlan.records())).unwrap());
    for id in [0, 4095] {
        assert!(matches!(
            Change::management_vlan(&current, id),
            Err(ChangeError::InvalidVlan)
        ));
    }
    let set = |address: [u8; 4], mask: [u8; 4], gateway: Ipv4Addr| {
        Change::address(
            &current,
            AddressProfile::Information,
            Addressing::Static {
                address: address.into(),
                netmask: mask.into(),
                gateway,
            },
        )
    };
    let address = [192, 0, 2, 18];
    let mask = [255, 255, 255, 0];
    let none = Ipv4Addr::UNSPECIFIED;
    let ip = set(address, mask, none).unwrap();
    assert_eq!(
        ip.records(),
        [
            NAME,
            DHCP_OFF,
            Record {
                kind: 4,
                value: &address
            },
            MASK,
            Record {
                kind: 6,
                value: &[0; 4]
            }
        ]
    );
    assert!(matches!(
        set(address, [255, 0, 255, 0], none),
        Err(ChangeError::InvalidMask)
    ));
    for bad in [
        [0; 4],
        [127, 0, 0, 1],
        [192, 0, 2, 0],
        [192, 0, 2, 255],
        [224, 0, 0, 1],
    ] {
        assert!(matches!(
            set(bad, mask, none),
            Err(ChangeError::InvalidAddress)
        ));
    }
    assert!(matches!(
        set(address, mask, [192, 0, 3, 1].into()),
        Err(ChangeError::InvalidGateway)
    ));
    assert!(set([192, 0, 2, 0], [255, 255, 0, 0], none).is_ok());
}

#[test]
fn led_changes_require_one_well_formed_setting() {
    let led = Change::led(true);
    assert_eq!(
        led.records(),
        [Record {
            kind: 12,
            value: &[1]
        }]
    );
    assert_eq!(
        led.selector(),
        Record {
            kind: 12,
            value: &[]
        }
    );
    assert!(led.matches(&reply(led.records())).unwrap());
    assert!(led.matches(&reply(vec![led.selector()])).is_err());
    assert!(!led.matches(&reply(vec![])).unwrap());
}
