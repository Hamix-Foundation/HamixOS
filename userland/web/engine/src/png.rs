const SIGNATURE: [u8; 8] = [0x89, b'P', b'N', b'G', b'\r', b'\n', 0x1a, b'\n'];
const ZLIB_HEADER: [u8; 2] = [0x78, 0x01];
const LARGEST_BLOCK: usize = 65_535;
const RGBA_8: [u8; 5] = [8, 6, 0, 0, 0];
const CHECKSUM: u32 = 0xedb8_8320;
const ADLER: u32 = 65_521;

const fn crc_table() -> [u32; 256] {
    let mut table = [0; 256];
    let mut index = 0;
    while index < 256 {
        let mut value = index as u32;
        let mut bit = 0;
        while bit < 8 {
            value = if value & 1 == 1 {
                CHECKSUM ^ value >> 1
            } else {
                value >> 1
            };
            bit += 1;
        }
        table[index] = value;
        index += 1;
    }
    table
}

static CRC: [u32; 256] = crc_table();

fn chunk(out: &mut Vec<u8>, kind: [u8; 4], body: &[u8]) {
    out.extend((body.len() as u32).to_be_bytes());
    let start = out.len();
    out.extend(kind);
    out.extend_from_slice(body);
    let step = |sum: u32, b: &u8| CRC[((sum ^ u32::from(*b)) & 0xff) as usize] ^ sum >> 8;
    let sum = out[start..].iter().fold(u32::MAX, step);
    out.extend((!sum).to_be_bytes());
}

fn adler(bytes: &[u8]) -> u32 {
    let step = |(a, b): (u32, u32), byte: &u8| {
        let a = (a + u32::from(*byte)) % ADLER;
        (a, (b + a) % ADLER)
    };
    let (a, b) = bytes.iter().fold((1, 0), step);
    b << 16 | a
}

pub fn encode(width: u32, height: u32, rgba: &[u8]) -> Vec<u8> {
    let stride = width as usize * 4;
    let mut rows = Vec::with_capacity(rgba.len() + height as usize);
    for row in rgba.chunks_exact(stride.max(1)) {
        rows.push(0);
        rows.extend_from_slice(row);
    }
    let mut packed = ZLIB_HEADER.to_vec();
    let mut blocks = rows.chunks(LARGEST_BLOCK).peekable();
    while let Some(block) = blocks.next() {
        let length = block.len() as u16;
        packed.push(u8::from(blocks.peek().is_none()));
        packed.extend(length.to_le_bytes());
        packed.extend((!length).to_le_bytes());
        packed.extend_from_slice(block);
    }
    packed.extend(adler(&rows).to_be_bytes());
    let mut header = [width.to_be_bytes(), height.to_be_bytes()].concat();
    header.extend(RGBA_8);
    let mut out = SIGNATURE.to_vec();
    chunk(&mut out, *b"IHDR", &header);
    chunk(&mut out, *b"IDAT", &packed);
    chunk(&mut out, *b"IEND", &[]);
    out
}
