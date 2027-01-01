use std::net::Ipv4Addr;
use tplink_easy_smart::switching::{
    Change, ChangeError, MulticastGroup, QosMode as Mode, Query, Speed, Storm,
    Switching::{self, *},
};
use tplink_easy_smart::{DecodeError, ReadReply, Reading, Record, records};

fn row(kind: u16, value: &[u8]) -> Switching<'_> {
    let Reading::Switching(row) = (Record { kind, value }).reading().unwrap() else {
        panic!("missing switching record")
    };
    row
}

#[test]
fn port_settings_keep_negotiated_state_and_both_mirror_directions() {
    assert_eq!(
        row(0x1000, &[28, 1, 3, 1, 87, 1, 0]),
        Port {
            port: 28,
            admin_state: 1,
            group: 3,
            configured_speed: 1,
            link_speed: 87,
            configured_flow: 1,
            active_flow: 0
        }
    );
    assert_eq!(
        row(0x1200, &[3, 0x80, 0, 0, 1]),
        Aggregation {
            group: 3,
            members: 0x80000001
        }
    );
    assert_eq!(
        row(0x4100, &[1, 7, 0, 0, 0, 8, 0, 1, 0, 0]),
        Mirror {
            enabled: 1,
            destination: 7,
            ingress: 8,
            egress: 65536
        }
    );
    assert_eq!(row(0x4300, &[1]), LoopPrevention(1));
}

#[test]
fn learned_groups_can_share_a_record() {
    let MulticastGroups(g) = row(
        0x1101,
        &[
            239, 0, 1, 2, 1, 2, 0, 0, 0, 3, 224, 0, 0, 7, 0, 1, 1, 0, 0, 0,
        ],
    ) else {
        panic!()
    };
    assert!(g.iter().eq([
        MulticastGroup {
            address: Ipv4Addr::new(239, 0, 1, 2),
            vlan: 258,
            members: 3
        },
        MulticastGroup {
            address: Ipv4Addr::new(224, 0, 0, 7),
            vlan: 1,
            members: 1 << 24
        },
    ]));
    let MulticastGroups(g) = row(0x1101, &[]) else {
        panic!()
    };
    assert_eq!(g.iter().len(), 0);
    assert_eq!(row(0x1100, &[0]), Snooping(0));
    assert_eq!(row(0x1102, &[2]), ReportSuppression(2));
}

#[test]
fn vlan_names_end_at_nul_and_port_numbers_are_one_based() {
    let request = Query::TaggedVlans.record();
    assert_eq!(
        request,
        Record {
            kind: 0x2201,
            value: &[]
        }
    );
    let bytes = [
        0x22, 1, 0, 14, 1, 44, 0, 0, 0, 5, 0, 0, 0, 4, b'x', 0xff, 0, b'y', 0x22, 2, 0, 3, 1, 1,
        44, 0xff, 0xff, 0, 0,
    ];
    let mut rows = records(&bytes).map(|r| r.unwrap().reading().unwrap());
    assert_eq!(
        rows.next(),
        Some(Reading::Switching(TaggedVlan {
            vlan: 300,
            members: 5,
            tagged: 4,
            name: b"x\xff"
        }))
    );
    assert_eq!(
        rows.next(),
        Some(Reading::Switching(PortVlanId { port: 1, pvid: 300 }))
    );
    assert_eq!(rows.next(), None);
    assert_eq!(row(0x2200, &[1]), TaggedMode(1));
    assert_eq!(row(0x2203, &[32]), TaggedVlanLimit(32));
    assert_eq!(row(0x2208, &[1]), TaggedManagement(1));
    assert_eq!(row(0x2209, &[1, 44]), ManagementVlan(300));
}

#[test]
fn port_groups_and_management_masks_have_distinct_types() {
    assert_eq!(
        row(0x2000, &[1, 24]),
        MtuVlan {
            enabled: 1,
            uplink: 24
        }
    );
    assert_eq!(row(0x2100, &[1]), PortVlanMode(1));
    assert_eq!(
        row(0x2101, &[2, 0, 0, 0, 9]),
        PortVlan {
            vlan: 2,
            members: 9
        }
    );
    assert_eq!(row(0x2102, &[8]), PortVlanLimit(8));
    assert_eq!(row(0x2204, &[0]), MtuManagement(0));
    assert_eq!(row(0x2205, &[0, 0, 1, 1]), MtuManagementMask(257));
    assert_eq!(row(0x2206, &[1]), PortManagement(1));
    assert_eq!(row(0x2207, &[0, 0x80, 0, 0]), PortManagementMask(1 << 23));
}

#[test]
fn rates_include_the_flag_and_all_four_rate_bytes() {
    assert_eq!(row(0x3000, &[0]), QosMode(0));
    assert_eq!(
        row(0x3001, &[1, 3]),
        Priority {
            port: 1,
            priority: 3
        }
    );
    let rate = [12, 7, 0, 1, 0, 64];
    assert_eq!(
        row(0x3100, &rate),
        Ingress {
            port: 12,
            flag: 7,
            kbps: 65600
        }
    );
    assert_eq!(
        row(0x3101, &rate),
        Egress {
            port: 12,
            flag: 7,
            kbps: 65600
        }
    );
    assert_eq!(
        row(0x3200, &[12, 1, 0, 1, 1, 0, 0, 2, 0]),
        StormControl {
            port: 12,
            flag: 1,
            unknown_unicast: 0,
            multicast: 1,
            broadcast: 1,
            kbps: 512
        }
    );
}

#[test]
fn malformed_lengths_do_not_create_partial_entries() {
    for (kind, len) in [
        (0x4300, 0),
        (0x1200, 6),
        (0x1101, 11),
        (0x2201, 9),
        (0x3200, 8),
    ] {
        assert!(matches!(
            (Record {
                kind,
                value: &[0; 11][..len]
            })
            .reading(),
            Err(DecodeError::UnexpectedLength { .. })
        ));
    }
}

fn reply<'a>(rows: &[(u16, &'a [u8])]) -> ReadReply<'a> {
    ReadReply {
        switch_mac: [1; 6],
        host_mac: [2; 6],
        sequence: 3,
        records: rows
            .iter()
            .map(|&(kind, value)| Record { kind, value })
            .collect(),
    }
}

#[test]
fn port_readback_ignores_negotiated_state_but_requires_one_configured_match() {
    let change = Change::port(8, true, Speed::Auto, true).unwrap();
    assert_eq!(
        change.records(),
        [Record {
            kind: 0x1000,
            value: &[8, 1, 0, 1, 0, 1, 0]
        }]
    );
    let port = (0x1000, &[8, 1, 2, 1, 6, 1, 0][..]);
    let other = (0x1000, &[7, 1, 1, 1, 6, 1, 1][..]);
    assert!(change.matches(&reply(&[other, port])).unwrap());
    assert!(!change.matches(&reply(&[other])).unwrap());
    assert!(!change.matches(&reply(&[port, port])).unwrap());
    assert!(
        !change
            .matches(&reply(&[(0x1000, &[8, 1, 2, 1, 6, 0, 1])]))
            .unwrap()
    );
    assert!(change.matches(&reply(&[(0x1000, &[])])).is_err());
    assert!(Change::port(0, true, Speed::Auto, false).is_err());
    assert_eq!(
        Change::port(8, true, Speed::Full100, true)
            .unwrap()
            .records()[0]
            .value,
        [8, 1, 0, 5, 0, 1, 0]
    );
}

#[test]
fn mirror_and_aggregation_use_big_endian_masks_and_explicit_removal() {
    let mirror = Change::mirror(3, 1 << 31, 2).unwrap();
    assert!(
        mirror
            .matches(&reply(&[(0x4100, &[1, 3, 128, 0, 0, 0, 0, 0, 0, 2])]))
            .unwrap()
    );
    assert!(
        Change::disable_mirror()
            .matches(&reply(&[(0x4100, &[0; 10])]))
            .unwrap()
    );
    assert!(Change::mirror(32, 0, 1 << 31).is_err());
    assert!(Change::mirror(0, 1, 0).is_err());
    assert!(Change::mirror(1, 0, 0).is_err());
    let group = Change::aggregation(2, 0x300).unwrap();
    assert!(
        group
            .matches(&reply(&[
                (0x1200, &[1, 0, 0, 0, 3]),
                (0x1200, &[2, 0, 0, 3, 0])
            ]))
            .unwrap()
    );
    assert!(
        Change::aggregation(2, 0)
            .unwrap()
            .matches(&reply(&[(0x1200, &[2, 0, 0, 0, 0])]))
            .unwrap()
    );
    assert!(Change::aggregation(2, 1).is_err());
}

#[test]
fn igmp_layouts_and_loop_prevention_have_independent_readback() {
    let basic = Change::snooping(true);
    let flag = reply(&[(0x1100, &[1])]);
    assert_eq!(basic.records(), flag.records);
    assert!(basic.matches(&flag).unwrap());
    let igmp = Change::igmp(true, false);
    assert_eq!(igmp.selector(), Query::Snooping.record());
    assert_eq!(
        igmp.records(),
        [
            Record {
                kind: 0x1100,
                value: &[1]
            },
            Record {
                kind: 0x1102,
                value: &[0]
            }
        ]
    );
    assert!(
        igmp.matches(&reply(&[(0x1102, &[0]), (0x1100, &[1])]))
            .unwrap()
    );
    assert!(!igmp.matches(&reply(&[(0x1100, &[1])])).unwrap());
    assert!(
        Change::loop_prevention(false)
            .matches(&reply(&[(0x4300, &[0])]))
            .unwrap()
    );
}

#[test]
fn priority_writes_need_the_whole_table_in_port_mode() {
    let mode = reply(&[(0x3000, &[0])]);
    let other = reply(&[(0x3000, &[2])]);
    assert!(Change::qos_mode(Mode::Dscp).matches(&other).unwrap());
    let levels = reply(&[(0x3001, &[2, 1]), (0x3001, &[1, 2])]);
    let edit = [(2, 3)];
    let change = Change::priorities(&mode, &levels, 2, &edit).unwrap();
    let after = reply(&[(0x3001, &[1, 2]), (0x3001, &[2, 3])]);
    assert_eq!(change.records(), after.records);
    assert!(change.matches(&after).unwrap());
    assert!(!change.matches(&levels).unwrap());
    let extra = reply(&[(0x3001, &[1, 2]), (0x3001, &[2, 3]), (0x3001, &[3, 0])]);
    assert!(!change.matches(&extra).unwrap());
    assert!(Change::priorities(&mode, &levels, 3, &edit).is_err());
    assert!(Change::priorities(&other, &levels, 2, &edit).is_err());
    assert!(Change::priorities(&mode, &levels, 2, &[(1, 2), (1, 3)]).is_err());
    assert!(Change::priorities(&mode, &levels, 2, &[(1, 4)]).is_err());
    let mut foreign = levels;
    foreign.switch_mac[0] = 2;
    assert!(Change::priorities(&mode, &foreign, 2, &edit).is_err());
}

#[test]
fn ingress_and_storm_limits_cannot_replace_each_other() {
    let classes = Storm {
        broadcast: true,
        ..Storm::default()
    };
    let no_ingress = reply(&[(0x3100, &[3, 0, 0, 0, 0, 0])]);
    let no_storm = reply(&[(0x3200, &[3, 0, 0, 0, 0, 0, 0, 0, 0])]);
    let ingress = reply(&[(0x3100, &[3, 1, 0, 0, 0, 64])]);
    let storm = reply(&[(0x3200, &[3, 1, 0, 0, 1, 0, 0, 2, 0])]);
    let change = Change::storm_control(3, 512, classes, Some(&no_ingress)).unwrap();
    assert_eq!(change.records(), storm.records);
    assert!(change.matches(&storm).unwrap());
    assert!(
        Change::ingress(3, 64, Some(&no_storm))
            .unwrap()
            .matches(&ingress)
            .unwrap()
    );
    assert_eq!(
        Change::ingress(3, 64, Some(&storm)).err(),
        Some(ChangeError::LimiterConflict)
    );
    assert_eq!(
        Change::storm_control(3, 512, classes, Some(&ingress)).err(),
        Some(ChangeError::LimiterConflict)
    );
    assert!(Change::ingress(3, 64, None).is_err());
    assert!(Change::ingress(1, 64, Some(&no_storm)).is_err());
    assert!(
        Change::ingress(3, 0, None)
            .unwrap()
            .matches(&no_ingress)
            .unwrap()
    );
    assert!(Change::storm_control(3, 0, classes, None).is_err());
    assert!(Change::egress(3, 65).is_err());
    assert!(Change::egress(3, 1_000_064).is_err());
    assert!(
        Change::egress(3, 1_000_000)
            .unwrap()
            .matches(&reply(&[(0x3101, &[3, 1, 0, 15, 66, 64])]))
            .unwrap()
    );
}

#[test]
fn utility_group_size_and_mirror_checks_are_profile_specific() {
    // Destination 32, ingress 1 and egress 2.
    let mirror = reply(&[(0x4100, &[1, 32, 0, 0, 0, 1, 0, 0, 0, 2])]);
    for mask in [5, 6, 0x80000004] {
        assert_eq!(
            Change::utility_aggregation(1, mask, Some(&mirror)).err(),
            Some(ChangeError::MirrorConflict)
        );
    }
    for mask in [12, 60] {
        assert!(Change::utility_aggregation(1, mask, Some(&mirror)).is_ok());
    }
    assert!(Change::utility_aggregation(1, 0, None).is_ok());
    assert!(Change::utility_aggregation(1, 12, None).is_err());
    assert!(Change::utility_aggregation(1, 4, Some(&mirror)).is_err());
    assert_eq!(
        Change::utility_aggregation(1, 124, Some(&mirror)).err(),
        Some(ChangeError::TooManyMembers)
    );
    assert!(Change::aggregation(1, 124).is_ok());
}

#[test]
fn utility_mirror_requires_each_involved_port_outside_a_group() {
    let rows = |group| [1, 1, group, 1, 6, 0, 0];
    let free = rows(0);
    let member = rows(1);
    let destination = [32, 1, 0, 1, 6, 0, 0];
    let check = |table: &ReadReply<'_>| Change::utility_mirror(32, 1, 0, table).err();
    assert_eq!(
        check(&reply(&[(0x1000, &free), (0x1000, &destination)])),
        None
    );
    assert_eq!(
        check(&reply(&[(0x1000, &member), (0x1000, &destination)])),
        Some(ChangeError::MirrorConflict)
    );
    assert_eq!(
        check(&reply(&[
            (0x1000, &free),
            (0x1000, &[32, 1, 1, 1, 6, 0, 0])
        ])),
        Some(ChangeError::MirrorConflict)
    );
    assert_eq!(
        check(&reply(&[(0x1000, &free)])),
        Some(ChangeError::IncompleteSnapshot)
    );
    assert_eq!(
        check(&reply(&[(0x1000, &free), (0x1000, &free)])),
        Some(ChangeError::DuplicatePort)
    );
}
