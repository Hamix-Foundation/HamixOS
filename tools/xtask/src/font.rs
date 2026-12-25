use std::collections::BTreeMap;
use std::fs;
use std::path::Path;

const SOURCES: [&str; 5] = ["ter-u16n", "ter-u20n", "ter-u24b", "ter-u28n", "ter-u32n"];
const RANGES: [(u32, u32); 12] = [
    (0x20, 0x7e),
    (0xa0, 0xff),
    (0x400, 0x45f),
    (0x490, 0x491),
    (0x2010, 0x2027),
    (0x2030, 0x203a),
    (0x20ac, 0x20ac),
    (0x2116, 0x2116),
    (0x2190, 0x2195),
    (0x2500, 0x259f),
    (0x25a0, 0x25cf),
    (0xfffd, 0xfffd),
];
const PSF2_MAGIC: u32 = 0x864a_b572;
const PSF2_HEADER_BYTES: u32 = 32;
const PSF2_HAS_UNICODE_TABLE: u32 = 1;
const UNICODE_SEPARATOR: u8 = 0xff;
pub const OUTPUT: &str = "userland/font/fonts";

struct Font {
    width: usize,
    height: usize,
    glyphs: BTreeMap<u32, Vec<u8>>,
}

fn wanted(code: u32) -> bool {
    RANGES.iter().any(|&(first, last)| (first..=last).contains(&code))
}

fn numbers(line: &str) -> Result<Vec<i64>, String> {
    line.split_whitespace()
        .skip(1)
        .map(|n| n.parse().map_err(|_| format!("bad number in {line:?}")))
        .collect()
}

fn parse(text: &str) -> Result<Font, String> {
    let mut width = 0usize;
    let mut ascent = 0i64;
    let mut descent = 0i64;
    let mut glyphs = BTreeMap::new();
    let mut lines = text.lines();
    while let Some(line) = lines.next() {
        let key = line.split_whitespace().next().unwrap_or("");
        match key {
            "FONTBOUNDINGBOX" => width = *numbers(line)?.first().ok_or("short FONTBOUNDINGBOX")? as usize,
            "FONT_ASCENT" => ascent = *numbers(line)?.first().ok_or("short FONT_ASCENT")?,
            "FONT_DESCENT" => descent = *numbers(line)?.first().ok_or("short FONT_DESCENT")?,
            "STARTCHAR" => {
                let height = usize::try_from(ascent + descent).map_err(|_| "negative font height")?;
                let (code, bitmap) = glyph(&mut lines, width, height, ascent)?;
                if let Some(code) = code.filter(|&c| wanted(c)) {
                    glyphs.insert(code, bitmap);
                }
            }
            _ => {}
        }
    }
    let height = usize::try_from(ascent + descent).map_err(|_| "negative font height")?;
    if width == 0 || height == 0 || glyphs.is_empty() {
        return Err("the BDF file has no usable glyphs".into());
    }
    Ok(Font { width, height, glyphs })
}

fn glyph<'a>(
    lines: &mut impl Iterator<Item = &'a str>,
    width: usize,
    height: usize,
    ascent: i64,
) -> Result<(Option<u32>, Vec<u8>), String> {
    let row_bytes = width.div_ceil(8);
    let mut bitmap = vec![0u8; row_bytes * height];
    let mut code = None;
    let mut bbx = [0i64; 4];
    while let Some(line) = lines.next() {
        let key = line.split_whitespace().next().unwrap_or("");
        match key {
            "ENCODING" => code = numbers(line)?.first().and_then(|&c| u32::try_from(c).ok()),
            "BBX" => {
                let n = numbers(line)?;
                bbx.copy_from_slice(n.get(..4).ok_or("short BBX")?);
            }
            "BITMAP" => {
                let [w, h, x, y] = bbx;
                let top = ascent - (h + y);
                for r in 0..h {
                    let row = lines.next().ok_or("bitmap ended early")?;
                    let bits = u128::from_str_radix(row.trim(), 16).map_err(|_| format!("bad bitmap row {row:?}"))?;
                    let digits = row.trim().len() as i64 * 4;
                    for c in 0..w {
                        let (px, py) = (x + c, top + r);
                        let inside = (0..width as i64).contains(&px) && (0..height as i64).contains(&py);
                        if inside && bits >> (digits - 1 - c) & 1 == 1 {
                            let (px, py) = (px as usize, py as usize);
                            bitmap[py * row_bytes + px / 8] |= 0x80 >> (px % 8);
                        }
                    }
                }
            }
            "ENDCHAR" => return Ok((code, bitmap)),
            _ => {}
        }
    }
    Err("a glyph has no ENDCHAR".into())
}

fn psf2(font: &Font) -> Vec<u8> {
    let char_bytes = font.width.div_ceil(8) * font.height;
    let header = [
        PSF2_MAGIC,
        0,
        PSF2_HEADER_BYTES,
        PSF2_HAS_UNICODE_TABLE,
        font.glyphs.len() as u32,
        char_bytes as u32,
        font.height as u32,
        font.width as u32,
    ];
    let mut out: Vec<u8> = header.iter().flat_map(|v| v.to_le_bytes()).collect();
    font.glyphs.values().for_each(|g| out.extend_from_slice(g));
    for &code in font.glyphs.keys() {
        let mut utf8 = [0u8; 4];
        if let Some(c) = char::from_u32(code) {
            out.extend_from_slice(c.encode_utf8(&mut utf8).as_bytes());
        }
        out.push(UNICODE_SEPARATOR);
    }
    out
}

pub fn convert(root: &Path, source: &Path) -> Result<(), String> {
    let output = root.join(OUTPUT);
    fs::create_dir_all(&output).map_err(|e| format!("{}: {e}", output.display()))?;
    for name in SOURCES {
        let path = source.join(format!("{name}.bdf"));
        let text = fs::read_to_string(&path).map_err(|e| format!("{}: {e}", path.display()))?;
        let font = parse(&text).map_err(|e| format!("{}: {e}", path.display()))?;
        let name = output.join(format!("terminus-{}x{}.psf", font.width, font.height));
        fs::write(&name, psf2(&font)).map_err(|e| format!("{}: {e}", name.display()))?;
        println!("{}: {} glyphs", name.display(), font.glyphs.len());
    }
    let license = source.join("OFL.TXT");
    fs::copy(&license, output.join("OFL.TXT")).map_err(|e| format!("{}: {e}", license.display()))?;
    Ok(())
}
