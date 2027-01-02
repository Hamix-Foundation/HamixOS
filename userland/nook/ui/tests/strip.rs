use hxdraw::Rect;
use nook_ui::panel::Edge;
use nook_ui::strip::{Strip, Tuck};

const SCREEN: (u32, u32) = (1280, 800);
const MS: u64 = 1_000_000;

#[test]
fn the_panel_and_the_rest_fill_the_screen() {
    for edge in Edge::ALL {
        let strip = Strip::new(SCREEN, edge, 36, false);
        let (area, clear) = (strip.area(), strip.clear());
        assert_eq!(area.union(&clear), Rect::sized(1280, 800), "{edge:?}");
        assert!(area.intersect(&clear).is_empty(), "{edge:?}");
        assert_eq!(strip.usable(), clear);
        let kept = strip.reserved();
        assert_eq!(kept.top + kept.bottom + kept.left + kept.right, 36);
    }
}

#[test]
fn a_hiding_panel_leaves_one_line_and_reserves_nothing() {
    for edge in Edge::ALL {
        let strip = Strip::new(SCREEN, edge, 36, true);
        let seen = strip.shown(0).intersect(&Rect::sized(1280, 800));
        assert_eq!(seen.width.min(seen.height), 1, "{edge:?}");
        assert_eq!(strip.usable(), Rect::sized(1280, 800));
        assert_eq!(strip.reserved(), Default::default());
        assert!(strip.shown(500).intersect(&strip.area()).width > 0);
    }
}

#[test]
fn popups_open_beside_the_panel() {
    let at = |edge| Strip::new(SCREEN, edge, 36, true).beside((200, 100), 10, 6, 50);
    assert_eq!(at(Edge::Bottom), Rect::new(50, 668, 200, 100));
    assert_eq!(at(Edge::Top), Rect::new(50, 32, 200, 100));
    assert_eq!(at(Edge::Left), Rect::new(32, 50, 200, 100));
    assert_eq!(at(Edge::Right), Rect::new(1048, 50, 200, 100));
    let point = |edge| Strip::new(SCREEN, edge, 36, false).menu_point((7, 9), 4);
    assert_eq!((point(Edge::Bottom), point(Edge::Top)), ((7, 760), (7, 40)));
    assert_eq!((point(Edge::Left), point(Edge::Right)), ((40, 9), (1240, 9)));
}

#[test]
fn a_thick_panel_fits_a_tiny_screen() {
    let strip = Strip::new((20, 10), Edge::Left, 36, false);
    assert_eq!((strip.area(), strip.clear().width), (Rect::new(0, 0, 20, 10), 0));
}

#[test]
fn the_panel_hides_after_a_pause_and_comes_back() {
    let mut tuck = Tuck::default();
    assert_eq!(tuck.step(0, true, true), None);
    assert_eq!(tuck.step(0, false, true), Some(500 * MS));
    assert_eq!(tuck.step(200 * MS, false, true), Some(300 * MS));
    assert_eq!(tuck.shown(), 1000);
    let mut now = 500 * MS;
    while let Some(wait) = tuck.step(now, false, true) {
        now += wait;
    }
    assert_eq!(tuck.shown(), 0);
    assert!((600 * MS..800 * MS).contains(&now), "{now}");
    assert_eq!(tuck.step(now + MS, false, true), None);
    let began = now;
    while let Some(wait) = tuck.step(now, true, true) {
        now += wait;
    }
    assert_eq!(tuck.shown(), 1000);
    assert!(now - began < 200 * MS);
}

#[test]
fn a_short_visit_still_brings_the_whole_panel() {
    let mut tuck = Tuck::default();
    tuck.step(0, false, false);
    tuck.step(500 * MS, false, false);
    assert_eq!(tuck.shown(), 0);
    let mut now = 1000 * MS;
    assert!(tuck.step(now, true, true).is_some());
    for _ in 0..12 {
        now += 16 * MS;
        tuck.step(now, false, true);
    }
    assert_eq!(tuck.shown(), 1000);
}

#[test]
fn without_animations_the_panel_jumps() {
    let mut tuck = Tuck::default();
    assert_eq!(tuck.step(0, false, false), Some(500 * MS));
    assert_eq!(tuck.step(500 * MS, false, false), None);
    assert_eq!(tuck.shown(), 0);
    assert_eq!(tuck.step(501 * MS, true, false), None);
    assert_eq!(tuck.shown(), 1000);
}
