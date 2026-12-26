pub const EDID_BYTES: usize = 128;

const HEADER: [u8; 8] = [0, 0xff, 0xff, 0xff, 0xff, 0xff, 0xff, 0];
const PREFERRED: usize = 54;
const WIDTH_LOW: usize = PREFERRED + 2;
const WIDTH_HIGH: usize = PREFERRED + 4;
const HEIGHT_LOW: usize = PREFERRED + 5;
const HEIGHT_HIGH: usize = PREFERRED + 7;

pub fn preferred_size(edid: &[u8; EDID_BYTES]) -> Option<(u32, u32)> {
    let sum = edid.iter().fold(0u8, |sum, &byte| sum.wrapping_add(byte));
    let describes_a_mode = edid[PREFERRED..PREFERRED + 2] != [0, 0];
    if edid[..HEADER.len()] != HEADER || sum != 0 || !describes_a_mode {
        return None;
    }
    let size = |low: usize, high: usize| u32::from(edid[low]) | u32::from(edid[high] >> 4) << 8;
    Some((size(WIDTH_LOW, WIDTH_HIGH), size(HEIGHT_LOW, HEIGHT_HIGH)))
}
