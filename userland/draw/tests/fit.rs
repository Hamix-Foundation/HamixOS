use hxdraw::{Fit, Rect};

fn drawn(fit: &Fit, pixels: &[u32], changed: Rect, screen: (u32, u32), target: &mut [u32]) {
    fit.draw(pixels, changed, |x, y, row| {
        let start = (y * screen.0 + x) as usize;
        assert!(x as usize + row.len() <= screen.0 as usize && y < screen.1);
        target[start..start + row.len()].copy_from_slice(row);
    });
}

fn noise(count: usize) -> Vec<u32> {
    (0..count as u32)
        .map(|i| i.wrapping_mul(0x9e37_79b9) | 0xff00_0000)
        .collect()
}

#[test]
fn the_shape_is_kept_and_centred() {
    let area = |source, screen| Fit::new(source, screen).unwrap().area();
    assert_eq!(area((1280, 720), (1920, 1080)), Rect::new(0, 0, 1920, 1080));
    assert_eq!(area((1024, 768), (1280, 800)), Rect::new(107, 0, 1066, 800));
    assert_eq!(area((1280, 720), (1280, 1024)), Rect::new(0, 152, 1280, 720));
    assert!(Fit::new((0, 720), (1920, 1080)).is_none());
    assert!(Fit::new((1280, 720), (1920, 0)).is_none());
}

#[test]
fn the_same_size_changes_nothing() {
    let size = (64, 48);
    let pixels = noise(64 * 48);
    let mut target = vec![0; pixels.len()];
    drawn(
        &Fit::new(size, size).unwrap(),
        &pixels,
        Rect::sized(64, 48),
        size,
        &mut target,
    );
    assert_eq!(target, pixels);
}

#[test]
fn one_colour_stays_one_colour() {
    let screen = (1366, 768);
    let fit = Fit::new((1024, 768), screen).unwrap();
    let mut target = vec![0; 1366 * 768];
    drawn(
        &fit,
        &vec![0xff12_80fe; 1024 * 768],
        Rect::sized(1024, 768),
        screen,
        &mut target,
    );
    let area = fit.area();
    for y in 0..768 {
        for x in 0..1366 {
            let expected = if area.contains(x, y) { 0xff12_80fe } else { 0 };
            assert_eq!(target[(y * 1366 + x) as usize], expected, "{x},{y}");
        }
    }
}

#[test]
fn a_changed_part_gives_the_same_picture_as_the_whole() {
    for (source, screen) in [((64, 48), (100, 80)), ((64, 48), (200, 75)), ((90, 50), (64, 64))] {
        let fit = Fit::new(source, screen).unwrap();
        let whole = Rect::sized(source.0, source.1);
        let count = (source.0 * source.1) as usize;
        let old = vec![0xff00_0000; count];
        let changed = Rect::new(13, 9, 17, 11);
        let noisy = noise(count);
        let mut new = old.clone();
        for y in changed.y..changed.y + 11 {
            for x in changed.x..changed.x + 17 {
                let at = (y as u32 * source.0 + x as u32) as usize;
                new[at] = noisy[at];
            }
        }
        let mut partly = vec![0; (screen.0 * screen.1) as usize];
        let mut wholly = partly.clone();
        drawn(&fit, &old, whole, screen, &mut partly);
        drawn(&fit, &new, changed, screen, &mut partly);
        drawn(&fit, &new, whole, screen, &mut wholly);
        assert!(partly == wholly, "{source:?} on {screen:?}");
    }
}

#[test]
fn a_change_outside_or_a_short_picture_draws_nothing() {
    let fit = Fit::new((64, 48), (128, 96)).unwrap();
    let refuse = |_: u32, _: u32, _: &[u32]| panic!("nothing should be drawn");
    fit.draw(&[0; 64 * 48], Rect::new(64, 0, 10, 10), refuse);
    fit.draw(&[0; 10], Rect::sized(64, 48), refuse);
}

#[test]
fn the_pointer_finds_its_place() {
    let fit = Fit::new((1024, 768), (1280, 800)).unwrap();
    assert_eq!(fit.point((0, 0)), (0, 0));
    assert_eq!(fit.point((107, 0)), (0, 0));
    assert_eq!(fit.point((640, 400)), (512, 384));
    assert_eq!(fit.point((1279, 799)), (1023, 767));
}
