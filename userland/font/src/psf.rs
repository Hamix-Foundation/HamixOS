const MAGIC: u32 = 0x864a_b572;
const HEADER_BYTES: usize = 32;
const HAS_UNICODE_TABLE: u32 = 1;
const SEPARATOR: u8 = 0xff;
const MAX_GLYPHS: usize = 4096;
const REPLACEMENT: char = '\u{fffd}';
const QUESTION: char = '?';

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum FontError {
    Truncated,
    BadMagic,
    BadGeometry,
    NoUnicodeTable,
    BadUnicodeTable,
}

#[derive(Clone, Copy)]
pub struct Psf<'a> {
    glyphs: &'a [u8],
    table: &'a [u8],
    count: usize,
    glyph_bytes: usize,
    width: usize,
    height: usize,
}

fn word(bytes: &[u8], index: usize) -> Result<u32, FontError> {
    let at = index * 4;
    let raw = bytes.get(at..at + 4).ok_or(FontError::Truncated)?;
    Ok(u32::from_le_bytes([raw[0], raw[1], raw[2], raw[3]]))
}

fn size(value: u32) -> Result<usize, FontError> {
    usize::try_from(value).map_err(|_| FontError::BadGeometry)
}

impl<'a> Psf<'a> {
    pub fn parse(bytes: &'a [u8]) -> Result<Self, FontError> {
        if word(bytes, 0)? != MAGIC {
            return Err(FontError::BadMagic);
        }
        let header = size(word(bytes, 2)?)?;
        let flags = word(bytes, 3)?;
        let count = size(word(bytes, 4)?)?;
        let glyph_bytes = size(word(bytes, 5)?)?;
        let height = size(word(bytes, 6)?)?;
        let width = size(word(bytes, 7)?)?;
        let row_bytes = width.div_ceil(8);
        let geometry_ok = header >= HEADER_BYTES
            && (1..=MAX_GLYPHS).contains(&count)
            && width > 0
            && height > 0
            && row_bytes.checked_mul(height) == Some(glyph_bytes);
        if !geometry_ok {
            return Err(FontError::BadGeometry);
        }
        if flags & HAS_UNICODE_TABLE == 0 {
            return Err(FontError::NoUnicodeTable);
        }
        let end = count
            .checked_mul(glyph_bytes)
            .and_then(|n| n.checked_add(header))
            .ok_or(FontError::BadGeometry)?;
        let glyphs = bytes.get(header..end).ok_or(FontError::Truncated)?;
        let table = bytes.get(end..).ok_or(FontError::Truncated)?;
        let font = Self {
            glyphs,
            table,
            count,
            glyph_bytes,
            width,
            height,
        };
        let entries = font.entries().count();
        let valid = font.entries().all(|e| core::str::from_utf8(e).is_ok());
        if entries < count || !valid {
            return Err(FontError::BadUnicodeTable);
        }
        Ok(font)
    }

    fn entries(&self) -> impl Iterator<Item = &'a [u8]> + use<'a> {
        let (table, count) = (self.table, self.count);
        table.split(|&b| b == SEPARATOR).take(count)
    }

    pub const fn width(&self) -> usize {
        self.width
    }

    pub const fn height(&self) -> usize {
        self.height
    }

    pub fn index_of(&self, c: char) -> Option<usize> {
        self.chars().find_map(|(i, ch)| (ch == c).then_some(i))
    }

    pub fn glyph_at(&self, index: usize) -> &'a [u8] {
        let start = index.min(self.count - 1) * self.glyph_bytes;
        &self.glyphs[start..start + self.glyph_bytes]
    }

    pub fn fallback(&self) -> usize {
        self.index_of(REPLACEMENT)
            .or_else(|| self.index_of(QUESTION))
            .unwrap_or(0)
    }

    pub fn chars(&self) -> impl Iterator<Item = (usize, char)> + use<'a> {
        self.entries()
            .enumerate()
            .flat_map(|(i, entry)| core::str::from_utf8(entry).unwrap_or("").chars().map(move |c| (i, c)))
    }

    pub fn lit(&self, glyph: &[u8], x: usize, y: usize) -> bool {
        let row_bytes = self.width.div_ceil(8);
        x < self.width
            && glyph
                .get(y * row_bytes + x / 8)
                .is_some_and(|b| b & (0x80 >> (x % 8)) != 0)
    }
}
