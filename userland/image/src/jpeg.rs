use alloc::vec;
use alloc::vec::Vec;

use crate::reader::Reader;
use crate::{Bitmap, ImageError, area, opaque};

const BLOCK: usize = 64;
const FAST_BITS: usize = 9;
const ZIGZAG: [usize; BLOCK] = [
    0, 1, 8, 16, 9, 2, 3, 10, 17, 24, 32, 25, 18, 11, 4, 5, 12, 19, 26, 33, 40, 48, 41, 34, 27, 20, 13, 6, 7, 14, 21,
    28, 35, 42, 49, 56, 57, 50, 43, 36, 29, 22, 15, 23, 30, 37, 44, 51, 58, 59, 52, 45, 38, 31, 39, 46, 53, 60, 61, 54,
    47, 55, 62, 63,
];

#[derive(Clone)]
struct Table {
    fast: Vec<u16>,
    limits: [i32; 18],
    offsets: [i32; 17],
    symbols: Vec<u8>,
}

impl Table {
    fn new(counts: &[u8], symbols: &[u8]) -> Result<Self, ImageError> {
        let mut fast = vec![0u16; 1 << FAST_BITS];
        let mut limits = [-1i32; 18];
        let mut offsets = [0i32; 17];
        let (mut code, mut index) = (0i32, 0i32);
        for length in 1..=16usize {
            let count = i32::from(counts[length - 1]);
            offsets[length] = index - code;
            for _ in 0..count {
                if code >= 1 << length {
                    return Err(ImageError::Malformed);
                }
                if length <= FAST_BITS {
                    let start = (code as usize) << (FAST_BITS - length);
                    let entry = (length as u16) << 8 | u16::from(symbols[index as usize]);
                    fast[start..start + (1 << (FAST_BITS - length))].fill(entry);
                }
                code += 1;
                index += 1;
            }
            limits[length] = if count > 0 { code - 1 } else { -1 };
            code <<= 1;
        }
        Ok(Self {
            fast,
            limits,
            offsets,
            symbols: symbols.to_vec(),
        })
    }
}

struct Component {
    id: u8,
    across: usize,
    down: usize,
    quantizer: usize,
    dc: usize,
    ac: usize,
    predictor: i32,
    blocks_wide: usize,
    columns: usize,
    rows: usize,
    coefficients: Vec<i16>,
}

struct Frame {
    width: usize,
    height: usize,
    progressive: bool,
    max_across: usize,
    max_down: usize,
    components: Vec<Component>,
}

struct Bits<'a> {
    data: &'a [u8],
    at: usize,
    hold: u32,
    count: u32,
}

impl Bits<'_> {
    fn fill(&mut self) {
        while self.count <= 24 {
            let byte = match (self.data.get(self.at), self.data.get(self.at + 1)) {
                (Some(0xff), Some(0)) => {
                    self.at += 2;
                    0xff
                }
                (Some(0xff), _) | (None, _) => 0,
                (Some(byte), _) => {
                    self.at += 1;
                    *byte
                }
            };
            self.hold |= u32::from(byte) << (24 - self.count);
            self.count += 8;
        }
    }

    fn take(&mut self, bits: u32) -> i32 {
        if bits == 0 {
            return 0;
        }
        if self.count < bits {
            self.fill();
        }
        let value = self.hold >> (32 - bits);
        self.hold <<= bits;
        self.count -= bits;
        value as i32
    }

    fn receive(&mut self, bits: u32) -> i32 {
        let value = self.take(bits);
        match bits > 0 && value < 1 << (bits - 1) {
            true => value - (1 << bits) + 1,
            false => value,
        }
    }

    fn symbol(&mut self, table: &Table) -> Result<u8, ImageError> {
        if self.count < 16 {
            self.fill();
        }
        let entry = table.fast[(self.hold >> (32 - FAST_BITS)) as usize];
        if entry != 0 {
            let length = u32::from(entry >> 8);
            self.hold <<= length;
            self.count -= length;
            return Ok(entry as u8);
        }
        for length in 1..=16usize {
            let code = (self.hold >> (32 - length)) as i32;
            if code <= table.limits[length] {
                self.hold <<= length;
                self.count -= length as u32;
                let index = (code + table.offsets[length]) as usize;
                return table.symbols.get(index).copied().ok_or(ImageError::Malformed);
            }
        }
        Err(ImageError::Malformed)
    }

    fn restart(&mut self) {
        self.hold = 0;
        self.count = 0;
        while let Some(rest) = self.data.get(self.at..self.at + 2) {
            match rest {
                [0xff, 0xd0..=0xd7] => {
                    self.at += 2;
                    return;
                }
                [0xff, marker] if *marker != 0 && *marker != 0xff => return,
                _ => self.at += 1,
            }
        }
    }
}

struct Scan {
    first: usize,
    last: usize,
    high: u32,
    low: u32,
}

fn baseline(bits: &mut Bits, block: &mut [i16], dc: &Table, ac: &Table, predictor: &mut i32) -> Result<(), ImageError> {
    let size = u32::from(bits.symbol(dc)? & 15);
    *predictor = predictor.wrapping_add(bits.receive(size));
    block[0] = *predictor as i16;
    let mut k = 1;
    while k < BLOCK {
        let symbol = bits.symbol(ac)?;
        let (run, size) = (usize::from(symbol >> 4), u32::from(symbol & 15));
        if size == 0 {
            if run != 15 {
                break;
            }
            k += 16;
            continue;
        }
        k += run;
        if k >= BLOCK {
            return Err(ImageError::Malformed);
        }
        block[ZIGZAG[k]] = bits.receive(size) as i16;
        k += 1;
    }
    Ok(())
}

fn progressive_first(
    bits: &mut Bits,
    block: &mut [i16],
    ac: &Table,
    scan: &Scan,
    skip: &mut u32,
) -> Result<(), ImageError> {
    if *skip > 0 {
        *skip -= 1;
        return Ok(());
    }
    let mut k = scan.first;
    while k <= scan.last {
        let symbol = bits.symbol(ac)?;
        let (run, size) = (usize::from(symbol >> 4), u32::from(symbol & 15));
        if size == 0 {
            if run < 15 {
                *skip = (1 << run) - 1 + bits.take(run as u32) as u32;
                break;
            }
            k += 16;
            continue;
        }
        k += run;
        if k > scan.last {
            return Err(ImageError::Malformed);
        }
        block[ZIGZAG[k]] = (bits.receive(size) << scan.low) as i16;
        k += 1;
    }
    Ok(())
}

fn refine_value(bits: &mut Bits, value: &mut i16, bit: i16) {
    if bits.take(1) == 1 && *value & bit == 0 {
        *value = value.saturating_add(if *value >= 0 { bit } else { -bit });
    }
}

fn progressive_refine(
    bits: &mut Bits,
    block: &mut [i16],
    ac: &Table,
    scan: &Scan,
    skip: &mut u32,
) -> Result<(), ImageError> {
    let bit = 1i16 << scan.low;
    let mut k = scan.first;
    if *skip == 0 {
        while k <= scan.last {
            let symbol = bits.symbol(ac)?;
            let (mut run, size) = (i32::from(symbol >> 4), symbol & 15);
            let mut value = 0;
            if size == 0 {
                if run < 15 {
                    *skip = (1 << run) + bits.take(run as u32) as u32;
                    break;
                }
            } else {
                value = if bits.take(1) == 1 { bit } else { -bit };
            }
            while k <= scan.last {
                let slot = &mut block[ZIGZAG[k]];
                k += 1;
                if *slot != 0 {
                    refine_value(bits, slot, bit);
                    continue;
                }
                if run == 0 {
                    if value != 0 {
                        *slot = value;
                    }
                    break;
                }
                run -= 1;
            }
        }
    }
    if *skip > 0 {
        for &slot in &ZIGZAG[k.min(scan.last + 1)..=scan.last] {
            if block[slot] != 0 {
                refine_value(bits, &mut block[slot], bit);
            }
        }
        *skip -= 1;
    }
    Ok(())
}

#[derive(Default)]
struct Decoder {
    quantizers: [Option<[u16; BLOCK]>; 4],
    dc: [Option<Table>; 4],
    ac: [Option<Table>; 4],
    restart_every: usize,
    frame: Option<Frame>,
    adobe: Option<u8>,
}

impl Decoder {
    fn quantizer(&mut self, body: &[u8]) -> Result<(), ImageError> {
        let mut reader = Reader::new(body);
        while !reader.rest().is_empty() {
            let kind = reader.byte()?;
            let slot = self
                .quantizers
                .get_mut(usize::from(kind & 15))
                .ok_or(ImageError::Malformed)?;
            let mut table = [0u16; BLOCK];
            for &at in &ZIGZAG {
                table[at] = match kind >> 4 {
                    0 => u16::from(reader.byte()?),
                    _ => reader.big16()?,
                };
            }
            *slot = Some(table);
        }
        Ok(())
    }

    fn huffman(&mut self, body: &[u8]) -> Result<(), ImageError> {
        let mut reader = Reader::new(body);
        while !reader.rest().is_empty() {
            let kind = reader.byte()?;
            let counts = reader.take(16)?;
            let total = counts.iter().map(|c| usize::from(*c)).sum();
            let table = Table::new(counts, reader.take(total)?)?;
            let tables = if kind >> 4 == 0 { &mut self.dc } else { &mut self.ac };
            *tables.get_mut(usize::from(kind & 15)).ok_or(ImageError::Malformed)? = Some(table);
        }
        Ok(())
    }

    fn start_frame(&mut self, body: &[u8], progressive: bool) -> Result<(), ImageError> {
        if self.frame.is_some() {
            return Err(ImageError::Malformed);
        }
        let mut frame = parse_frame(body, progressive)?;
        let mcu_wide = frame.width.div_ceil(8 * frame.max_across);
        let mcu_high = frame.height.div_ceil(8 * frame.max_down);
        for c in &mut frame.components {
            c.columns = (frame.width * c.across).div_ceil(8 * frame.max_across);
            c.rows = (frame.height * c.down).div_ceil(8 * frame.max_down);
            c.blocks_wide = mcu_wide * c.across;
            c.coefficients = vec![0; c.blocks_wide * mcu_high * c.down * BLOCK];
        }
        self.frame = Some(frame);
        Ok(())
    }

    fn scan(&mut self, header: &[u8], data: &[u8]) -> Result<usize, ImageError> {
        let frame = self.frame.as_mut().ok_or(ImageError::Malformed)?;
        let mut reader = Reader::new(header);
        let count = usize::from(reader.byte()?);
        let mut chosen = Vec::with_capacity(count);
        for _ in 0..count {
            let (id, tables) = (reader.byte()?, reader.byte()?);
            let index = frame
                .components
                .iter()
                .position(|c| c.id == id)
                .ok_or(ImageError::Malformed)?;
            let component = &mut frame.components[index];
            component.dc = usize::from(tables >> 4) & 3;
            component.ac = usize::from(tables & 15) & 3;
            component.predictor = 0;
            chosen.push(index);
        }
        let (first, last, shifts) = (reader.byte()?, reader.byte()?, reader.byte()?);
        let scan = Scan {
            first: usize::from(first),
            last: usize::from(last),
            high: u32::from(shifts >> 4),
            low: u32::from(shifts & 15),
        };
        if count == 0 || scan.last >= BLOCK || scan.first > scan.last || scan.low > 13 {
            return Err(ImageError::Malformed);
        }
        if frame.progressive && scan.first > 0 && count != 1 {
            return Err(ImageError::Malformed);
        }
        let mut bits = Bits {
            data,
            at: 0,
            hold: 0,
            count: 0,
        };
        let units = match chosen.as_slice() {
            [only] => {
                let c = &frame.components[*only];
                (c.columns, c.rows)
            }
            _ => (
                frame.width.div_ceil(8 * frame.max_across),
                frame.height.div_ceil(8 * frame.max_down),
            ),
        };
        let (dc_tables, ac_tables) = (&self.dc, &self.ac);
        let progressive = frame.progressive;
        let mut skip = 0u32;
        for unit in 0..units.0 * units.1 {
            if self.restart_every > 0 && unit > 0 && unit % self.restart_every == 0 {
                bits.restart();
                skip = 0;
                chosen.iter().for_each(|&i| frame.components[i].predictor = 0);
            }
            let (column, row) = (unit % units.0, unit / units.0);
            for &index in &chosen {
                let c = &mut frame.components[index];
                let (across, down) = if count == 1 { (1, 1) } else { (c.across, c.down) };
                for sub in 0..across * down {
                    let x = column * across + sub % across;
                    let y = row * down + sub / across;
                    let start = (y * c.blocks_wide + x) * BLOCK;
                    let block = &mut c.coefficients[start..start + BLOCK];
                    let dc = || dc_tables[c.dc].as_ref().ok_or(ImageError::Malformed);
                    let ac = || ac_tables[c.ac].as_ref().ok_or(ImageError::Malformed);
                    match (progressive, scan.first, scan.high) {
                        (false, ..) => baseline(&mut bits, block, dc()?, ac()?, &mut c.predictor)?,
                        (true, 0, 0) => {
                            let size = u32::from(bits.symbol(dc()?)? & 15);
                            c.predictor = c.predictor.wrapping_add(bits.receive(size));
                            block[0] = (c.predictor << scan.low) as i16;
                        }
                        (true, 0, _) => block[0] |= (bits.take(1) << scan.low) as i16,
                        (true, _, 0) => progressive_first(&mut bits, block, ac()?, &scan, &mut skip)?,
                        _ => progressive_refine(&mut bits, block, ac()?, &scan, &mut skip)?,
                    }
                }
            }
        }
        Ok(bits.at)
    }
}

fn parse_frame(body: &[u8], progressive: bool) -> Result<Frame, ImageError> {
    let mut reader = Reader::new(body);
    if reader.byte()? != 8 {
        return Err(ImageError::Unsupported);
    }
    let (height, width) = (reader.big16()?, reader.big16()?);
    area(u32::from(width), u32::from(height))?;
    let count = reader.byte()?;
    if !matches!(count, 1 | 3 | 4) {
        return Err(ImageError::Unsupported);
    }
    let mut components = Vec::new();
    for _ in 0..count {
        let (id, sampling, quantizer) = (reader.byte()?, reader.byte()?, reader.byte()?);
        let (across, down) = (usize::from(sampling >> 4), usize::from(sampling & 15));
        if !(1..=4).contains(&across) || !(1..=4).contains(&down) || quantizer > 3 {
            return Err(ImageError::Malformed);
        }
        components.push(Component {
            id,
            across,
            down,
            quantizer: usize::from(quantizer),
            dc: 0,
            ac: 0,
            predictor: 0,
            blocks_wide: 0,
            columns: 0,
            rows: 0,
            coefficients: Vec::new(),
        });
    }
    let max = |f: fn(&Component) -> usize| components.iter().map(f).max().unwrap_or(1);
    Ok(Frame {
        width: usize::from(width),
        height: usize::from(height),
        progressive,
        max_across: max(|c| c.across),
        max_down: max(|c| c.down),
        components,
    })
}

struct Butterfly {
    even: [i32; 4],
    odd: [i32; 4],
}

fn butterfly(s: [i32; 8]) -> Butterfly {
    const fn fixed(x: f64) -> i32 {
        (x * 4096.0 + 0.5) as i32
    }
    let p1 = (s[2] + s[6]) * fixed(0.541_196_1);
    let t2 = p1 - s[6] * fixed(1.847_759_065);
    let t3 = p1 + s[2] * fixed(0.765_366_865);
    let t0 = (s[0] + s[4]) << 12;
    let t1 = (s[0] - s[4]) << 12;
    let even = [t0 + t3, t1 + t2, t1 - t2, t0 - t3];
    let (t0, t1, t2, t3) = (s[7], s[5], s[3], s[1]);
    let (p3, p4, p1, p2) = (t0 + t2, t1 + t3, t0 + t3, t1 + t2);
    let p5 = (p3 + p4) * fixed(1.175_875_602);
    let t0 = t0 * fixed(0.298_631_336);
    let t1 = t1 * fixed(2.053_119_869);
    let t2 = t2 * fixed(3.072_711_026);
    let t3 = t3 * fixed(1.501_321_11);
    let p1 = p5 - p1 * fixed(0.899_976_223);
    let p2 = p5 - p2 * fixed(2.562_915_447);
    let p3 = -p3 * fixed(1.961_570_56);
    let p4 = -p4 * fixed(0.390_180_644);
    Butterfly {
        even,
        odd: [t3 + p1 + p4, t2 + p2 + p3, t1 + p2 + p4, t0 + p1 + p3],
    }
}

fn inverse_transform(coefficients: &[i16], quantizer: &[u16; BLOCK], out: &mut [u8], stride: usize) {
    let mut work = [0i32; BLOCK];
    let value = |i: usize| {
        i32::from(coefficients[i])
            .wrapping_mul(i32::from(quantizer[i]))
            .clamp(-32768, 32767)
    };
    if coefficients[1..].iter().all(|c| *c == 0) {
        let flat = (((value(0) + 4) >> 3) + 128).clamp(0, 255) as u8;
        out.chunks_mut(stride).take(8).for_each(|row| row[..8].fill(flat));
        return;
    }
    for i in 0..8 {
        let b = butterfly(core::array::from_fn(|k| value(i + 8 * k)));
        for k in 0..4 {
            work[i + 8 * k] = ((b.even[k] + 512 + b.odd[k]) >> 10).clamp(-32768, 32767);
            work[i + 8 * (7 - k)] = ((b.even[k] + 512 - b.odd[k]) >> 10).clamp(-32768, 32767);
        }
    }
    const ROUND: i32 = 65_536 + (128 << 17);
    for (line, row) in work.as_chunks::<8>().0.iter().zip(out.chunks_mut(stride)) {
        let b = butterfly(core::array::from_fn(|k| line[k]));
        for k in 0..4 {
            row[k] = ((b.even[k] + ROUND + b.odd[k]) >> 17).clamp(0, 255) as u8;
            row[7 - k] = ((b.even[k] + ROUND - b.odd[k]) >> 17).clamp(0, 255) as u8;
        }
    }
}

fn plane(c: &Component, quantizer: &[u16; BLOCK]) -> Vec<u8> {
    let stride = c.blocks_wide * 8;
    let mut out = vec![0u8; c.coefficients.len()];
    for (i, block) in c.coefficients.as_chunks::<BLOCK>().0.iter().enumerate() {
        let start = i / c.blocks_wide * 8 * stride + i % c.blocks_wide * 8;
        inverse_transform(block, quantizer, &mut out[start..], stride);
    }
    out
}

fn from_ycc(y: u8, cb: u8, cr: u8) -> [u8; 3] {
    let y = i32::from(y) << 16 | 0x8000;
    let (cb, cr) = (i32::from(cb) - 128, i32::from(cr) - 128);
    let byte = |v: i32| (v >> 16).clamp(0, 255) as u8;
    [
        byte(y + 91_881 * cr),
        byte(y - 22_554 * cb - 46_802 * cr),
        byte(y + 116_130 * cb),
    ]
}

fn sample_row(plane: &[u8], c: &Component, frame: &Frame, y: usize, out: &mut [u8]) {
    let stride = c.blocks_wide * 8;
    let row = &plane[y * c.down / frame.max_down * stride..][..stride];
    if c.across == frame.max_across {
        out.copy_from_slice(&row[..out.len()]);
        return;
    }
    if c.across * 2 == frame.max_across {
        let last = (frame.width * c.across).div_ceil(frame.max_across) - 1;
        for (x, o) in out.iter_mut().enumerate() {
            let near = x / 2;
            let far = if x % 2 == 0 {
                near.saturating_sub(1)
            } else {
                (near + 1).min(last)
            };
            *o = ((3 * u16::from(row[near]) + u16::from(row[far]) + 2) / 4) as u8;
        }
        return;
    }
    for (x, o) in out.iter_mut().enumerate() {
        *o = row[x * c.across / frame.max_across];
    }
}

fn compose(decoder: &Decoder) -> Result<Bitmap, ImageError> {
    let frame = decoder.frame.as_ref().ok_or(ImageError::Truncated)?;
    let planes = frame.components.iter().map(|c| {
        let quantizer = decoder.quantizers[c.quantizer].as_ref().ok_or(ImageError::Malformed)?;
        Ok(plane(c, quantizer))
    });
    let planes: Vec<Vec<u8>> = planes.collect::<Result<_, ImageError>>()?;
    let mut lines = vec![vec![0u8; frame.width]; planes.len()];
    let mut pixels = Vec::with_capacity(frame.width * frame.height);
    let ids: Vec<u8> = frame.components.iter().map(|c| c.id).collect();
    let plain_rgb = decoder.adobe == Some(0) || ids == *b"RGB";
    for y in 0..frame.height {
        for ((line, plane), c) in lines.iter_mut().zip(&planes).zip(&frame.components) {
            sample_row(plane, c, frame, y, line);
        }
        match lines.as_slice() {
            [gray] => pixels.extend(gray.iter().map(|&g| opaque(g, g, g))),
            [a, b, c] => pixels.extend(a.iter().zip(b).zip(c).map(|((&a, &b), &c)| {
                let [r, g, b] = if plain_rgb { [a, b, c] } else { from_ycc(a, b, c) };
                opaque(r, g, b)
            })),
            [a, b, c, k] => pixels.extend(a.iter().zip(b).zip(c).zip(k).map(|(((&a, &b), &c), &k)| {
                let inks = match decoder.adobe {
                    Some(2) => from_ycc(a, b, c),
                    _ => [a, b, c],
                };
                let ink = |v: u8| (u16::from(v) * u16::from(k) / 255) as u8;
                opaque(ink(inks[0]), ink(inks[1]), ink(inks[2]))
            })),
            _ => return Err(ImageError::Unsupported),
        }
    }
    Ok(Bitmap {
        width: frame.width as u32,
        height: frame.height as u32,
        pixels,
    })
}

fn next_marker(reader: &mut Reader) -> Result<u8, ImageError> {
    loop {
        if reader.byte()? != 0xff {
            continue;
        }
        loop {
            match reader.byte()? {
                0xff => {}
                0 => break,
                marker => return Ok(marker),
            }
        }
    }
}

fn segment<'a>(reader: &mut Reader<'a>) -> Result<&'a [u8], ImageError> {
    let length = usize::from(reader.big16()?);
    reader.take(length.checked_sub(2).ok_or(ImageError::Malformed)?)
}

pub fn size(data: &[u8]) -> Result<(u32, u32), ImageError> {
    let mut reader = Reader::new(data);
    reader.take(2)?;
    loop {
        match next_marker(&mut reader)? {
            0xc0..=0xc2 => {
                let frame = parse_frame(segment(&mut reader)?, false)?;
                return Ok((frame.width as u32, frame.height as u32));
            }
            0x01 | 0xd0..=0xd8 => {}
            0xd9 | 0xda => return Err(ImageError::Malformed),
            _ => {
                segment(&mut reader)?;
            }
        }
    }
}

pub fn decode(data: &[u8]) -> Result<Bitmap, ImageError> {
    let mut reader = Reader::new(data);
    reader.take(2)?;
    let mut decoder = Decoder::default();
    let mut scans = 0;
    while let Ok(marker) = next_marker(&mut reader) {
        match marker {
            0xd9 => break,
            0x01 | 0xd0..=0xd8 => continue,
            _ => {}
        }
        let body = segment(&mut reader)?;
        match marker {
            0xc0..=0xc2 => decoder.start_frame(body, marker == 0xc2)?,
            0xc3 | 0xc5..=0xc7 | 0xc9..=0xcb | 0xcd..=0xcf => return Err(ImageError::Unsupported),
            0xc4 => decoder.huffman(body)?,
            0xdb => decoder.quantizer(body)?,
            0xdd => decoder.restart_every = usize::from(Reader::new(body).big16()?),
            0xee if body.starts_with(b"Adobe") => decoder.adobe = body.get(11).copied(),
            0xda => {
                match decoder.scan(body, reader.rest()) {
                    Ok(used) => {
                        reader.take(used.min(reader.rest().len()))?;
                    }
                    Err(_) if scans > 0 => break,
                    Err(e) => return Err(e),
                }
                scans += 1;
            }
            _ => {}
        }
    }
    match scans {
        0 => Err(ImageError::Truncated),
        _ => compose(&decoder),
    }
}
