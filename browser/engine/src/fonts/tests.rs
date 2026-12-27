use super::container::Tables;
use super::sfnt::Font;

const SANS: &[u8] = include_bytes!("../../../../userland/font/fonts/noto/NotoSans-Regular.ttf");
const STRIDE: usize = 1237;

fn wrapped(plain: &[u8]) -> Vec<u8> {
    let count = u16::from_be_bytes([plain[4], plain[5]]);
    let head = 44 + 20 * usize::from(count);
    let mut directory = Vec::new();
    let mut body = Vec::new();
    for entry in plain[12..12 + 16 * usize::from(count)].as_chunks::<16>().0 {
        let long = |at: usize| u32::from_be_bytes([entry[at], entry[at + 1], entry[at + 2], entry[at + 3]]) as usize;
        let (start, length) = (long(8), long(12));
        directory.extend_from_slice(&entry[..4]);
        for value in [head + body.len(), length, length, long(4)] {
            directory.extend_from_slice(&(value as u32).to_be_bytes());
        }
        body.extend_from_slice(&plain[start..start + length]);
        body.resize(body.len().next_multiple_of(4), 0);
    }
    let mut out = b"wOFF".to_vec();
    out.extend_from_slice(&plain[..4]);
    out.extend_from_slice(&((head + body.len()) as u32).to_be_bytes());
    out.extend_from_slice(&count.to_be_bytes());
    out.resize(44, 0);
    out.extend(directory);
    out.extend(body);
    out
}

#[test]
fn a_font_has_glyphs_and_widths() {
    let font = Font::parse(SANS).expect("a font");
    let (narrow, wide) = (font.index('i').expect("i"), font.index('W').expect("W"));
    assert!(font.advance(narrow, &[]) < font.advance(wide, &[]));
    assert!(!font.glyph(wide, &[]).strokes.is_empty());
    assert_eq!(font.index('\u{10ffff}'), None);
}

#[test]
fn a_web_font_file_gives_the_same_glyphs() {
    let (plain, web) = (
        Font::parse(SANS).expect("ttf"),
        Font::parse(&wrapped(SANS)).expect("woff"),
    );
    for c in "Hamix ЇҐ&".chars() {
        let (a, b) = (plain.index(c).expect("known"), web.index(c).expect("known"));
        assert_eq!(plain.glyph(a, &[]), web.glyph(b, &[]));
    }
}

#[test]
fn broken_fonts_do_not_panic() {
    for end in (0..SANS.len()).step_by(STRIDE * 40) {
        let _ = Font::parse(&SANS[..end]);
    }
    for at in (0..SANS.len()).step_by(STRIDE * 40).chain(0..300) {
        let mut bytes = SANS.to_vec();
        bytes[at] ^= 0xff;
        if let Some(font) = Font::parse(&bytes) {
            for c in "aЖ%".chars() {
                if let Some(glyph) = font.index(c) {
                    let _ = (font.advance(glyph, &[]), font.glyph(glyph, &[]));
                }
            }
        }
    }
    assert!(Tables::open(b"wOF2\0\x01\0\0\xff\xff\xff\xff\xff\xff\xff\xff").is_none());
}
