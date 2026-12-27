const CRC_POLYNOMIAL: u32 = 0xedb8_8320;
const ADLER_MODULUS: u32 = 65_521;
const ADLER_BATCH: usize = 5552;

const TABLES: [[u32; 256]; 8] = {
    let mut tables = [[0u32; 256]; 8];
    let mut i = 0;
    while i < 256 {
        let mut value = i as u32;
        let mut bit = 0;
        while bit < 8 {
            value = value >> 1 ^ if value & 1 == 1 { CRC_POLYNOMIAL } else { 0 };
            bit += 1;
        }
        tables[0][i] = value;
        i += 1;
    }
    let mut t = 1;
    while t < 8 {
        let mut i = 0;
        while i < 256 {
            let before = tables[t - 1][i];
            tables[t][i] = before >> 8 ^ tables[0][(before & 0xff) as usize];
            i += 1;
        }
        t += 1;
    }
    tables
};

pub fn crc32(data: &[u8]) -> u32 {
    let mut crc = !0u32;
    let (groups, rest) = data.as_chunks::<8>();
    for group in groups {
        let mixed = (u64::from_le_bytes(*group) ^ u64::from(crc)).to_le_bytes();
        crc = (0..8).fold(0, |all, i| all ^ TABLES[7 - i][usize::from(mixed[i])]);
    }
    for byte in rest {
        crc = crc >> 8 ^ TABLES[0][usize::from(crc as u8 ^ byte)];
    }
    !crc
}

pub fn adler32(data: &[u8]) -> u32 {
    let (mut a, mut b) = (1u32, 0u32);
    for batch in data.chunks(ADLER_BATCH) {
        for byte in batch {
            a += u32::from(*byte);
            b += a;
        }
        a %= ADLER_MODULUS;
        b %= ADLER_MODULUS;
    }
    b << 16 | a
}
