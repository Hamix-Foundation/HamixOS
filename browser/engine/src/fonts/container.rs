use super::bytes::Bytes;
use super::shape::{Point, Shape, components};
use crate::atom::QuickMap;

const MAX_FONT: usize = 48 << 20;
const MAX_TABLES: u16 = 128;
const ANY_TAG: u8 = 63;
const PLAIN: u8 = 3;
const TAGS: [&[u8; 4]; 63] = [
    b"cmap", b"head", b"hhea", b"hmtx", b"maxp", b"name", b"OS/2", b"post", b"cvt ", b"fpgm", b"glyf", b"loca",
    b"prep", b"CFF ", b"VORG", b"EBDT", b"EBLC", b"gasp", b"hdmx", b"kern", b"LTSH", b"PCLT", b"VDMX", b"vhea",
    b"vmtx", b"BASE", b"GDEF", b"GPOS", b"GSUB", b"EBSC", b"JSTF", b"MATH", b"CBDT", b"CBLC", b"COLR", b"CPAL",
    b"SVG ", b"sbix", b"acnt", b"avar", b"bdat", b"bloc", b"bsln", b"cvar", b"fdsc", b"feat", b"fmtx", b"fvar",
    b"gvar", b"hsty", b"just", b"lcar", b"mort", b"morx", b"opbd", b"prop", b"trak", b"Zapf", b"Silf", b"Glat",
    b"Gloc", b"Feat", b"Sill",
];

#[derive(Default)]
pub struct Tables {
    pub all: QuickMap<[u8; 4], Vec<u8>>,
    pub shapes: Option<Vec<Shape>>,
    pub has_bare_metrics: bool,
}

impl Tables {
    pub fn get(&self, tag: &[u8; 4]) -> &[u8] {
        self.all.get(tag).map_or(&[], Vec::as_slice)
    }

    pub fn open(data: &[u8]) -> Option<Self> {
        match data.get(..4)? {
            b"wOF2" => second(data),
            b"wOFF" => first(data),
            [0, 1, 0, 0] | b"true" => plain(data),
            _ => None,
        }
    }
}

fn plain(data: &[u8]) -> Option<Tables> {
    let mut r = Bytes::from(data, 4);
    let count = r.word().filter(|c| *c <= MAX_TABLES)?;
    r.take(6)?;
    let mut tables = Tables::default();
    for _ in 0..count {
        let tag = r.tag()?;
        r.long()?;
        let (start, length) = (r.long()? as usize, r.long()? as usize);
        let table = data.get(start..start.checked_add(length)?)?;
        tables.all.insert(tag, table.to_vec());
    }
    Some(tables)
}

fn first(data: &[u8]) -> Option<Tables> {
    let mut r = Bytes::from(data, 12);
    let count = r.word().filter(|c| *c <= MAX_TABLES)?;
    r.take(30)?;
    let mut tables = Tables::default();
    for _ in 0..count {
        let tag = r.tag()?;
        let (start, packed, length) = (r.long()? as usize, r.long()? as usize, r.long()? as usize);
        r.long()?;
        let table = data.get(start..start.checked_add(packed)?)?;
        let table = match packed < length {
            true => hxweb_inflate::zlib(table, length.min(MAX_FONT)).ok()?,
            false => table.to_vec(),
        };
        tables.all.insert(tag, table);
    }
    Some(tables)
}

fn second(data: &[u8]) -> Option<Tables> {
    let mut r = Bytes::from(data, 12);
    let count = r.word().filter(|c| *c <= MAX_TABLES)?;
    r.take(6)?;
    let packed = r.long()? as usize;
    r.take(24)?;
    let mut list = Vec::new();
    for _ in 0..count {
        let flags = r.byte()?;
        let tag = match flags & 63 {
            ANY_TAG => r.tag()?,
            known => **TAGS.get(usize::from(known))?,
        };
        let version = flags >> 6;
        let length = r.base128()? as usize;
        let is_changed = match &tag {
            b"glyf" | b"loca" => version != PLAIN,
            _ => version != 0,
        };
        let stored = if is_changed { r.base128()? as usize } else { length };
        list.push((tag, stored, is_changed));
    }
    let whole = hxweb_brotli::decompress(r.take(packed)?, MAX_FONT).ok()?;
    let mut r = Bytes::new(&whole);
    let mut tables = Tables::default();
    for (tag, stored, is_changed) in list {
        let table = r.take(stored)?;
        match (&tag, is_changed) {
            (b"glyf", true) => tables.shapes = Some(unfolded(table)?),
            (b"loca", true) => {}
            (b"hmtx", true) => {
                tables.has_bare_metrics = true;
                tables.all.insert(tag, table.get(1..)?.to_vec());
            }
            _ => {
                tables.all.insert(tag, table.to_vec());
            }
        }
    }
    Some(tables)
}

fn step(flag: u8, coordinates: &mut Bytes) -> Option<(i32, i32)> {
    let sign = |flag: i32, value: i32| if flag & 1 != 0 { value } else { -value };
    let flag = i32::from(flag & 0x7f);
    let mut next = || coordinates.byte().map(i32::from);
    Some(match flag {
        0..10 => (0, sign(flag, ((flag & 14) << 7) + next()?)),
        10..20 => (sign(flag, (((flag - 10) & 14) << 7) + next()?), 0),
        20..84 => {
            let (high, low) = (flag - 20, next()?);
            (
                sign(flag, 1 + (high & 0x30) + (low >> 4)),
                sign(flag >> 1, 1 + ((high & 0x0c) << 2) + (low & 0x0f)),
            )
        }
        84..120 => {
            let high = flag - 84;
            (
                sign(flag, 1 + ((high / 12) << 8) + next()?),
                sign(flag >> 1, 1 + (((high % 12) >> 2) << 8) + next()?),
            )
        }
        120..124 => {
            let (a, b, c) = (next()?, next()?, next()?);
            (sign(flag, (a << 4) + (b >> 4)), sign(flag >> 1, ((b & 0x0f) << 8) + c))
        }
        _ => {
            let x = (next()? << 8) + next()?;
            (sign(flag, x), sign(flag >> 1, (next()? << 8) + next()?))
        }
    })
}

fn unfolded(table: &[u8]) -> Option<Vec<Shape>> {
    let mut r = Bytes::from(table, 4);
    let count = r.word()?;
    r.word()?;
    let sizes = (0..7).map(|_| r.long()).collect::<Option<Vec<u32>>>()?;
    let mut stream = |i: usize| r.take(sizes[i] as usize).map(Bytes::new);
    let (mut contours, mut amounts, mut flags) = (stream(0)?, stream(1)?, stream(2)?);
    let (mut coordinates, mut composites) = (stream(3)?, stream(4)?);
    let mut shapes = Vec::with_capacity(usize::from(count));
    for _ in 0..count {
        let shape = match contours.signed()? {
            0 => Shape::Empty,
            -1 => {
                let (list, has_instructions) = components(&mut composites)?;
                if has_instructions {
                    coordinates.packed()?;
                }
                Shape::Composite(list)
            }
            number => {
                let mut total = 0u16;
                let ends = (0..number).map(|_| {
                    total = total.checked_add(amounts.packed()?)?;
                    total.checked_sub(1)
                });
                let ends = ends.collect::<Option<Vec<u16>>>()?;
                let (mut x, mut y) = (0i32, 0i32);
                let points = (0..total).map(|_| {
                    let flag = flags.byte()?;
                    let (dx, dy) = step(flag, &mut coordinates)?;
                    (x, y) = (x + dx, y + dy);
                    Some(Point {
                        x: x as f32,
                        y: y as f32,
                        on: flag & 0x80 == 0,
                    })
                });
                let points = points.collect::<Option<Vec<_>>>()?;
                coordinates.packed()?;
                Shape::Simple { points, ends }.checked()?
            }
        };
        shapes.push(shape);
    }
    Some(shapes)
}
