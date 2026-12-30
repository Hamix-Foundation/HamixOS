use alloc::vec;

use crate::{Bitmap, ImageError, decode, premultiplied, size};

const RED_DOT_GIF: &[u8] = &[
    b'G', b'I', b'F', b'8', b'9', b'a', 1, 0, 1, 0, 0x80, 0, 0, 0xff, 0, 0, 0, 0, 0, 0x2c, 0, 0, 0, 0, 1, 0, 1, 0, 0,
    2, 2, 0x44, 1, 0, 0x3b,
];

#[test]
fn reads_a_one_pixel_gif() {
    let image = decode(RED_DOT_GIF).unwrap();
    assert_eq!((image.width, image.height, image.pixels), (1, 1, vec![0xffff_0000]));
}

#[test]
fn cut_images_are_errors() {
    for end in 0..RED_DOT_GIF.len() - 6 {
        assert!(decode(&RED_DOT_GIF[..end]).is_err());
    }
    assert_eq!(decode(b"text"), Err(ImageError::UnknownFormat));
    assert!(size(&[0xff, 0xd8, 0xff, 0xda]).is_err());
}

#[test]
fn shrinking_averages_pixels() {
    let image = Bitmap {
        width: 2,
        height: 2,
        pixels: vec![0xff00_0000, 0xffff_ffff, 0xffff_ffff, 0xff00_0000],
    };
    let small = image.resized(1, 1).unwrap();
    assert_eq!(small.pixels, vec![0xff80_8080]);
    assert_eq!(image.resized(4, 4).unwrap().pixels.len(), 16);
}

const LOSSY: &[u8] = include_bytes!("../samples/lossy.webp");
const LOSSLESS: &[u8] = include_bytes!("../samples/lossless.webp");
const TABLE: &[u8] = include_bytes!("../samples/table.webp");

#[test]
fn reads_lossless_webp_exactly() {
    let image = decode(LOSSLESS).unwrap();
    assert_eq!((image.width, image.height), (37, 29));
    for (at, pixel) in image.pixels.iter().enumerate() {
        let (x, y) = (at as u32 % 37, at as u32 / 37);
        let alpha = (x * 8).min(255) as u8;
        assert_eq!(
            *pixel,
            premultiplied((x * 7) as u8, (y * 9) as u8, (x * y) as u8, alpha)
        );
    }
}

#[test]
fn reads_lossy_webp_like_the_reference() {
    let image = decode(LOSSY).unwrap();
    assert_eq!(size(LOSSY), Ok((37, 29)));
    let shown = [0, 14, 28].map(|y| image.pixels[y * 37 + 36]);
    assert_eq!(shown, [0xfff2_040b, 0xffff_8da0, 0xfffe_fcdd]);
}

#[test]
fn damaged_webp_never_panics() {
    let mut state = 0x9e37_79b9u32;
    let mut random = || {
        state ^= state << 13;
        state ^= state >> 17;
        state ^= state << 5;
        state as usize
    };
    for sample in [LOSSY, LOSSLESS, TABLE] {
        for end in 0..sample.len() {
            let _ = decode(&sample[..end]);
        }
        for _ in 0..4000 {
            let mut data = sample.to_vec();
            for _ in 0..1 + random() % 4 {
                let at = 30 + random() % (data.len() - 30);
                data[at] = random() as u8;
            }
            let _ = decode(&data);
        }
    }
}

#[test]
fn shrinking_a_long_picture_keeps_it_opaque() {
    let long = Bitmap {
        width: 5000,
        height: 1,
        pixels: vec![0xffff_ffff; 5000],
    };
    for width in [1, 3, 7] {
        let small = long.resized(width, 1).unwrap();
        assert!(small.pixels.iter().all(|&p| p == 0xffff_ffff), "{width}");
    }
}
