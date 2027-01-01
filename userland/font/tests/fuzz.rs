use hxfont::{Outline, Psf, TrueType};

const PSF: &[u8] = include_bytes!("../fonts/terminus-8x16.psf");
const TRUETYPE: &[u8] = include_bytes!("../fonts/noto/NotoSansMono-Regular.ttf");

struct Ignore;

impl Outline for Ignore {
    fn move_to(&mut self, _: f32, _: f32) {}
    fn line_to(&mut self, _: f32, _: f32) {}
    fn quad_to(&mut self, _: f32, _: f32, _: f32, _: f32) {}
    fn close(&mut self) {}
}

fn use_console_font(data: &[u8]) {
    let Ok(font) = Psf::parse(data) else {
        return;
    };
    for c in ['a', 'ї', '€', '\u{fffd}'] {
        let glyph = font.glyph_at(font.index_of(c).unwrap_or(font.fallback()));
        let _ = font.lit(glyph, 7, 15);
    }
    let _ = font.chars().take(4096).count();
}

fn use_outline_font(data: &[u8]) {
    let Ok(font) = TrueType::parse(data) else {
        return;
    };
    for c in ['a', 'g', 'ї', '&', '€'] {
        if let Some(glyph) = font.glyph_index(c) {
            let _ = font.advance(glyph);
            let _ = font.outline(glyph, &mut Ignore);
        }
    }
    for glyph in [0, 1, 7, 90, 400, u16::MAX] {
        let _ = font.outline(glyph, &mut Ignore);
    }
}

#[test]
fn damaged_console_fonts_are_refused_without_panic() {
    hxfuzz::run("psf", &[PSF], use_console_font);
}

#[test]
fn damaged_truetype_fonts_are_refused_without_panic() {
    hxfuzz::run("truetype", &[TRUETYPE], use_outline_font);
}
