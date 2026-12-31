use tplink_easy_smart::profile::{PowerScreens, Profile};

#[test]
fn exact_revisions_select_distinct_screens() {
    let first = Profile::lookup(b"TL-SG1016DE 1.0", None).unwrap();
    assert!(!first.report_suppression);
    let modern = Profile::lookup(b"TL-SG1016DE 7.0", None).unwrap();
    assert!(modern.report_suppression && modern.led);
    assert_eq!(modern.vlan_management, None);
    for (version, expected) in [
        ("1.0.2 Build 20250401", true),
        ("1.0.1 Build 20250401", false),
    ] {
        let profile = Profile::lookup(b"TL-SG1024DE 7.0", Some(version.as_bytes())).unwrap();
        assert_eq!(profile.vlan_management, Some(expected));
    }
    assert!(Profile::lookup(b"TL-SG1016DE 7.20", None).is_none());
    assert!(Profile::lookup(b"TL-SG1016DE", None).is_none());
}

#[test]
fn power_menu_depends_on_hardware_and_build() {
    use PowerScreens::{All, ConfigurationAndRecovery, RecoveryAndExtend, UnknownExtend};
    let profile = |version: &str| {
        Profile::lookup(b"TL-SG1016PE 2.0", Some(version.as_bytes()))
            .unwrap()
            .power
    };
    assert_eq!(profile("1.0.0 Build 20200419"), ConfigurationAndRecovery);
    assert_eq!(profile("1.0.0 Build 20200420"), All);
    assert_eq!(profile("1.0.0"), UnknownExtend);
    let compact = Profile::lookup(b"TL-SG108PE 4.20", None).unwrap();
    assert!(compact.sg10xe);
    assert_eq!(compact.power, RecoveryAndExtend);
    assert_eq!(
        Profile::lookup(b"TL-SG108PE 2.0", None).unwrap().power,
        PowerScreens::None
    );
}
