const ALPHABET: &[u8; 64] = b"./ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789";
const INVALID: u8 = 0xff;

const fn decoding() -> [u8; 256] {
    let mut table = [INVALID; 256];
    let mut i = 0;
    while i < ALPHABET.len() {
        table[ALPHABET[i] as usize] = i as u8;
        i += 1;
    }
    table
}

const DECODE: [u8; 256] = decoding();

pub const fn encoded_len(bytes: usize) -> usize {
    (bytes * 8).div_ceil(6)
}

pub fn encode(bytes: &[u8], out: &mut [u8]) {
    let mut bits = 0u32;
    let mut held = 0;
    let mut at = 0;
    for &b in bytes {
        bits = bits << 8 | u32::from(b);
        held += 8;
        while held >= 6 {
            held -= 6;
            out[at] = ALPHABET[(bits >> held) as usize & 63];
            at += 1;
        }
    }
    if held > 0 {
        out[at] = ALPHABET[(bits << (6 - held)) as usize & 63];
    }
}

pub fn decode(text: &[u8], out: &mut [u8]) -> Option<()> {
    if text.len() != encoded_len(out.len()) {
        return None;
    }
    let mut bits = 0u32;
    let mut held = 0;
    let mut at = 0;
    for &c in text {
        let v = DECODE[usize::from(c)];
        if v == INVALID {
            return None;
        }
        bits = bits << 6 | u32::from(v);
        held += 6;
        if held >= 8 {
            held -= 8;
            if at < out.len() {
                out[at] = (bits >> held) as u8;
                at += 1;
            }
        }
    }
    Some(())
}
