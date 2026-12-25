pub fn high(x: f64) -> u32 {
    (x.to_bits() >> 32) as u32
}

pub fn magnitude_high(x: f64) -> u32 {
    high(x) & 0x7fff_ffff
}

pub fn negative(x: f64) -> bool {
    x.to_bits() >> 63 != 0
}

pub fn clear_low(x: f64) -> f64 {
    f64::from_bits(x.to_bits() & 0xffff_ffff_0000_0000)
}

pub fn with_high(x: f64, high: u32) -> f64 {
    f64::from_bits((u64::from(high) << 32) | (x.to_bits() & 0xffff_ffff))
}

pub fn power_of_two(n: i32) -> f64 {
    f64::from_bits(((0x3ff + n) as u64) << 52)
}

const SPLITTER: f64 = f64::from_bits(0x41a0_0000_0200_0000);

pub fn split(x: f64) -> (f64, f64) {
    let c = SPLITTER * x;
    let hi = c - (c - x);
    (hi, x - hi)
}

pub fn two_product(a: f64, b: f64) -> (f64, f64) {
    let p = a * b;
    let (ah, al) = split(a);
    let (bh, bl) = split(b);
    let error = ((ah * bh - p) + ah * bl + al * bh) + al * bl;
    (p, error)
}

pub fn two_sum(a: f64, b: f64) -> (f64, f64) {
    let s = a + b;
    let bb = s - a;
    (s, (a - (s - bb)) + (b - bb))
}
