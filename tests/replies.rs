use tplink_easy_smart::{DecodeError, ReadReply, Record};

const SWITCH: [u8; 6] = [2, 3, 4, 5, 6, 7];
const SEQUENCE: u16 = 0x89ab;

// Synthetic reply with a single unknown record and a nonzero header tail.
static PACKET: [u8; 42] = [
    1, 2, 2, 3, 4, 5, 6, 7, 2, 8, 9, 10, 11, 12, 0x89, 0xab,
    // Status, length, fragment field and unused tail.
    0, 0, 0, 0, 0, 42, 0, 0, 0, 0, 0, 1, 0, 0, 0, 2,
    // The unknown record is followed by the empty end marker.
    0x77, 0x88, 0, 2, 11, 22, 0xff, 0xff, 0, 0,
];

#[test]
fn discovery_reports_the_responder_and_borrows_values() {
    let reply = ReadReply::parse(&PACKET, SEQUENCE, None).unwrap();
    assert_eq!(reply.switch_mac, SWITCH);
    assert_eq!(reply.host_mac, [2, 8, 9, 10, 11, 12]);
    assert_eq!(reply.sequence, SEQUENCE);
    assert_eq!(
        reply.records,
        [Record {
            kind: 0x7788,
            value: &[11, 22]
        }]
    );
    assert_eq!(reply.records[0].value.as_ptr(), PACKET[36..].as_ptr());
}

#[test]
fn only_a_matching_failure_is_a_device_error() {
    let mut packet = PACKET;
    packet[20..22].copy_from_slice(&36u16.to_be_bytes());
    packet.copy_within(38.., 32);
    let empty = &mut packet[..36];
    assert!(
        ReadReply::parse(empty, SEQUENCE, Some(SWITCH))
            .unwrap()
            .records
            .is_empty()
    );

    empty[16..20].copy_from_slice(&(-70000i32).to_be_bytes());
    assert_eq!(
        ReadReply::parse(empty, SEQUENCE, Some(SWITCH)),
        Err(DecodeError::DeviceError(-70000))
    );
    assert_eq!(
        ReadReply::parse(empty, SEQUENCE + 1, Some(SWITCH)),
        Err(DecodeError::SequenceMismatch)
    );
    assert_eq!(
        ReadReply::parse(empty, SEQUENCE, Some([2; 6])),
        Err(DecodeError::SwitchMismatch)
    );
}

#[test]
fn rejects_incomplete_and_unrelated_packets_before_returning_records() {
    for n in 0..PACKET.len() {
        assert!(ReadReply::parse(&PACKET[..n], SEQUENCE, None).is_err());
    }
    for (offset, byte, error) in [
        (0, 2, DecodeError::UnsupportedVersion(2)),
        (1, 4, DecodeError::UnexpectedOperation(4)),
        (
            21,
            41,
            DecodeError::ReplyLength {
                declared: 41,
                actual: 42,
            },
        ),
        (22, 1, DecodeError::MoreFragments),
        (23, 1, DecodeError::MoreFragments),
        (41, 1, DecodeError::InvalidTerminator),
    ] {
        let mut packet = PACKET;
        packet[offset] = byte;
        assert_eq!(ReadReply::parse(&packet, SEQUENCE, None), Err(error));
    }
}
