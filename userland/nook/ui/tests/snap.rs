use hxdraw::Rect;
use nook_ui::snap::{Zone, attracted, brought_inside};

const SCREEN: (u32, u32) = (1280, 800);
const WORK: Rect = Rect::new(0, 0, 1281, 765);

#[test]
fn the_edges_of_the_screen_choose_a_place() {
    let cases = [
        ((0, 400), Some(Zone::Left)),
        ((1279, 400), Some(Zone::Right)),
        ((600, 0), Some(Zone::Whole)),
        ((0, 10), Some(Zone::TopLeft)),
        ((1279, 790), Some(Zone::BottomRight)),
        ((600, 799), None),
        ((600, 400), None),
    ];
    for (at, zone) in cases {
        assert_eq!(Zone::under(at, SCREEN, WORK), zone, "{at:?}");
    }
}

#[test]
fn a_panel_at_the_top_is_the_edge_to_reach() {
    let below = Rect::new(0, 48, 1280, 752);
    assert_eq!(Zone::under((600, 50), SCREEN, below), Some(Zone::Whole));
    assert_eq!(Zone::under((600, 20), SCREEN, below), Some(Zone::Whole));
    assert_eq!(Zone::under((600, 51), SCREEN, below), None);
    assert_eq!(Zone::under((0, 130), SCREEN, below), Some(Zone::TopLeft));
}

#[test]
fn halves_and_quarters_leave_no_gap() {
    let (left, right) = (Zone::Left.area(WORK), Zone::Right.area(WORK));
    assert_eq!(
        (left.right(), left.width + right.width),
        (i64::from(right.x), WORK.width)
    );
    let quarters = [Zone::TopLeft, Zone::TopRight, Zone::BottomLeft, Zone::BottomRight];
    let covered: u64 = quarters.iter().map(|zone| zone.area(WORK).area()).sum();
    assert_eq!(covered, WORK.area());
}

#[test]
fn a_near_window_sticks_and_a_far_one_does_not() {
    assert_eq!(attracted(Rect::new(7, -6, 300, 200), WORK), (0, 0));
    assert_eq!(attracted(Rect::new(975, 560, 300, 200), WORK), (981, 565));
    assert_eq!(attracted(Rect::new(40, 90, 300, 200), WORK), (40, 90));
}

#[test]
fn a_window_stays_on_a_smaller_screen() {
    let work = Rect::new(0, 30, 1024, 700);
    let inside = Rect::new(100, 100, 300, 200);
    assert_eq!(brought_inside(inside, work, true), inside);
    assert_eq!(
        brought_inside(Rect::new(900, 700, 300, 200), work, true),
        Rect::new(724, 530, 300, 200)
    );
    assert_eq!(brought_inside(Rect::new(-50, -50, 1900, 1000), work, true), work);
    assert_eq!(
        brought_inside(Rect::new(10, 40, 1100, 100), work, false),
        Rect::new(0, 40, 1100, 100)
    );
}
