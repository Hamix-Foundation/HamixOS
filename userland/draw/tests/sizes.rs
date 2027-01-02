use hxdraw::screen_sizes;

#[test]
fn the_own_size_comes_first_and_only_once() {
    let sizes = screen_sizes((1920, 1080), (1920, 1080));
    assert_eq!(sizes[0], (1920, 1080));
    assert_eq!(sizes.iter().filter(|&&size| size == (1920, 1080)).count(), 1);
    assert!(sizes.contains(&(1280, 720)));
}

#[test]
fn nothing_exceeds_the_largest_size() {
    assert_eq!(
        screen_sizes((1280, 800), (1280, 800)),
        [(1280, 800), (1280, 720), (1152, 720), (1024, 768)]
    );
    assert_eq!(screen_sizes((800, 600), (800, 600)), [(800, 600)]);
    assert!(screen_sizes((1280, 800), (2560, 1600)).contains(&(1920, 1080)));
}
