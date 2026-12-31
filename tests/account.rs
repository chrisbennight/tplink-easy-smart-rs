use std::ffi::{CStr, CString};
use tplink_easy_smart::account::Replacement;

fn synthetic() -> CString {
    let mut bytes = [0u8; 16];
    getrandom::fill(&mut bytes).unwrap();
    CString::new(bytes.map(|byte| b'A' + byte % 26)).unwrap()
}

#[test]
fn replacement_uses_the_complete_ordered_bundle_without_copying() {
    let fields = std::array::from_fn::<_, 4, _>(|_| synthetic());
    let replacement = Replacement::new(&fields[2], &fields[3]).unwrap();
    let rows = replacement.records(&fields[0], &fields[1]);
    assert_eq!(rows.map(|row| row.kind), [0x0200, 0x0201, 0x0202, 0x0203]);
    for (row, field) in rows.iter().zip(&fields) {
        assert!(std::ptr::eq(row.value, field.to_bytes_with_nul()));
        let expected = format!(
            "Record {{ kind: {}, length: {} }}",
            row.kind,
            row.value.len()
        );
        assert!(format!("{row:?}") == expected, "unexpected record metadata");
    }
}

#[test]
fn reject_unrepresentable_or_empty_replacement_fields() {
    let good = synthetic();
    let oversized = CString::new(vec![1; u16::MAX as usize]).unwrap();
    for bad in [
        c"",
        CStr::from_bytes_with_nul(&[255, 0]).unwrap(),
        &oversized,
    ] {
        for result in [Replacement::new(&good, bad), Replacement::new(bad, &good)] {
            let Err(error) = result else {
                panic!("accepted invalid field")
            };
            assert_eq!(error.kind(), std::io::ErrorKind::InvalidInput);
            assert!(!error.to_string().contains(good.to_str().unwrap()));
        }
    }
}
