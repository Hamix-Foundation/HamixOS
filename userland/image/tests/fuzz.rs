const PNG_RGBA: &[u8] = include_bytes!("../samples/small-rgba.png");
const PNG_PALETTE: &[u8] = include_bytes!("../samples/small-palette.png");
const PNG_GRAY: &[u8] = include_bytes!("../samples/small-gray.png");
const JPEG: &[u8] = include_bytes!("../samples/small.jpg");
const JPEG_PROGRESSIVE: &[u8] = include_bytes!("../samples/small-progressive.jpg");
const GIF: &[u8] = include_bytes!("../samples/small.gif");
const ICON: &[u8] = include_bytes!("../samples/small.ico");
const WEBP_LOSSY: &[u8] = include_bytes!("../samples/lossy.webp");
const WEBP_LOSSLESS: &[u8] = include_bytes!("../samples/lossless.webp");

const MOST_PIXELS: u64 = 1 << 20;

fn decode(data: &[u8]) {
    let small = hximage::size(data).is_ok_and(|(width, height)| u64::from(width) * u64::from(height) <= MOST_PIXELS);
    if small {
        let _ = hximage::decode(data);
    }
}

#[test]
fn damaged_png_is_refused_without_panic() {
    hxfuzz::run("png", &[PNG_RGBA, PNG_PALETTE, PNG_GRAY], decode);
}

#[test]
fn damaged_jpeg_is_refused_without_panic() {
    hxfuzz::run("jpeg", &[JPEG, JPEG_PROGRESSIVE], decode);
}

#[test]
fn damaged_gif_and_icon_are_refused_without_panic() {
    hxfuzz::run("gif", &[GIF], decode);
    hxfuzz::run("icon", &[ICON], decode);
}

#[test]
fn damaged_webp_is_refused_without_panic() {
    hxfuzz::run("webp", &[WEBP_LOSSY, WEBP_LOSSLESS], decode);
}
