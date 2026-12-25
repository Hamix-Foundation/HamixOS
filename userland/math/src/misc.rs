use crate::bits::{power_of_two, split};
use crate::round::sqrt;

const B1: u32 = 715_094_163;
const B2: u32 = 696_219_795;
const P0: f64 = f64::from_bits(0x3ffe_03e6_0f61_e692);
const P1: f64 = -f64::from_bits(0x3ffe_28e0_92f0_2420);
const P2: f64 = f64::from_bits(0x3ff9_f160_4a49_d6c2);
const P3: f64 = -f64::from_bits(0x3fe8_44cb_bee7_51d9);
const P4: f64 = f64::from_bits(0x3fc2_b000_d4e4_edd7);
const SIGN: u64 = 1 << 63;

pub fn cbrt(x: f64) -> f64 {
    let bits = x.to_bits();
    let mut hx = ((bits >> 32) as u32) & 0x7fff_ffff;
    if hx >= 0x7ff0_0000 {
        return x + x;
    }
    if hx < 0x0010_0000 {
        let scaled = (x * power_of_two(54)).to_bits();
        hx = ((scaled >> 32) as u32) & 0x7fff_ffff;
        if hx == 0 {
            return x;
        }
        hx = hx / 3 + B2;
    } else {
        hx = hx / 3 + B1;
    }
    let mut t = f64::from_bits((bits & SIGN) | (u64::from(hx) << 32));
    let r = (t * t) * (t / x);
    t *= (P0 + r * (P1 + r * P2)) + ((r * r) * r) * (P3 + r * P4);
    t = f64::from_bits((t.to_bits() + 0x8000_0000) & 0xffff_ffff_c000_0000);
    let s = t * t;
    let r = x / s;
    let w = t + t;
    let r = (r - t) / (w + r);
    t + t * r
}

fn square(x: f64) -> (f64, f64) {
    let (xh, xl) = split(x);
    let hi = x * x;
    (hi, xh * xh - hi + 2.0 * xh * xl + xl * xl)
}

pub fn hypot(x: f64, y: f64) -> f64 {
    let (mut ux, mut uy) = (x.to_bits() & !SIGN, y.to_bits() & !SIGN);
    if ux < uy {
        core::mem::swap(&mut ux, &mut uy);
    }
    let ex = (ux >> 52) as i32;
    let ey = (uy >> 52) as i32;
    let (mut a, mut b) = (f64::from_bits(ux), f64::from_bits(uy));
    if ey == 0x7ff {
        return b;
    }
    if ex == 0x7ff || uy == 0 {
        return a;
    }
    if ex - ey > 64 {
        return a + b;
    }
    let mut z = 1.0;
    if ex > 0x3ff + 510 {
        z = power_of_two(700);
        a *= power_of_two(-700);
        b *= power_of_two(-700);
    } else if ey < 0x3ff - 450 {
        z = power_of_two(-700);
        a *= power_of_two(700);
        b *= power_of_two(700);
    }
    let (hx, lx) = square(a);
    let (hy, ly) = square(b);
    z * sqrt(ly + lx + hy + hx)
}
