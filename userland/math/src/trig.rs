use crate::bits::{clear_low, magnitude_high, two_product, two_sum};
use crate::table::TWO_OVER_PI;

const S1: f64 = -f64::from_bits(0x3fc5_5555_5555_5549);
const S2: f64 = f64::from_bits(0x3f81_1111_1110_f8a6);
const S3: f64 = -f64::from_bits(0x3f2a_01a0_19c1_61d5);
const S4: f64 = f64::from_bits(0x3ec7_1de3_57b1_fe7d);
const S5: f64 = -f64::from_bits(0x3e5a_e5e6_8a2b_9ceb);
const S6: f64 = f64::from_bits(0x3de5_d93a_5acf_d57c);
const C1: f64 = f64::from_bits(0x3fa5_5555_5555_554c);
const C2: f64 = -f64::from_bits(0x3f56_c16c_16c1_5177);
const C3: f64 = f64::from_bits(0x3efa_01a0_19cb_1590);
const C4: f64 = -f64::from_bits(0x3e92_7e4f_809c_52ad);
const C5: f64 = f64::from_bits(0x3e21_ee9e_bdb4_b1c4);
const C6: f64 = -f64::from_bits(0x3da8_fae9_be88_38d4);
const T: [f64; 13] = [
    f64::from_bits(0x3fd5_5555_5555_5563),
    f64::from_bits(0x3fc1_1111_1110_fe7a),
    f64::from_bits(0x3fab_a1ba_1bb3_41fe),
    f64::from_bits(0x3f96_64f4_8406_d637),
    f64::from_bits(0x3f82_26e3_e96e_8493),
    f64::from_bits(0x3f6d_6d22_c956_0328),
    f64::from_bits(0x3f57_dbc8_fee0_8315),
    f64::from_bits(0x3f43_44d8_f2f2_6501),
    f64::from_bits(0x3f30_26f7_1a8d_1068),
    f64::from_bits(0x3f14_7e88_a037_92a6),
    f64::from_bits(0x3f12_b80f_32f0_a7e9),
    -f64::from_bits(0x3ef3_75cb_db60_5373),
    f64::from_bits(0x3efb_2a70_74bf_7ad4),
];
const PIO4: f64 = f64::from_bits(0x3fe9_21fb_5444_2d18);
const PIO4_LO: f64 = f64::from_bits(0x3c81_a626_3314_5c07);
const PIO2_HI: f64 = f64::from_bits(0x3ff9_21fb_5444_2d18);
const PIO2_LO: f64 = f64::from_bits(0x3c91_a626_3314_5c07);
const PI_QUARTER_HIGH: u32 = 0x3fe9_21fb;
const FRACTION_MASK: u64 = (1 << 62) - 1;
const TWO_MINUS_128: f64 = f64::from_bits((1023 - 128) << 52);

fn kernel_sin(x: f64, y: f64, with_tail: bool) -> f64 {
    let z = x * x;
    let w = z * z;
    let r = S2 + z * (S3 + z * S4) + z * w * (S5 + z * S6);
    let v = z * x;
    match with_tail {
        false => x + v * (S1 + z * r),
        true => x - ((z * (0.5 * y - v * r) - y) - v * S1),
    }
}

fn kernel_cos(x: f64, y: f64) -> f64 {
    let z = x * x;
    let w = z * z;
    let r = z * (C1 + z * (C2 + z * C3)) + w * w * (C4 + z * (C5 + z * C6));
    let hz = 0.5 * z;
    let w = 1.0 - hz;
    w + (((1.0 - w) - hz) + (z * r - x * y))
}

fn kernel_tan(x: f64, y: f64, odd: bool) -> f64 {
    let negative = x < 0.0;
    let big = magnitude_high(x) >= 0x3fe5_9428;
    let (mut x, mut y) = (x, y);
    if big {
        if negative {
            x = -x;
            y = -y;
        }
        x = (PIO4 - x) + (PIO4_LO - y);
        y = 0.0;
    }
    let z = x * x;
    let w = z * z;
    let r = T[1] + w * (T[3] + w * (T[5] + w * (T[7] + w * (T[9] + w * T[11]))));
    let v = z * (T[2] + w * (T[4] + w * (T[6] + w * (T[8] + w * (T[10] + w * T[12])))));
    let s = z * x;
    let r = y + z * (s * (r + v) + y) + s * T[0];
    let w = x + r;
    if big {
        let s = if odd { -1.0 } else { 1.0 };
        let v = s - 2.0 * (x + (r - w * w / (w + s)));
        return if negative { -v } else { v };
    }
    if !odd {
        return w;
    }
    let w0 = clear_low(w);
    let v = r - (w0 - x);
    let a = -1.0 / w;
    let a0 = clear_low(a);
    a0 + a * (1.0 + a0 * w0 + a0 * v)
}

fn chunk(start: i64) -> u64 {
    if start + 63 < 1 {
        return 0;
    }
    if start < 1 {
        return chunk(1) >> (1 - start);
    }
    let bit = (start - 1) as usize;
    let (word, offset) = (bit / 64, bit % 64);
    let at = |i: usize| TWO_OVER_PI.get(i).copied().unwrap_or(0);
    match offset {
        0 => at(word),
        o => (at(word) << o) | (at(word + 1) >> (64 - o)),
    }
}

pub(crate) struct Reduced {
    pub quadrant: i32,
    pub hi: f64,
    pub lo: f64,
}

pub(crate) fn reduce(x: f64) -> Reduced {
    let bits = x.to_bits();
    let biased = ((bits >> 52) & 0x7ff) as i64;
    let mantissa = (bits & ((1 << 52) - 1)) | if biased == 0 { 0 } else { 1 << 52 };
    let e = biased.max(1) - 1075;
    let first = e - 1;
    let (s2, s1, s0) = (chunk(first), chunk(first + 64), chunk(first + 128));
    let m = u128::from(mantissa);
    let p0 = m * u128::from(s0);
    let p1 = m * u128::from(s1);
    let p2 = m * u128::from(s2);
    let w0 = p0 as u64;
    let carry1 = (p0 >> 64) + u128::from(p1 as u64);
    let w1 = carry1 as u64;
    let w2 = ((carry1 >> 64) + (p1 >> 64) + u128::from(p2 as u64)) as u64;
    let mut quadrant = (w2 >> 62) as i32;
    let fraction_bits = (((u128::from(w2 & FRACTION_MASK) << 64) | u128::from(w1)) << 2) | u128::from(w0 >> 62);
    let fraction = fraction_bits as i128;
    if fraction < 0 {
        quadrant += 1;
    }
    let hi = fraction as f64;
    let lo = fraction.wrapping_sub(hi as i128) as f64;
    let (fh, fl) = two_sum(hi * TWO_MINUS_128, lo * TWO_MINUS_128);
    let (product, error) = two_product(fh, PIO2_HI);
    let (yh, yl) = two_sum(product, error + fh * PIO2_LO + fl * PIO2_HI);
    match bits >> 63 {
        0 => Reduced {
            quadrant: quadrant & 3,
            hi: yh,
            lo: yl,
        },
        _ => Reduced {
            quadrant: quadrant.wrapping_neg() & 3,
            hi: -yh,
            lo: -yl,
        },
    }
}

pub fn sin(x: f64) -> f64 {
    let ix = magnitude_high(x);
    if ix <= PI_QUARTER_HIGH {
        return match ix < 0x3e50_0000 {
            true => x,
            false => kernel_sin(x, 0.0, false),
        };
    }
    if ix >= 0x7ff0_0000 {
        return f64::NAN;
    }
    let r = reduce(x);
    match r.quadrant {
        0 => kernel_sin(r.hi, r.lo, true),
        1 => kernel_cos(r.hi, r.lo),
        2 => -kernel_sin(r.hi, r.lo, true),
        _ => -kernel_cos(r.hi, r.lo),
    }
}

pub fn cos(x: f64) -> f64 {
    let ix = magnitude_high(x);
    if ix <= PI_QUARTER_HIGH {
        return match ix < 0x3e46_a09e {
            true => 1.0,
            false => kernel_cos(x, 0.0),
        };
    }
    if ix >= 0x7ff0_0000 {
        return f64::NAN;
    }
    let r = reduce(x);
    match r.quadrant {
        0 => kernel_cos(r.hi, r.lo),
        1 => -kernel_sin(r.hi, r.lo, true),
        2 => -kernel_cos(r.hi, r.lo),
        _ => kernel_sin(r.hi, r.lo, true),
    }
}

pub fn sincos(x: f64) -> (f64, f64) {
    (sin(x), cos(x))
}

pub fn tan(x: f64) -> f64 {
    let ix = magnitude_high(x);
    if ix <= PI_QUARTER_HIGH {
        return match ix < 0x3e40_0000 {
            true => x,
            false => kernel_tan(x, 0.0, false),
        };
    }
    if ix >= 0x7ff0_0000 {
        return f64::NAN;
    }
    let r = reduce(x);
    kernel_tan(r.hi, r.lo, r.quadrant & 1 != 0)
}
