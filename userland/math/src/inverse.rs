use crate::bits::{clear_low, magnitude_high, negative};
use crate::round::{fabs, sqrt};

const PIO2_HI: f64 = f64::from_bits(0x3ff9_21fb_5444_2d18);
const PIO2_LO: f64 = f64::from_bits(0x3c91_a626_3314_5c07);
const PS0: f64 = f64::from_bits(0x3fc5_5555_5555_5555);
const PS1: f64 = -f64::from_bits(0x3fd4_d612_03eb_6f7d);
const PS2: f64 = f64::from_bits(0x3fc9_c155_0e88_4455);
const PS3: f64 = -f64::from_bits(0x3fa4_8228_b568_8f3b);
const PS4: f64 = f64::from_bits(0x3f49_efe0_7501_b288);
const PS5: f64 = f64::from_bits(0x3f02_3de1_0dfd_f709);
const QS1: f64 = -f64::from_bits(0x4003_3a27_1c8a_2d4b);
const QS2: f64 = f64::from_bits(0x4000_2ae5_9c59_8ac8);
const QS3: f64 = -f64::from_bits(0x3fe6_066c_1b8d_0159);
const QS4: f64 = f64::from_bits(0x3fb3_b8c5_b12e_9282);
const ATAN_HI: [f64; 4] = [
    f64::from_bits(0x3fdd_ac67_0561_bb4f),
    f64::from_bits(0x3fe9_21fb_5444_2d18),
    f64::from_bits(0x3fef_730b_d281_f69b),
    f64::from_bits(0x3ff9_21fb_5444_2d18),
];
const ATAN_LO: [f64; 4] = [
    f64::from_bits(0x3c7a_2b7f_222f_65e2),
    f64::from_bits(0x3c81_a626_3314_5c07),
    f64::from_bits(0x3c70_0788_7af0_cbbd),
    f64::from_bits(0x3c91_a626_3314_5c07),
];
const AT: [f64; 11] = [
    f64::from_bits(0x3fd5_5555_5555_550d),
    -f64::from_bits(0x3fc9_9999_9998_ebc4),
    f64::from_bits(0x3fc2_4924_9200_83ff),
    -f64::from_bits(0x3fbc_71c6_fe23_1671),
    f64::from_bits(0x3fb7_45cd_c54c_206e),
    -f64::from_bits(0x3fb3_b0f2_af74_9a6d),
    f64::from_bits(0x3fb1_0d66_a0d0_3d51),
    -f64::from_bits(0x3fad_de2d_52de_fd9a),
    f64::from_bits(0x3fa9_7b4b_2476_0deb),
    -f64::from_bits(0x3fa2_b444_2c6a_6c2f),
    f64::from_bits(0x3f90_ad3a_e322_da11),
];
const PI: f64 = f64::from_bits(0x4009_21fb_5444_2d18);
const PI_LO: f64 = f64::from_bits(0x3ca1_a626_3314_5c07);
const TINY: f64 = f64::from_bits(0x3870_0000_0000_0000);

fn ratio(z: f64) -> f64 {
    let p = z * (PS0 + z * (PS1 + z * (PS2 + z * (PS3 + z * (PS4 + z * PS5)))));
    let q = 1.0 + z * (QS1 + z * (QS2 + z * (QS3 + z * QS4)));
    p / q
}

pub fn asin(x: f64) -> f64 {
    let ix = magnitude_high(x);
    if ix >= 0x3ff0_0000 {
        if (ix - 0x3ff0_0000) | (x.to_bits() as u32) == 0 {
            return x * PIO2_HI + TINY;
        }
        return f64::NAN;
    }
    if ix < 0x3fe0_0000 {
        if (0x0010_0000..0x3e50_0000).contains(&ix) {
            return x;
        }
        return x + x * ratio(x * x);
    }
    let z = (1.0 - fabs(x)) * 0.5;
    let s = sqrt(z);
    let r = ratio(z);
    let y = match ix >= 0x3fef_3333 {
        true => PIO2_HI - (2.0 * (s + s * r) - PIO2_LO),
        false => {
            let f = clear_low(s);
            let c = (z - f * f) / (s + f);
            0.5 * PIO2_HI - (2.0 * s * r - (PIO2_LO - 2.0 * c) - (0.5 * PIO2_HI - 2.0 * f))
        }
    };
    if negative(x) { -y } else { y }
}

pub fn acos(x: f64) -> f64 {
    let ix = magnitude_high(x);
    if ix >= 0x3ff0_0000 {
        if (ix - 0x3ff0_0000) | (x.to_bits() as u32) == 0 {
            return match negative(x) {
                true => 2.0 * PIO2_HI + TINY,
                false => 0.0,
            };
        }
        return f64::NAN;
    }
    if ix < 0x3fe0_0000 {
        if ix <= 0x3c60_0000 {
            return PIO2_HI + TINY;
        }
        return PIO2_HI - (x - (PIO2_LO - x * ratio(x * x)));
    }
    if negative(x) {
        let z = (1.0 + x) * 0.5;
        let s = sqrt(z);
        let w = ratio(z) * s - PIO2_LO;
        return 2.0 * (PIO2_HI - (s + w));
    }
    let z = (1.0 - x) * 0.5;
    let s = sqrt(z);
    let df = clear_low(s);
    let c = (z - df * df) / (s + df);
    let w = ratio(z) * s + c;
    2.0 * (df + w)
}

pub fn atan(x: f64) -> f64 {
    let ix = magnitude_high(x);
    let sign = negative(x);
    if ix >= 0x4410_0000 {
        if x.is_nan() {
            return x;
        }
        let z = ATAN_HI[3] + TINY;
        return if sign { -z } else { z };
    }
    let (id, x) = match ix {
        _ if ix < 0x3fdc_0000 => {
            if ix < 0x3e40_0000 {
                return x;
            }
            (None, x)
        }
        _ => {
            let a = fabs(x);
            match ix {
                _ if ix < 0x3fe6_0000 => (Some(0), (2.0 * a - 1.0) / (2.0 + a)),
                _ if ix < 0x3ff3_0000 => (Some(1), (a - 1.0) / (a + 1.0)),
                _ if ix < 0x4003_8000 => (Some(2), (a - 1.5) / (1.0 + 1.5 * a)),
                _ => (Some(3), -1.0 / a),
            }
        }
    };
    let z = x * x;
    let w = z * z;
    let s1 = z * (AT[0] + w * (AT[2] + w * (AT[4] + w * (AT[6] + w * (AT[8] + w * AT[10])))));
    let s2 = w * (AT[1] + w * (AT[3] + w * (AT[5] + w * (AT[7] + w * AT[9]))));
    let Some(id) = id else {
        return x - x * (s1 + s2);
    };
    let z = ATAN_HI[id] - ((x * (s1 + s2) - ATAN_LO[id]) - x);
    if sign { -z } else { z }
}

pub fn atan2(y: f64, x: f64) -> f64 {
    if x.is_nan() || y.is_nan() {
        return x + y;
    }
    if x == 1.0 {
        return atan(y);
    }
    let m = u32::from(negative(y)) | (u32::from(negative(x)) << 1);
    let (ix, iy) = (magnitude_high(x), magnitude_high(y));
    if y == 0.0 {
        return match m {
            0 | 1 => y,
            2 => PI + TINY,
            _ => -PI - TINY,
        };
    }
    if x == 0.0 {
        return if m & 1 != 0 { -PIO2_HI - TINY } else { PIO2_HI + TINY };
    }
    if x.is_infinite() {
        return match (y.is_infinite(), m) {
            (true, 0) => PI / 4.0 + TINY,
            (true, 1) => -PI / 4.0 - TINY,
            (true, 2) => 3.0 * PI / 4.0 + TINY,
            (true, _) => -3.0 * PI / 4.0 - TINY,
            (false, 0) => 0.0,
            (false, 1) => -0.0,
            (false, 2) => PI + TINY,
            (false, _) => -PI - TINY,
        };
    }
    if y.is_infinite() || ix + (64 << 20) < iy {
        return if m & 1 != 0 { -PIO2_HI - TINY } else { PIO2_HI + TINY };
    }
    let z = match m & 2 != 0 && iy + (64 << 20) < ix {
        true => 0.0,
        false => atan(fabs(y / x)),
    };
    match m {
        0 => z,
        1 => -z,
        2 => PI - (z - PI_LO),
        _ => (z - PI_LO) - PI,
    }
}
