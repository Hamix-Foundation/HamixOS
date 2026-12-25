use hxfont::{Outline, TrueType};

const NOTO: &[u8] = include_bytes!("../fonts/noto/NotoSans-Regular.ttf");

#[derive(Default)]
struct Count {
    contours: usize,
    lines: usize,
    quads: usize,
    closed: usize,
    min_y: f32,
    max_y: f32,
}

impl Outline for Count {
    fn move_to(&mut self, _: f32, y: f32) {
        self.contours += 1;
        self.max_y = self.max_y.max(y);
    }
    fn line_to(&mut self, _: f32, y: f32) {
        self.lines += 1;
        self.min_y = self.min_y.min(y);
        self.max_y = self.max_y.max(y);
    }
    fn quad_to(&mut self, _: f32, _: f32, _: f32, y: f32) {
        self.quads += 1;
        self.min_y = self.min_y.min(y);
        self.max_y = self.max_y.max(y);
    }
    fn close(&mut self) {
        self.closed += 1;
    }
}

#[test]
fn noto_sans_metrics_and_mapping() {
    let face = TrueType::parse(NOTO).unwrap();
    assert_eq!(face.units_per_em(), 1000);
    assert!(face.ascender() > 900 && face.descender() < -200);
    let a = face.glyph_index('a').unwrap();
    assert!(face.advance(a) > 400 && face.advance(a) < 700);
    assert!(face.glyph_index('ї').is_some());
    assert!(face.glyph_index('\u{10ffff}').is_none());
    let space = face.glyph_index(' ').unwrap();
    let mut empty = Count::default();
    face.outline(space, &mut empty).unwrap();
    assert_eq!(empty.contours, 0);
}

#[test]
fn outlines_are_closed_contours() {
    let face = TrueType::parse(NOTO).unwrap();
    let mut o = Count::default();
    face.outline(face.glyph_index('o').unwrap(), &mut o).unwrap();
    assert_eq!((o.contours, o.closed), (2, 2));
    assert!(o.quads >= 8);
    let mut i = Count::default();
    face.outline(face.glyph_index('ї').unwrap(), &mut i).unwrap();
    assert_eq!(i.contours, i.closed);
    assert!(i.contours >= 3);
    assert!(i.max_y > 600.0);
}

#[test]
fn damaged_fonts_are_errors() {
    assert!(TrueType::parse(&NOTO[..100]).is_err());
    let mut broken = NOTO.to_vec();
    broken[4] = 0;
    broken[5] = 0;
    assert!(TrueType::parse(&broken).is_err());
    assert!(TrueType::parse(&[]).is_err());
}
