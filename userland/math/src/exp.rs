use crate::bits::{magnitude_high, two_product};
use crate::round::scalbn;

const LN2_HI: f64 = f64::from_bits(0x3fe6_2e42_fee0_0000);
const LN2_LO: f64 = f64::from_bits(0x3dea_39ef_3579_3c76);
const INV_LN2: f64 = f64::from_bits(0x3ff7_1547_652b_82fe);
const LN2: f64 = core::f64::consts::LN_2;
const LN2_TAIL: f64 = f64::from_bits(0x3c7a_bc9e_3b39_803f);
const OVERFLOW: f64 = f64::from_bits(0x4086_2e42_fefa_39ef);
const UNDERFLOW: f64 = -f64::from_bits(0x4087_4910_d52d_3051);
const P1: f64 = f64::from_bits(0x3fc5_5555_5555_553e);
const P2: f64 = -f64::from_bits(0x3f66_c16c_16be_bd93);
const P3: f64 = f64::from_bits(0x3f11_566a_af25_de2c);
const P4: f64 = -f64::from_bits(0x3ebb_bd41_c5d2_6bf1);
const P5: f64 = f64::from_bits(0x3e66_3769_72be_a4d0);
const HALF_LN2: u32 = 0x3fd6_2e42;
const THREE_HALVES_LN2: u32 = 0x3ff0_a2b2;
const TINY: u32 = 0x3e30_0000;

fn correction(r: f64) -> f64 {
    let rr = r * r;
    r - rr * (P1 + rr * (P2 + rr * (P3 + rr * (P4 + rr * P5))))
}

pub(crate) fn expm1_curve(r: f64) -> f64 {
    let c = correction(r);
    r * c / (2.0 - c)
}

pub(crate) fn expm1_reduced(hi: f64, lo: f64) -> f64 {
    (expm1_curve(hi - lo) - lo) + hi
}

struct Reduced {
    hi: f64,
    lo: f64,
    k: i32,
}

fn reduce(x: f64) -> Reduced {
    let ix = magnitude_high(x);
    if ix > HALF_LN2 {
        let k = match ix < THREE_HALVES_LN2 {
            true if x < 0.0 => -1,
            true => 1,
            false => (INV_LN2 * x + if x < 0.0 { -0.5 } else { 0.5 }) as i32,
        };
        let kf = f64::from(k);
        return Reduced {
            hi: x - kf * LN2_HI,
            lo: kf * LN2_LO,
            k,
        };
    }
    Reduced { hi: x, lo: 0.0, k: 0 }
}

pub fn exp(x: f64) -> f64 {
    if x.is_nan() {
        return x + x;
    }
    if x > OVERFLOW {
        return f64::INFINITY;
    }
    if x < UNDERFLOW {
        return 0.0;
    }
    if magnitude_high(x) < TINY {
        return 1.0 + x;
    }
    let r = reduce(x);
    let y = 1.0 + expm1_reduced(r.hi, r.lo);
    match r.k {
        0 => y,
        k => scalbn(y, k),
    }
}

pub fn exp2(x: f64) -> f64 {
    if x.is_nan() {
        return x + x;
    }
    if x >= 1024.0 {
        return f64::INFINITY;
    }
    if x < -1075.0 {
        return 0.0;
    }
    let k = crate::round::rint(x);
    let f = x - k;
    let (hi, error) = two_product(f, LN2);
    let lo = -(error + f * LN2_TAIL);
    scalbn(1.0 + expm1_reduced(hi, lo), k as i32)
}

pub fn expm1(x: f64) -> f64 {
    if x.is_nan() {
        return x + x;
    }
    if x > OVERFLOW {
        return f64::INFINITY;
    }
    if x < -40.0 {
        return -1.0;
    }
    if magnitude_high(x) < 0x3c90_0000 {
        return x;
    }
    let r = reduce(x);
    let e = expm1_reduced(r.hi, r.lo);
    match r.k {
        0 => e,
        -1 => 0.5 * (e - 1.0),
        1 if e < -0.25 => 2.0 * (e + 0.5),
        1 => 1.0 + 2.0 * e,
        k if k > 1020 => scalbn(1.0 + e, k),
        k => {
            let scale = scalbn(1.0, k);
            (scale - 1.0) + scale * e
        }
    }
}
