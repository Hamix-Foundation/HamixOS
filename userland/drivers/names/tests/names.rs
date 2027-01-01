use hxpci_names::find;

const IDS: &str = include_str!("../pci.ids");

#[test]
fn known_adapters_have_the_name_people_know() {
    let named = |vendor, device| find(IDS, (vendor, device)).unwrap_or_default();
    assert_eq!(named(0x8086, 0x1916), "Intel HD Graphics 520");
    assert_eq!(named(0x1002, 0x1114), "AMD Radeon 840M / 860M Graphics");
    assert_eq!(named(0x1af4, 0x1050), "Red Hat Virtio 1.0 GPU");
    assert_eq!(named(0x15ad, 0x0405), "VMware SVGA II Adapter");
}

#[test]
fn unknown_adapters_have_no_name() {
    assert_eq!(find(IDS, (0x8086, 0xffff)), None);
    assert_eq!(find(IDS, (0xfffe, 0x0001)), None);
}

#[test]
fn damaged_lists_are_survived() {
    for text in [
        "",
        "8086",
        "8086  Intel",
        "\t1916  Lost",
        "8086  [\n\t1916  []",
        "zzzz  Bad\n\tyyyy  Bad",
    ] {
        assert!(find(text, (0x8086, 0x1916)).is_none_or(|name| !name.is_empty()));
    }
}

#[test]
fn a_device_of_the_next_vendor_is_not_taken() {
    let ids = "0001  First\n\t0002  One\n0003  Second\n\t0004  Two\n";
    assert_eq!(find(ids, (1, 4)), None);
    assert_eq!(find(ids, (3, 4)).as_deref(), Some("Second Two"));
}
