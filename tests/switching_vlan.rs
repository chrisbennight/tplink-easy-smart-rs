use tplink_easy_smart::{
    ReadReply, Record,
    switching::{Change, ChangeError, Management, Query},
};

fn reply<'a>(rows: &[(u16, &'a [u8])]) -> ReadReply<'a> {
    ReadReply {
        switch_mac: [2; 6],
        host_mac: [1; 6],
        sequence: 3,
        records: rows
            .iter()
            .map(|&(kind, value)| Record { kind, value })
            .collect(),
    }
}

#[test]
fn mode_and_management_are_separate_changes() {
    assert_eq!(Change::mtu_vlan(None).unwrap().records()[0].value, &[0, 1]);
    assert!(Change::mtu_vlan(Some(0)).is_err());
    assert!(
        Change::port_vlan_mode(true)
            .matches(&reply(&[(0x2100, &[1])]))
            .unwrap()
    );
    assert!(
        Change::tagged_mode(false)
            .matches(&reply(&[(0x2200, &[0])]))
            .unwrap()
    );
    let mtu = Change::management(Management::MtuPorts(0x8100)).unwrap();
    assert_eq!(mtu.selector(), Query::MtuVlan.record());
    assert!(mtu.matches(&reply(&[(0x2205, &[0, 0, 129, 0])])).unwrap());
    assert!(Change::management(Management::PortBasedPorts(0)).is_err());
    let tagged = Change::management(Management::TaggedVlan(300)).unwrap();
    assert!(tagged.matches(&reply(&[(0x2209, &[1, 44])])).unwrap());
}

#[test]
fn port_groups_move_members_to_and_from_the_default() {
    let mode = (0x2100, &[1][..]);
    let limit = (0x2102, &[8][..]);
    let start = reply(&[mode, limit, (0x2101, &[1, 0, 0, 0, 255])]);
    let group = (0x2101, &[2, 0, 0, 0, 96][..]);
    let after = reply(&[mode, limit, group, (0x2101, &[1, 0, 0, 0, 159])]);
    let change = Change::port_vlan(&start, 2, 96).unwrap();
    assert_eq!(
        change.records(),
        [Record {
            kind: group.0,
            value: group.1
        }]
    );
    assert!(change.matches(&after).unwrap());
    assert!(!change.matches(&reply(&[mode, limit, group])).unwrap());
    assert!(
        Change::port_vlan(&after, 2, 0)
            .unwrap()
            .matches(&start)
            .unwrap()
    );
    let empty = Record {
        kind: 0x2101,
        value: &[3, 0, 0, 0, 0],
    };
    let mut with_empty = after;
    with_empty.records.push(empty);
    let remove = Change::port_vlan(&with_empty, 2, 0).unwrap();
    assert!(!remove.matches(&start).unwrap());
    let mut kept = reply(&[mode, limit, (0x2101, &[1, 0, 0, 0, 255])]);
    kept.records.push(empty);
    assert!(remove.matches(&kept).unwrap());
    assert!(Change::port_vlan(&start, 2, 255).is_err());
    assert!(Change::port_vlan(&with_empty, 9, 1).is_err());
    assert!(Change::port_vlan(&with_empty, 3, 256).is_err());
}

const MODE: (u16, &[u8]) = (0x2200, &[1]);
const LIMIT: (u16, &[u8]) = (0x2203, &[2]);
const DEFAULT: (u16, &[u8]) = (0x2201, &[0, 1, 0, 0, 0, 7, 0, 0, 0, 0, 0]);
const EXTRA: (u16, &[u8]) = (0x2201, &[1, 44, 0, 0, 0, 5, 0, 0, 0, 4, b'x', 0]);

#[test]
fn tagged_updates_verify_surviving_rows_including_deletions() {
    let before = reply(&[MODE, LIMIT, DEFAULT]);
    let after = reply(&[MODE, LIMIT, EXTRA, DEFAULT]);
    let add = Change::tagged_vlan(&before, 300, 5, 4, "x").unwrap();
    assert_eq!(
        add.records(),
        [Record {
            kind: 0x2201,
            value: EXTRA.1
        }]
    );
    assert!(add.matches(&after).unwrap());
    assert!(!add.matches(&reply(&[MODE, LIMIT, EXTRA, EXTRA])).unwrap());
    let delete = Change::tagged_vlan(&after, 300, 0, 0, "").unwrap();
    assert!(delete.matches(&before).unwrap());
    assert!(!delete.matches(&reply(&[MODE, LIMIT])).unwrap());
    assert!(!delete.matches(&after).unwrap());
    assert!(
        delete
            .matches(&reply(&[MODE, LIMIT, (0x2201, &[])]))
            .is_err()
    );
    assert_eq!(
        Change::tagged_vlan(&after, 301, 1, 0, "").err(),
        Some(ChangeError::TableFull)
    );
    assert!(Change::tagged_vlan(&after, 300, 1, 0, "new").is_ok());
    let overlap = reply(&[
        MODE,
        LIMIT,
        DEFAULT,
        (0x2201, &[0, 2, 0, 0, 0, 7, 0, 0, 0, 0, 0]),
    ]);
    assert!(Change::tagged_vlan(&overlap, 1, 0, 0, "").is_err());
    assert!(Change::tagged_vlan(&after, 1, 1, 0, "lost").is_err());
    assert!(Change::tagged_vlan(&before, 300, 1, 2, "").is_err());
    assert!(Change::tagged_vlan(&before, 300, 1, 0, "bad name").is_err());
}

#[test]
fn pvids_require_known_vlans_and_unique_ports() {
    let current = reply(&[MODE, LIMIT, DEFAULT, EXTRA]);
    let update = Change::pvids(&current, &[(1, 300), (2, 1)]).unwrap();
    let after = reply(&[(0x2202, &[1, 1, 44]), (0x2202, &[2, 0, 1])]);
    assert_eq!(update.records(), after.records);
    assert!(update.matches(&after).unwrap());
    assert!(!update.matches(&reply(&[(0x2202, &[2, 0, 1])])).unwrap());
    assert!(Change::pvids(&current, &[(1, 1), (1, 300)]).is_err());
    assert!(Change::pvids(&current, &[(1, 301)]).is_err());
    assert!(Change::pvids(&reply(&[(0x2200, &[0]), LIMIT, DEFAULT]), &[(1, 1)]).is_err());
}
