use nook_ui::parcel::{can_enter, name_of, pack, unpack};

#[test]
fn paths_survive_the_way_between_windows() {
    let paths = ["/home/user/Desktop/a b.txt", "/tmp/two\nlines"];
    assert_eq!(unpack(&pack(paths)), paths);
    assert!(unpack(&pack([])).is_empty());
}

#[test]
fn only_plain_absolute_paths_are_taken() {
    let bad = [
        "relative",
        "/",
        "/home/../etc/passwd",
        "/home/./x",
        "/home//x",
        "/home/x/",
        "",
    ];
    assert!(unpack(&pack(bad)).is_empty());
    assert_eq!(unpack(b"/good\0/bad\xff\0/also good"), ["/good", "/also good"]);
}

#[test]
fn a_folder_does_not_enter_itself_or_its_own_place() {
    assert!(can_enter("/home/a", "/tmp"));
    assert!(can_enter("/home/a", "/"));
    assert!(can_enter("/home/a", "/home/ab"));
    assert!(!can_enter("/home/a", "/home"));
    assert!(!can_enter("/home/a", "/home/"));
    assert!(!can_enter("/a", "/"));
    assert!(!can_enter("/home/a", "/home/a"));
    assert!(!can_enter("/home/a", "/home/a/b"));
    assert_eq!(name_of("/home/a b"), "a b");
}
