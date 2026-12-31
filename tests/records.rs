use tplink_easy_smart::{DecodeError, Reading, Record, records};

#[test]
fn power_budget_and_repeated_ports_preserve_order_and_unknowns() {
    let payload = [
        // Synthetic records in wire order.
        0x35, 0, 0, 10, 9, 196, 0, 10, 9, 196, 0, 91, 9, 105, // Budget
        0x36, 0, 0, 14, 24, 1, 2, 1, 44, 0, 37, 0, 69, 2, 28, 1, 74, 2, // Port 24, powered
        0x52, 1, 0, 2, 0xaa, 0xbb, // Unknown
        0x36, 0, 0, 14, 1, 1, 2, 1, 74, 0, 0, 0, 0, 0, 0, 1, 75, 0, // Port 1, idle
        0xff, 0xff, 0, 0, // End
    ];
    let rows = records(&payload)
        .map(|r| r?.reading())
        .collect::<Result<Vec<_>, _>>()
        .unwrap();
    assert_eq!(
        rows,
        [
            Reading::Budget {
                limit_dw: 2500,
                minimum_dw: 10,
                maximum_dw: 2500,
                used_dw: 91,
                remaining_dw: 2409
            },
            Reading::PortPower {
                port: 24,
                admin_state: 1,
                priority: 2,
                limit_code: 300,
                power_dw: 37,
                current_ma: 69,
                voltage_dv: 540,
                device_class_code: 330,
                delivery_state: 2
            },
            Reading::Other(Record {
                kind: 0x5201,
                value: &[0xaa, 0xbb]
            }),
            Reading::PortPower {
                port: 1,
                admin_state: 1,
                priority: 2,
                limit_code: 330,
                power_dw: 0,
                current_ma: 0,
                voltage_dv: 0,
                device_class_code: 331,
                delivery_state: 0
            },
        ]
    );
    let opaque_bytes = format!("{:?}", [0xaa_u8, 0xbb]);
    assert!(!format!("{:?}", rows[2]).contains(&opaque_bytes));
}

#[test]
fn ethernet_counters_are_unsigned_and_link_codes_are_preserved() {
    let row = Record {
        kind: 0x4000,
        value: &[
            28, 1, 77, 1, 2, 3, 4, 0, 0, 0, 0, 255, 255, 255, 255, 0x80, 0, 0, 1,
        ],
    };
    assert_eq!(
        row.reading(),
        Ok(Reading::Ethernet {
            port: 28,
            admin_state: 1,
            link_speed_code: 77,
            tx_good: 0x01020304,
            tx_bad: 0,
            rx_good: u32::MAX,
            rx_bad: 0x80000001
        })
    );
}

#[test]
fn framing_errors_end_iteration_and_never_pass_as_empty_replies() {
    for (bytes, err) in [
        (&[][..], DecodeError::MissingTerminator),
        (&[1, 2, 3], DecodeError::TruncatedHeader),
        (
            &[1, 2, 255, 255, 0],
            DecodeError::TruncatedValue {
                kind: 258,
                declared: 65535,
                available: 1,
            },
        ),
        (&[255, 255, 0, 1, 0], DecodeError::InvalidTerminator),
        (&[255, 255, 0, 0, 0], DecodeError::InvalidTerminator),
    ] {
        let mut rows = records(bytes);
        assert_eq!(rows.next(), Some(Err(err)));
        assert_eq!(rows.next(), None);
    }
    assert_eq!(records(&[255, 255, 0, 0]).next(), None);
    let mut rows = records(&[1, 2, 0, 0]);
    assert_eq!(
        rows.next(),
        Some(Ok(Record {
            kind: 258,
            value: &[]
        }))
    );
    assert_eq!(rows.next(), Some(Err(DecodeError::MissingTerminator)));
}

#[test]
fn unexpected_layouts_do_not_decode_as_familiar_records() {
    for (kind, expected) in [(0x3500, 10), (0x3600, 14), (0x4000, 19)] {
        for actual in [0, expected - 1, expected + 1] {
            let row = Record {
                kind,
                value: &[0; 20][..actual],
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
