use hxdraw::{Color, ImageMut};

#[test]
fn sine_is_accurate_enough_for_ridges() {
    for i in -40..40 {
        let x = i as f32 * 0.37;
        assert!((hxdraw::math::sin(x) - x.sin()).abs() < 0.002, "{x}");
    }
}

#[test]
fn wallpaper_is_opaque_and_darkens_towards_the_bottom() {
    let (w, h) = (160u32, 90u32);
    let mut pixels = vec![0u32; (w * h) as usize];
    nook_ui::wallpaper::paint(
        &mut ImageMut::new(&mut pixels, w, h, w as usize).unwrap(),
        nook_ui::wallpaper::Wallpaper::Hills,
    );
    assert!(pixels.iter().all(|&p| Color(p).is_opaque()));
    let luma = |p: u32| (p >> 16 & 0xff) + (p >> 8 & 0xff) + (p & 0xff);
    assert!(luma(pixels[5]) > luma(pixels[((h - 2) * w + 5) as usize]) + 300);
}

#[test]
fn every_wallpaper_is_opaque_and_facets_have_distinct_planes() {
    let (w, h) = (160u32, 90u32);
    for wallpaper in nook_ui::wallpaper::Wallpaper::ALL {
        let mut pixels = vec![0u32; (w * h) as usize];
        nook_ui::wallpaper::paint(&mut ImageMut::new(&mut pixels, w, h, w as usize).unwrap(), wallpaper);
        assert!(pixels.iter().all(|&p| Color(p).is_opaque()), "{}", wallpaper.name());
    }
    let mut pixels = vec![0u32; (w * h) as usize];
    nook_ui::wallpaper::paint(
        &mut ImageMut::new(&mut pixels, w, h, w as usize).unwrap(),
        nook_ui::wallpaper::Wallpaper::Facets,
    );
    let luma = |p: u32| (p >> 16 & 0xff) + (p >> 8 & 0xff) + (p & 0xff);
    let mut levels: Vec<u32> = pixels.iter().map(|&p| luma(p) / 24).collect();
    levels.sort_unstable();
    levels.dedup();
    assert!(levels.len() >= 4, "{levels:?}");
}
