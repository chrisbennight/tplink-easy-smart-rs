use tplink_easy_smart::{
    Record,
    maintenance::{self, BackupProfile, CableResult, CableTest, Condition, RestoreDevice},
};

const SWITCH: [u8; 6] = [2, 0, 0, 0, 0, 1];
const DEVICE: RestoreDevice<'static> = RestoreDevice {
    mac: SWITCH,
    model: b"Test",
    hardware: b"V6",
    firmware: b"1",
};
const OTHER: [u8; 6] = [2, 0, 0, 0, 0, 2];

#[test]
fn individual_actions_are_set_records() {
    for (record, kind, value) in [
        (
            maintenance::save(maintenance::ActionProfile::Utility),
            0x0900,
            &[][..],
        ),
        (maintenance::clear_statistics(), 0x4000, &[]),
        (
            maintenance::factory_reset(maintenance::ActionProfile::Utility),
            0x0500,
            &[],
        ),
        (maintenance::reboot(false), 0x0305, &[0]),
        (maintenance::reboot(true), 0x0305, &[1]),
    ] {
        assert_eq!(record, Record { kind, value });
    }
}

#[test]
fn cable_results_preserve_unknown_codes_and_signed_distance() {
    assert!(CableTest::new(0, 8).is_none());
    assert!(CableTest::new(9, 8).is_none());
    let test = CableTest::new(8, 8).unwrap();
    assert_eq!(
        test.record(),
        Record {
            kind: 0x4200,
            value: &[8, 1, 0, 0, 0, 0]
        }
    );
    for (code, condition) in [
        (0, Condition::NoResult),
        (1, Condition::Normal),
        (2, Condition::Open),
        (3, Condition::Short),
        (4, Condition::OpenAndShort),
        (5, Condition::CrossCable),
        (211, Condition::Unknown(211)),
    ] {
        let row = Record {
            kind: 0x4200,
            value: &[8, code, 0, 1, 2, 3],
        };
        assert_eq!(
            test.result(&[
                Record {
                    kind: 77,
                    value: &[]
                },
                row
            ])
            .unwrap(),
            CableResult {
                port: 8,
                condition,
                distance: 0x010203
            }
        );
    }
    let row = Record {
        kind: 0x4200,
        value: &[8, 0, 255, 255, 255, 255],
    };
    assert_eq!(test.result(&[row]).unwrap().distance, -1);
    assert!(test.result(&[row, row]).is_err());
    assert!(test.result(&[]).is_err());
    for value in [&[7, 0, 0, 0, 0, 0][..], &[8; 5], &[8; 7]] {
        assert!(
            test.result(&[Record {
                kind: 0x4200,
                value
            }])
            .is_err()
        );
    }
}

#[test]
fn two_complete_downloads_are_required_and_restore_is_scoped() {
    let mut file = vec![0; 2258];
    file[..4].copy_from_slice(&[0x23, 0x89, 0x23, 0x89]);
    let attempt = |mac, data: &[u8]| {
        let mut backup = BackupProfile::SG108E_V6.start(mac);
        for chunk in data.chunks(1400) {
            backup.push(chunk).unwrap();
        }
        backup
    };
    let good = || attempt(SWITCH, &file);
    let mut changed = file.clone();
    changed[2217] = 1;
    assert!(good().confirm(attempt(SWITCH, &changed)).is_err());
    assert!(good().confirm(attempt(OTHER, &file)).is_err());
    assert!(good().confirm(attempt(SWITCH, &file[..1400])).is_err());
    let verified = good().confirm(good()).unwrap();
    assert!(verified.as_bytes() == file);
    assert_eq!(verified.switch_mac(), SWITCH);
    let row = BackupProfile::SG108E_V6
        .restore(verified.as_bytes(), DEVICE, DEVICE)
        .unwrap();
    assert_eq!(row.kind, 0x0301);
    assert!(row.value == file);
    assert!(format!("{row:?}").len() < 100);
}

#[test]
fn invalid_fragment_invalidates_the_entire_attempt() {
    let p = BackupProfile::new(9, 5, [1, 2, 3, 4]).unwrap();
    let first = &[1, 2, 3, 4, 5];
    let last = &[6, 7, 8, 9];
    let empty = || p.start(SWITCH);
    for bad in [&[0; 5][..], last, &[], &[1, 2, 3, 4, 5, 6]] {
        let mut attempt = empty();
        assert!(attempt.push(bad).is_err());
        assert!(attempt.push(first).is_err());
    }
    let partial = || {
        let mut attempt = empty();
        attempt.push(first).unwrap();
        attempt
    };
    assert!(partial().confirm(partial()).is_err());
    assert!(partial().push(first).is_err());
    let mut extra = partial();
    extra.push(last).unwrap();
    assert!(extra.push(last).is_err());
    assert!(extra.confirm(partial()).is_err());
    assert!(BackupProfile::new(9, 10, [0; 4]).is_none());
    assert!(BackupProfile::new(4, 3, [0; 4]).is_none());
}

#[test]
fn restore_limit_is_separate_from_download_size() {
    for length in [8000, 8001] {
        let p = BackupProfile::new(length, 1000, [7; 4]).unwrap();
        let attempt = || {
            let mut download = p.start(SWITCH);
            for chunk in vec![7; length].chunks(1000) {
                download.push(chunk).unwrap();
            }
            download
        };
        let config = attempt().confirm(attempt()).unwrap();
        assert_eq!(
            p.restore(config.as_bytes(), DEVICE, DEVICE).is_ok(),
            length == 8000
        );
    }
}

#[test]
fn saved_file_needs_the_expected_profile_and_matching_device() {
    let p = BackupProfile::new(6, 4, [1, 2, 3, 4]).unwrap();
    let file = &[1, 2, 3, 4, 5, 6];
    let row = p.restore(file, DEVICE, DEVICE).unwrap();
    assert_eq!(row.kind, 0x0301);
    assert!(std::ptr::eq(row.value, &file[..]));
    for bad in [&file[..5], &[9, 2, 3, 4, 5, 6], &[1, 2, 3, 4, 5, 6, 7]] {
        assert!(p.restore(bad, DEVICE, DEVICE).is_err());
    }
    for wrong in [
        RestoreDevice {
            mac: OTHER,
            ..DEVICE
        },
        RestoreDevice {
            model: b"Other",
            ..DEVICE
        },
        RestoreDevice {
            hardware: b"V7",
            ..DEVICE
        },
        RestoreDevice {
            firmware: b"2",
            ..DEVICE
        },
    ] {
        assert!(p.restore(file, DEVICE, wrong).is_err());
    }
    for missing in [
        RestoreDevice {
            firmware: b"",
            ..DEVICE
        },
        RestoreDevice {
            mac: [0; 6],
            ..DEVICE
        },
        RestoreDevice {
            mac: [255; 6],
            ..DEVICE
        },
        RestoreDevice {
            model: b"Test\0",
            ..DEVICE
        },
    ] {
        assert!(p.restore(file, missing, missing).is_err());
    }
}
