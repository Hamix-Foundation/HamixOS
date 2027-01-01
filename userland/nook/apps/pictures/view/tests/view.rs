use nook_pictures_view::{Size, View, is_picture};

const ROOM: Size = Size {
    width: 800,
    height: 600,
};

const fn size(width: u32, height: u32) -> Size {
    Size { width, height }
}

#[test]
fn a_small_picture_keeps_its_size_in_the_middle() {
    let shown = View::default().placement(size(100, 50), ROOM);
    assert_eq!((shown.x, shown.y, shown.size), (350, 275, size(100, 50)));
}

#[test]
fn a_large_picture_fits_the_room() {
    let wide = View::default().placement(size(4000, 1000), ROOM);
    assert_eq!((wide.x, wide.y, wide.size), (0, 200, size(800, 200)));
    let tall = View::default().placement(size(1000, 6000), ROOM);
    assert_eq!((tall.x, tall.y, tall.size), (350, 0, size(100, 600)));
}

#[test]
fn an_extreme_picture_keeps_at_least_one_pixel() {
    let line = View::default().placement(size(16000, 1), ROOM);
    assert_eq!(line.size, size(800, 1));
    assert_eq!(View::default().placement(size(10, 20), size(0, 0)).size, size(1, 1));
}

#[test]
fn zoom_walks_the_steps_and_returns() {
    let picture = size(1600, 1200);
    let mut view = View::default();
    assert_eq!(view.percent(picture, ROOM), 50);
    view.zoom_in(picture, ROOM);
    assert_eq!(view.percent(picture, ROOM), 75);
    view.zoom_out(picture, ROOM);
    view.zoom_out(picture, ROOM);
    assert_eq!(view.percent(picture, ROOM), 25);
    (0..20).for_each(|_| view.zoom_in(picture, ROOM));
    assert_eq!(view.percent(picture, ROOM), 800);
    view.show_whole();
    assert!(view.fits());
    view.show_actual(picture, ROOM);
    assert_eq!(view.placement(picture, ROOM).size, picture);
}

#[test]
fn a_moved_picture_never_leaves_a_gap() {
    let picture = size(1600, 1200);
    let mut view = View::default();
    view.move_by((500, 500), picture, ROOM);
    assert_eq!(view.placement(picture, ROOM).x, 0);
    view.show_actual(picture, ROOM);
    view.move_by((100, -50), picture, ROOM);
    let shown = view.placement(picture, ROOM);
    assert_eq!((shown.x, shown.y), (-300, -350));
    view.move_by((i32::MAX, i32::MIN), picture, ROOM);
    let shown = view.placement(picture, ROOM);
    assert_eq!((shown.x, shown.y), (0, -600));
}

#[test]
fn pictures_are_known_by_their_names() {
    assert!(is_picture("Sea.JPG") && is_picture("a.b.png"));
    assert!(!is_picture(".png") && !is_picture("png") && !is_picture("notes.txt"));
}
