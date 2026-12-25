use crate::bits::{clear_low, high, with_high};

const LN2_HI: f64 = f64::from_bits(0x3fe6_2e42_fee0_0000);
const LN2_LO: f64 = f64::from_bits(0x3dea_39ef_3579_3c76);
const LG1: f64 = f64::from_bits(0x3fe5_5555_5555_5593);
const LG2: f64 = f64::from_bits(0x3fd9_9999_9997_fa04);
const LG3: f64 = f64::from_bits(0x3fd2_4924_9422_9359);
const LG4: f64 = f64::from_bits(0x3fcc_71c5_1d8e_78af);
const LG5: f64 = f64::from_bits(0x3fc7_4664_96cb_03de);
const LG6: f64 = f64::from_bits(0x3fc3_9a09_d078_c69f);
const LG7: f64 = f64::from_bits(0x3fc2_f112_df3e_5244);
const INV_LN2_HI: f64 = f64::from_bits(0x3ff7_1547_6520_0000);
const INV_LN2_LO: f64 = f64::from_bits(0x3de7_05fc_2eef_a200);
const INV_LN10_HI: f64 = f64::from_bits(0x3fdb_cb7b_1520_0000);
const INV_LN10_LO: f64 = f64::from_bits(0x3dbb_9438_ca9a_add5);
const LOG10_2_HI: f64 = f64::from_bits(0x3fd3_4413_509f_6000);
const LOG10_2_LO: f64 = f64::from_bits(0x3d59_fef3_11f1_2b36);
const TWO_54: f64 = f64::from_bits(0x4350_0000_0000_0000);
const SQRT_HALF_HIGH: u32 = 0x3fe6_a09e;
const ONE_HIGH: u32 = 0x3ff0_0000;

pub(crate) struct Parts {
    pub k: f64,
    pub f: f64,
    pub s: f64,
    pub hfsq: f64,
    pub r: f64,
}

pub(crate) enum Split {
    Parts(Parts),
    Special(f64),
}

fn tail(f: f64) -> (f64, f64, f64) {
    let hfsq = 0.5 * f * f;
    let s = f / (2.0 + f);
    let z = s * s;
    let w = z * z;
    let t1 = w * (LG2 + w * (LG4 + w * LG6));
    let t2 = z * (LG1 + w * (LG3 + w * (LG5 + w * LG7)));
    (s, hfsq, t2 + t1)
}

pub(crate) fn split(x: f64) -> Split {
    let mut x = x;
    let mut hx = high(x);
    let mut k: i32 = 0;
    if hx < 0x0010_0000 || hx >> 31 != 0 {
        if x.to_bits() << 1 == 0 {
            return Split::Special(-1.0 / (x * x));
        }
        if hx >> 31 != 0 {
            return Split::Special(f64::NAN);
        }
        k -= 54;
        x *= TWO_54;
        hx = high(x);
    } else if hx >= 0x7ff0_0000 {
        return Split::Special(x + x);
    } else if hx == ONE_HIGH && x.to_bits() << 32 == 0 {
        return Split::Special(0.0);
    }
    hx = hx.wrapping_add(ONE_HIGH - SQRT_HALF_HIGH);
    k += (hx >> 20) as i32 - 0x3ff;
    hx = (hx & 0x000f_ffff) + SQRT_HALF_HIGH;
    let f = with_high(x, hx) - 1.0;
    let (s, hfsq, r) = tail(f);
    Split::Parts(Parts {
        k: f64::from(k),
        f,
        s,
        hfsq,
        r,
    })
}

pub fn log(x: f64) -> f64 {
    match split(x) {
        Split::Special(v) => v,
        Split::Parts(p) => p.s * (p.hfsq + p.r) + p.k * LN2_LO - p.hfsq + p.f + p.k * LN2_HI,
    }
}

fn hi_lo(p: &Parts) -> (f64, f64) {
    let hi = clear_low(p.f - p.hfsq);
    let lo = p.f - hi - p.hfsq + p.s * (p.hfsq + p.r);
    (hi, lo)
}

pub fn log2(x: f64) -> f64 {
    let p = match split(x) {
        Split::Special(v) => return v,
        Split::Parts(p) => p,
    };
    let (hi, lo) = hi_lo(&p);
    let mut val_hi = hi * INV_LN2_HI;
    let mut val_lo = (lo + hi) * INV_LN2_LO + lo * INV_LN2_HI;
    let w = p.k + val_hi;
    val_lo += (p.k - w) + val_hi;
    val_hi = w;
    val_lo + val_hi
}

pub fn log10(x: f64) -> f64 {
    let p = match split(x) {
        Split::Special(v) => return v,
        Split::Parts(p) => p,
    };
    let (hi, lo) = hi_lo(&p);
    let mut val_hi = hi * INV_LN10_HI;
    let y2 = p.k * LOG10_2_HI;
    let mut val_lo = p.k * LOG10_2_LO + (lo + hi) * INV_LN10_LO + lo * INV_LN10_HI;
    let w = y2 + val_hi;
    val_lo += (y2 - w) + val_hi;
    val_hi = w;
    val_lo + val_hi
}

pub fn log1p(x: f64) -> f64 {
    let hx = high(x);
    let mut k = 1;
    let mut c = 0.0;
    let mut f = x;
    if hx < 0x3fda_827a || hx >> 31 != 0 {
        if hx >= 0xbff0_0000 {
            if x == -1.0 {
                return f64::NEG_INFINITY;
            }
            return f64::NAN;
        }
        if hx << 1 < 0x3ca0_0000 << 1 {
            return x;
        }
        if hx <= 0xbfd2_bec4 {
            k = 0;
        }
    } else if hx >= 0x7ff0_0000 {
        return x + x;
    }
    if k != 0 {
        let u = 1.0 + x;
        let mut hu = high(u).wrapping_add(ONE_HIGH - SQRT_HALF_HIGH);
        k = (hu >> 20) as i32 - 0x3ff;
        if k < 54 {
            c = match k >= 2 {
                true => 1.0 - (u - x),
                false => x - (u - 1.0),
            };
            c /= u;
        }
        hu = (hu & 0x000f_ffff) + SQRT_HALF_HIGH;
        f = with_high(u, hu) - 1.0;
    }
    let (s, hfsq, r) = tail(f);
    let dk = f64::from(k);
    s * (hfsq + r) + (dk * LN2_LO + c) - hfsq + f + dk * LN2_HI
}
