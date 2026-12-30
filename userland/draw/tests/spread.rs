use hxdraw::{Rect, spread, whole_scale};

const ROOM: Rect = Rect::new(20, 10, 760, 460);
const GAP: u32 = 16;

fn check(areas: &[Rect]) -> Vec<Rect> {
    let places = spread(areas, ROOM, GAP, whole_scale(5, 8));
    assert_eq!(places.len(), areas.len());
    for (i, place) in places.iter().enumerate() {
        assert_eq!(place.intersect(&ROOM), *place, "{place:?} leaves the room");
        for other in &places[i + 1..] {
            assert!(place.intersect(other).is_empty(), "{place:?} covers {other:?}");
        }
    }
    places
}

#[test]
fn windows_never_overlap_and_stay_inside() {
    for count in 0..=24 {
        let areas: Vec<Rect> = (0..count)
            .map(|i| {
                Rect::new(
                    i * 31 % 400,
                    i * 17 % 300,
                    300 + i as u32 * 40 % 700,
                    200 + i as u32 * 30 % 500,
                )
            })
            .collect();
        check(&areas);
    }
}

#[test]
fn a_lone_window_keeps_the_scale_of_the_card() {
    let places = check(&[Rect::new(0, 0, 800, 400)]);
    assert_eq!((places[0].width, places[0].height), (500, 250));
}

#[test]
fn neighbours_keep_their_sides() {
    let places = check(&[Rect::new(700, 0, 500, 700), Rect::new(0, 0, 500, 700)]);
    assert!(places[1].x < places[0].x);
}

#[test]
fn windows_without_a_size_are_no_trouble() {
    check(&[
        Rect::new(0, 0, 0, 0),
        Rect::new(0, 0, 1, 100_000),
        Rect::new(5, 5, 100_000, 1),
    ]);
}
