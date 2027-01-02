use hxdraw::{Axis, Color, Damage, Font, Image, ImageMut, Radii, Rect, Shape, text_width};

#[test]
fn blending_is_premultiplied_source_over() {
    let red = Color::rgb(255, 0, 0);
    let half_blue = Color::rgba(0, 0, 255, 128);
    assert_eq!(half_blue.0, 0x8000_0080);
    let mixed = half_blue.over(red);
    assert_eq!(mixed.alpha(), 255);
    assert_eq!(mixed.0 & 0xff, 0x80);
    assert!((((mixed.0 >> 16) & 0xff) as i32 - 127).abs() <= 1);
    assert_eq!(Color::TRANSPARENT.over(red), red);
    assert_eq!(red.over(half_blue), red);
    assert_eq!(Color::rgb(1, 2, 3).swap_red_blue(), Color::rgb(3, 2, 1));
}

#[test]
fn fade_matches_exact_scaling() {
    for alpha in [0u32, 1, 127, 128, 254, 255] {
        for value in [0u32, 1, 128, 255] {
            let c = Color(value << 24 | value << 16 | value << 8 | value).fade(alpha);
            let expected = ((value * alpha) as f64 / 255.0).round() as u32;
            assert!(((c.0 & 0xff) as i32 - expected as i32).abs() <= 1, "{value} * {alpha}");
            assert_eq!(c.0 & 0xff, (c.0 >> 24) & 0xff);
        }
    }
}

#[test]
fn rectangles_clip_without_overflow() {
    let a = Rect::new(10, 10, 20, 20);
    assert_eq!(a.intersect(&Rect::new(20, 0, 100, 15)), Rect::new(20, 10, 10, 5));
    assert!(a.intersect(&Rect::new(40, 40, 5, 5)).is_empty());
    assert_eq!(a.union(&Rect::new(0, 0, 5, 5)), Rect::new(0, 0, 30, 30));
    let huge = Rect::new(i32::MAX - 1, i32::MAX - 1, u32::MAX, u32::MAX);
    assert_eq!(
        huge.intersect(&Rect::sized(100, 100)),
        Rect::new(i32::MAX - 1, i32::MAX - 1, 0, 0)
    );
    assert!(Rect::new(i32::MIN, i32::MIN, u32::MAX, u32::MAX).contains(0, 0));
    assert!(!a.contains(30, 10));
}

#[test]
fn damage_merges_and_stays_bounded() {
    let mut d = Damage::new();
    d.add(Rect::new(0, 0, 10, 10));
    d.add(Rect::new(5, 5, 10, 10));
    assert_eq!(d.rects(), &[Rect::new(0, 0, 15, 15)]);
    d.add(Rect::new(100, 100, 1, 1));
    assert_eq!(d.rects().len(), 2);
    for i in 0..100 {
        d.add(Rect::new(i * 20, 500, 2, 2));
    }
    assert!(d.rects().len() <= hxdraw::MAX_DAMAGE);
    let covers = |x, y| d.rects().iter().any(|r| r.contains(x, y));
    assert!(covers(0, 0) && covers(101, 101) && covers(1980, 501));
}

#[test]
fn drawing_is_clipped_to_the_image() {
    let mut pixels = vec![0u32; 8 * 4];
    let mut image = ImageMut::new(&mut pixels, 6, 4, 8).unwrap();
    image.fill(Rect::new(-2, -2, 4, 4), Color::WHITE);
    image.fill(Rect::new(4, 3, 100, 100), Color::rgb(1, 2, 3));
    image.outline(Rect::sized(6, 4), 1, Color::rgba(0, 0, 0, 0));
    assert_eq!(pixels[0], Color::WHITE.0);
    assert_eq!(pixels[1], Color::WHITE.0);
    assert_eq!(pixels[2], 0);
    assert_eq!(pixels[8 + 1], Color::WHITE.0);
    assert_eq!(pixels[3 * 8 + 4], Color::rgb(1, 2, 3).0);
    assert_eq!(pixels[3 * 8 + 6], 0);
    assert!(ImageMut::new(&mut [0u32; 10], 4, 4, 4).is_err());
    assert!(ImageMut::new(&mut [0u32; 10], 5, 2, 4).is_err());
    assert!(Image::new(&[0u32; 4], u32::MAX, 3, usize::MAX).is_err());
}

#[test]
fn blending_images_respects_alpha() {
    let source = [
        Color::rgba(0, 0, 255, 128).0,
        Color::TRANSPARENT.0,
        Color::rgb(0, 255, 0).0,
        0,
    ];
    let source = Image::new(&source, 2, 2, 2).unwrap();
    let mut pixels = vec![Color::rgb(255, 0, 0).0; 9];
    let mut target = ImageMut::new(&mut pixels, 3, 3, 3).unwrap();
    target.blend(&source, source.bounds(), 2, 2);
    target.blend(&source, source.bounds(), -1, 0);
    assert_eq!(pixels[8] & 0xff, 0x80);
    assert_eq!(pixels[0], Color::rgb(255, 0, 0).0);
    assert_eq!(pixels[3], Color::rgb(255, 0, 0).0);
    let mut copied = vec![0u32; 4];
    ImageMut::new(&mut copied, 2, 2, 2)
        .unwrap()
        .copy(&source, Rect::new(1, 0, 1, 2), 0, 0);
    assert_eq!(copied, [0, 0, 0, 0]);
}

#[test]
fn text_uses_the_console_font() {
    let font = Font(hxfont::Psf::parse(hxfont::TERMINUS[0]).unwrap());
    let mut pixels = vec![0u32; 64 * 16];
    let mut image = ImageMut::new(&mut pixels, 64, 16, 64).unwrap();
    let area = font.draw(&mut image, 0, 0, "Їж", Color::WHITE);
    assert_eq!(area, Rect::new(0, 0, 16, 16));
    assert_eq!(text_width(&font, "abc"), 24);
    assert!(pixels[..16 * 64].contains(&Color::WHITE.0));
    assert!(pixels.chunks(64).all(|row| row[16..].iter().all(|&p| p == 0)));
}

#[test]
fn clip_limits_every_operation() {
    let mut pixels = [0u32; 16];
    let mut image = ImageMut::new(&mut pixels, 4, 4, 4).unwrap();
    let previous = image.set_clip(Rect::new(1, 1, 2, 2));
    assert_eq!(previous, Rect::sized(4, 4));
    image.fill(Rect::sized(4, 4), Color::WHITE);
    image.set(0, 0, Color::WHITE);
    image.set_clip(previous);
    let lit: Vec<usize> = pixels
        .iter()
        .enumerate()
        .filter(|(_, p)| **p != 0)
        .map(|(i, _)| i)
        .collect();
    assert_eq!(lit, vec![5, 6, 9, 10]);
}

#[test]
fn gradients_run_from_first_to_last_colour() {
    let mut pixels = [0u32; 8];
    let mut image = ImageMut::new(&mut pixels, 2, 4, 2).unwrap();
    image.gradient(Rect::sized(2, 4), Color::BLACK, Color::WHITE, hxdraw::Axis::Vertical);
    assert_eq!(Color(pixels[0]), Color::BLACK);
    assert_eq!(Color(pixels[7]), Color::WHITE);
    assert!(pixels[2] & 0xff > 0x40 && pixels[2] & 0xff < 0x60);
    let mut row = [0u32; 3];
    ImageMut::new(&mut row, 3, 1, 3).unwrap().gradient(
        Rect::sized(3, 1),
        Color::BLACK,
        Color::WHITE,
        hxdraw::Axis::Horizontal,
    );
    assert_eq!(row[0] & 0xff, 0);
    assert_eq!(row[2] & 0xff, 0xff);
    assert_eq!(Color::BLACK.mix(Color::WHITE, 128).0 & 0xff, 0x80);
}

#[test]
fn shadows_fade_outwards() {
    let mut pixels = [0u32; 20 * 20];
    let mut image = ImageMut::new(&mut pixels, 20, 20, 20).unwrap();
    image.shadow(Rect::new(6, 6, 8, 8), 4, Color::rgba(0, 0, 0, 200));
    let alpha = |x: usize, y: usize| pixels[y * 20 + x] >> 24;
    assert!((198..=202).contains(&alpha(10, 10)));
    assert!(alpha(5, 10) > alpha(4, 10));
    assert!(alpha(4, 10) > alpha(3, 10));
    assert_eq!(alpha(1, 10), 0);
    assert_eq!(alpha(0, 0), 0);
}

#[test]
fn paths_rasterize_with_antialiased_edges() {
    let mut square = hxdraw::Path::default();
    square.rect(2.5, 2.0, 4.0, 4.0);
    let mask = square.rasterize().unwrap();
    let at = |x: i32, y: i32| mask.alpha[((y - mask.y) * mask.width as i32 + (x - mask.x)) as usize];
    assert_eq!(at(4, 3), 255);
    assert!((120..=135).contains(&at(2, 3)));
    assert!((120..=135).contains(&at(6, 3)));
    assert_eq!(at(4, 6), 0);
    let mut ring = hxdraw::Path::default();
    ring.circle(10.0, 10.0, 8.0);
    let stroked = ring.stroke(2.0).rasterize().unwrap();
    let centre = ((10 - stroked.y) * stroked.width as i32 + (10 - stroked.x)) as usize;
    assert_eq!(stroked.alpha[centre], 0);
    let on_ring = ((10 - stroked.y) * stroked.width as i32 + (18 - stroked.x)) as usize;
    assert!(stroked.alpha[on_ring] > 200);
    let mut pixels = [0u32; 64];
    let mut image = ImageMut::new(&mut pixels, 8, 8, 8).unwrap();
    image.fill_path(&square, Color::WHITE).unwrap();
    assert_eq!(Color(pixels[3 * 8 + 4]), Color::WHITE);
}

#[test]
fn trigonometry_is_close() {
    for i in -50..50 {
        let x = i as f32 * 0.29;
        assert!((hxdraw::math::sin(x) - x.sin()).abs() < 0.002);
        assert!((hxdraw::math::cos(x) - x.cos()).abs() < 0.002);
        assert_eq!(hxdraw::math::floor(x), x.floor());
        assert_eq!(hxdraw::math::ceil(x), x.ceil());
    }
}

#[test]
fn rounded_shapes_cover_corners_partially() {
    use hxdraw::{Radii, Shape};
    let mut pixels = vec![0u32; 40 * 40];
    let mut image = ImageMut::new(&mut pixels, 40, 40, 40).unwrap();
    let shape = Shape::new(Rect::new(0, 0, 40, 40), Radii::all(10));
    let white = Color::rgb(255, 255, 255);
    image.fill_shape(shape, None, |_, _| white);
    let at = |x: usize, y: usize| Color(pixels[y * 40 + x]).alpha();
    assert_eq!(at(0, 0), 0);
    assert_eq!(at(39, 39), 0);
    assert_eq!(at(20, 20), 255);
    assert_eq!(at(20, 0), 255);
    let edge = at(2, 3);
    assert!(edge > 0 && edge < 255, "corner edge alpha {edge}");
    assert_eq!(Shape::new(Rect::new(0, 0, 8, 30), Radii::all(50)).radii, Radii::all(4));
}

#[test]
fn rounded_rings_leave_the_hole_untouched() {
    use hxdraw::{Radii, Shape};
    let mut pixels = vec![0u32; 30 * 30];
    let mut image = ImageMut::new(&mut pixels, 30, 30, 30).unwrap();
    let outer = Shape::new(Rect::new(0, 0, 30, 30), Radii::all(8));
    let inner = Shape::new(Rect::new(2, 2, 26, 26), Radii::all(6));
    image.fill_shape(outer, Some(inner), |_, _| Color::rgb(0, 0, 0));
    assert_eq!(Color(pixels[15 * 30 + 15]).alpha(), 0);
    assert_eq!(Color(pixels[15 * 30]).alpha(), 255);
    assert_eq!(Color(pixels[0]).alpha(), 0);
}

#[test]
fn soft_shadows_fade_smoothly_and_leave_the_hole_alone() {
    const SIZE: usize = 80;
    let mut pixels = vec![0xffff_ffffu32; SIZE * SIZE];
    let mut image = ImageMut::new(&mut pixels, SIZE as u32, SIZE as u32, SIZE).unwrap();
    let frame = Shape::new(Rect::new(20, 20, 40, 40), Radii::all(6));
    image.soft_shadow(frame, 12, Color::rgba(0, 0, 0, 255), frame);
    let grey = |x: usize, y: usize| pixels[y * SIZE + x] & 0xff;
    assert_eq!(grey(40, 40), 0xff);
    assert_eq!(grey(40, 6), 0xff);
    let column: Vec<u32> = (8..20).map(|y| grey(40, y)).collect();
    assert!(
        column.windows(2).all(|w| w[0] >= w[1] && w[0] - w[1] < 32),
        "{column:?}"
    );
    assert!((0x70..0xa0).contains(&grey(40, 19)), "{:#x}", grey(40, 19));
    assert!((0..SIZE).all(|y| (0..SIZE).all(|x| grey(x, y) == grey(SIZE - 1 - x, y) && grey(x, y) == grey(y, x))));
}

#[test]
fn drawing_beside_the_clip_changes_nothing() {
    use hxdraw::Path;
    let mut pixels = vec![0u32; 64 * 64];
    let mut image = ImageMut::new(&mut pixels, 64, 64, 64).unwrap();
    image.set_clip(Rect::new(40, 0, 10, 64));
    let mut dot = Path::default();
    dot.circle(6.0, 20.0, 6.0);
    image.fill_path(&dot, Color::rgb(255, 0, 0));
    image.map(Rect::new(0, 0, 20, 64), |_| Color::rgb(255, 0, 0));
    assert!(pixels.iter().all(|&p| p == 0));
    assert!(Rect::new(0, 0, 5, 5).intersect(&Rect::new(9, 0, 5, 5)) == Rect::new(9, 0, 0, 0));
}

#[test]
fn a_path_wider_than_the_largest_mask_fills_the_part_in_view() {
    let mut band = hxdraw::Path::default();
    band.rect(-20000.0, 2.0, 40000.0, 4.0);
    assert!(band.rasterize().is_none());
    let mut pixels = [0u32; 64];
    let mut image = ImageMut::new(&mut pixels, 8, 8, 8).unwrap();
    image.fill_path(&band, Color::WHITE).unwrap();
    assert_eq!(Color(pixels[3 * 8]), Color::WHITE);
    assert_eq!(Color(pixels[3 * 8 + 7]), Color::WHITE);
    assert_eq!(pixels[7 * 8], 0);
}

#[test]
fn whole_rows_blend_exactly_as_single_pixels_do() {
    use hxdraw::row;
    let pixel = |i: u32| Color::rgba((i * 7) as u8, (i * 13) as u8, (i * 29) as u8, i as u8);
    let source: Vec<u32> = (0..259).map(|i| pixel(i % 256).0).collect();
    let below: Vec<u32> = (0..259).map(|i| pixel(255 - (i * 3) % 256).0).collect();
    let covers: Vec<u8> = (0..259).map(|i| (i * 11) as u8).collect();
    let drawn = |draw: &dyn Fn(&mut [u32])| {
        let mut target = below.clone();
        draw(&mut target);
        target
    };
    let expected = |source_at: &dyn Fn(usize) -> Color| -> Vec<u32> {
        let each = below.iter().enumerate();
        each.map(|(i, p)| source_at(i).over(Color(*p)).0).collect()
    };
    let cover = |i: usize| u32::from(covers[i]);
    let color = pixel(130);
    assert_eq!(drawn(&|t| row::blend(t, &source)), expected(&|i| Color(source[i])));
    assert_eq!(
        drawn(&|t| row::blend_faded(t, &source, 77)),
        expected(&|i| Color(source[i]).fade(77))
    );
    assert_eq!(
        drawn(&|t| row::blend_covered(t, &source, &covers)),
        expected(&|i| Color(source[i]).fade(cover(i)))
    );
    assert_eq!(drawn(&|t| row::tint(t, color)), expected(&|_| color));
    assert_eq!(
        drawn(&|t| row::tint_covered(t, color, &covers)),
        expected(&|i| color.fade(cover(i)))
    );
    for weight in [0, 1, 100, 255, 256] {
        let mixed = |i: usize| Color(source[i]).mix(Color(below[i]), weight).0;
        let expected: Vec<u32> = (0..259).map(mixed).collect();
        assert_eq!(drawn(&|t| row::mix(t, &source, &below, weight)), expected);
    }
}

#[test]
fn bands_cover_the_clip_and_nothing_else() {
    let mut pixels = vec![0u32; 20 * 17];
    let mut image = ImageMut::new(&mut pixels, 20, 17, 20).unwrap();
    image.set_clip(Rect::new(3, 2, 10, 13));
    for (top, mut band) in image.bands(4) {
        let height = band.bounds().height;
        band.fill(Rect::new(0, 0, 20, height), Color(0xff00_0000 | top as u32));
    }
    let is_filled = |i: usize| (3..13).contains(&(i % 20)) && (2..15).contains(&(i / 20));
    assert!((0..20 * 17).all(|i| (pixels[i] != 0) == is_filled(i)));
}

#[test]
fn strips_paint_the_same_picture() {
    let paint = |target: &mut ImageMut| {
        target.fill(Rect::new(3, 2, 30, 40), Color::rgb(10, 200, 30));
        target.outline(Rect::new(5, 4, 20, 30), 2, Color::rgb(200, 20, 30));
        target.gradient(
            Rect::new(0, 20, 40, 20),
            Color::BLACK,
            Color::rgb(250, 250, 250),
            Axis::Vertical,
        );
    };
    let clip = Rect::new(1, 3, 34, 39);
    let (mut whole, mut pieces) = (vec![0; 40 * 50], vec![0; 40 * 50]);
    let mut target = ImageMut::new(&mut whole, 40, 50, 40).unwrap();
    target.set_clip(clip);
    paint(&mut target);
    let mut target = ImageMut::new(&mut pieces, 40, 50, 40).unwrap();
    target.set_clip(clip);
    let mut strips = target.strips(7);
    assert_eq!(strips.len(), 6);
    strips.iter_mut().for_each(paint);
    assert_eq!(whole, pieces);
}

#[test]
fn a_rectangle_from_outside_is_held_within_reach() {
    let wild = Rect::new(i32::MAX, i32::MIN, u32::MAX, 5);
    assert_eq!(wild.held_within(100), Rect::new(100, -100, 100, 5));
}
