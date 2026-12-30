use hxdraw::{Image, ImageMut, Rect, shrink};

#[test]
fn an_enlarged_picture_repeats_its_pixels() {
    let source = [0xff00_0001, 0xff00_0002, 0xff00_0003, 0xff00_0004];
    let image = Image::new(&source, 2, 2, 2).unwrap();
    let mut pixels = vec![0u32; 36];
    let mut target = ImageMut::new(&mut pixels, 6, 6, 6).unwrap();
    target.stretch(&image, Rect::new(1, 1, 4, 4), 255);
    assert_eq!(pixels[7..11], [source[0], source[0], source[1], source[1]]);
    assert_eq!(pixels[25..29], [source[2], source[2], source[3], source[3]]);
    assert_eq!((pixels[0], pixels[35]), (0, 0));
}

#[test]
fn a_stretched_picture_may_leave_the_target() {
    let source = vec![0xffff_ffff; 64];
    let image = Image::new(&source, 8, 8, 8).unwrap();
    for place in [
        Rect::new(-5, -5, 7, 7),
        Rect::new(3, 3, 100, 100),
        Rect::new(50, 0, 8, 8),
        Rect::new(-2, -2, 8, 8),
        Rect::new(0, 0, 1, 1),
    ] {
        let mut pixels = vec![0u32; 16];
        ImageMut::new(&mut pixels, 4, 4, 4).unwrap().stretch(&image, place, 255);
        let covered = place.intersect(&Rect::sized(4, 4)).area();
        assert_eq!(pixels.iter().filter(|&&p| p != 0).count() as u64, covered);
    }
}

#[test]
fn a_shrunk_picture_averages_its_pixels() {
    let source = [0xff00_0000, 0xffff_ffff, 0xffff_ffff, 0xff00_0000];
    let image = Image::new(&source, 2, 2, 2).unwrap();
    let mut out = Vec::new();
    shrink(&image, 1, 1, &mut out);
    assert_eq!(out, [0xff7f_7f7f]);
    let plain = vec![0xff12_3456; 100 * 70];
    let image = Image::new(&plain, 100, 70, 100).unwrap();
    out.clear();
    shrink(&image, 37, 26, &mut out);
    assert_eq!(out, vec![0xff12_3456; 37 * 26]);
}

#[test]
fn a_whole_screen_shrinks_to_one_pixel_of_its_colour() {
    let pixels = vec![0xffff_ffffu32; 1280 * 800];
    let image = hxdraw::Image::new(&pixels, 1280, 800, 1280).unwrap();
    for (width, height) in [(1, 1), (3, 700), (1200, 2), (79, 49)] {
        let mut small = Vec::new();
        hxdraw::shrink(&image, width, height, &mut small);
        assert_eq!(small.len(), (width * height) as usize);
        assert!(small.iter().all(|&pixel| pixel == 0xffff_ffff), "{width}x{height}");
    }
}
