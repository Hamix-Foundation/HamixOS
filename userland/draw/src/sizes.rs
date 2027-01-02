use alloc::vec::Vec;

const USUAL: [(u32, u32); 14] = [
    (3840, 2160),
    (2560, 1600),
    (2560, 1440),
    (1920, 1200),
    (1920, 1080),
    (1680, 1050),
    (1600, 900),
    (1440, 900),
    (1366, 768),
    (1280, 1024),
    (1280, 800),
    (1280, 720),
    (1152, 720),
    (1024, 768),
];

pub fn screen_sizes(native: (u32, u32), largest: (u32, u32)) -> Vec<(u32, u32)> {
    let fits = |size: &(u32, u32)| *size != native && size.0 <= largest.0 && size.1 <= largest.1;
    let mut sizes = Vec::from([native]);
    sizes.extend(USUAL.into_iter().filter(fits));
    sizes
}
