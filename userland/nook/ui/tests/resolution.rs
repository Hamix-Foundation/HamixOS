use nook_ui::resolution::Resolution;

#[test]
fn a_saved_resolution_reads_back() {
    let size = Resolution {
        width: 1920,
        height: 1080,
    };
    assert_eq!(Resolution::parse(&size.to_string()), Some(size));
    assert_eq!(Resolution::parse(" 1920x1080 "), Some(size));
}

#[test]
fn nonsense_is_no_resolution() {
    for text in [
        "",
        "x",
        "1920",
        "1920x",
        "0x1080",
        "1920x0",
        "-1x5",
        "1920x1080x3",
        "99999999999x1",
    ] {
        assert_eq!(Resolution::parse(text), None, "{text}");
    }
}

#[test]
fn shapes_have_their_usual_names() {
    let shape = |width, height| Resolution { width, height }.shape();
    assert_eq!(shape(1366, 768), "16:9");
    assert_eq!(shape(1280, 800), "16:10");
    assert_eq!(shape(1024, 768), "4:3");
    assert_eq!(shape(1280, 1024), "5:4");
    assert_eq!(shape(2560, 1080), "ultrawide");
}
