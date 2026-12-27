use crate::Page;
use crate::tests::page;

const FRAMES: &str =
    "<!DOCTYPE html><style>body{margin:0}@keyframes grow{from{width:100px;opacity:0}to{width:300px;opacity:1}}
    div{height:10px;width:50px}</style>";

fn shown(page: &Page) -> (f32, f32) {
    let node = page.document.by_id("a").expect("a");
    let style = page.looks.styles.get(&node).expect("styled");
    (page.bounds(node).expect("laid out").width, style.opacity)
}

fn animated(rule: &str) -> (f32, f32) {
    shown(&page(&format!("{FRAMES}<div id=a style='animation:{rule}'></div>")))
}

#[test]
fn a_paused_animation_stands_where_its_delay_puts_it() {
    assert_eq!(animated("grow 10s linear -5s paused"), (200.0, 0.5));
    assert_eq!(animated("grow 10s linear -7.5s paused reverse"), (150.0, 0.25));
    assert_eq!(animated("grow 10s linear -15s 2 paused alternate"), (200.0, 0.5));
}

#[test]
fn only_filled_animations_show_outside_their_time() {
    assert_eq!(animated("grow 1s linear 5s paused"), (50.0, 1.0));
    assert_eq!(animated("grow 1s linear 5s paused backwards"), (100.0, 0.0));
    assert_eq!(animated("grow 1s linear -5s paused"), (50.0, 1.0));
    assert_eq!(animated("grow 1s linear -5s paused forwards"), (300.0, 1.0));
}

#[test]
fn steps_and_unknown_names_are_handled() {
    assert_eq!(animated("grow 10s steps(2) -7s paused"), (200.0, 0.5));
    assert_eq!(animated("missing 10s linear -5s paused"), (50.0, 1.0));
    assert_eq!(animated("grow 0s infinite paused"), (50.0, 1.0));
}
