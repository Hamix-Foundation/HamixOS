struct Format {
    sign_bit: u32,
    mantissa_bits: u32,
    min_exponent: i32,
    max_biased: u64,
}

const DOUBLE: Format = Format {
    sign_bit: 63,
    mantissa_bits: 52,
    min_exponent: -1074,
    max_biased: 0x7ff,
};

const SINGLE: Format = Format {
    sign_bit: 31,
    mantissa_bits: 23,
    min_exponent: -149,
    max_biased: 0xff,
};

const TOP: u32 = 125;

#[derive(Clone, Copy)]
struct Wide {
    negative: bool,
    mantissa: u128,
    exponent: i32,
}

impl Wide {
    fn of(x: f64) -> Self {
        let bits = x.to_bits();
        let biased = ((bits >> 52) & 0x7ff) as i32;
        let fraction = bits & ((1 << 52) - 1);
        let (mantissa, exponent) = match biased {
            0 => (fraction, -1074),
            b => (fraction | 1 << 52, b - 1075),
        };
        Self {
            negative: bits >> 63 != 0,
            mantissa: u128::from(mantissa),
            exponent,
        }
    }

    fn normalized(self) -> Self {
        let shift = self.mantissa.leading_zeros() as i32 - (127 - TOP as i32);
        Self {
            mantissa: self.mantissa << shift,
            exponent: self.exponent - shift,
            ..self
        }
    }
}

fn shift_right_sticky(value: u128, by: u32) -> u128 {
    match by {
        0 => value,
        128.. => u128::from(value != 0),
        n => value >> n | u128::from(value & ((1 << n) - 1) != 0),
    }
}

fn round(negative: bool, value: u128, exponent: i32, format: &Format) -> u64 {
    let sign = u64::from(negative) << format.sign_bit;
    if value == 0 {
        return sign;
    }
    let leading = 127 - value.leading_zeros() as i32;
    let shift = (leading - format.mantissa_bits as i32).max(format.min_exponent - exponent);
    let (mut mantissa, mut final_exponent) = match shift {
        s if s <= 0 => ((value << (-s) as u32) as u64, exponent + s),
        s if s >= 128 => (0, exponent + s),
        s => {
            let s = s as u32;
            let kept = (value >> s) as u64;
            let rest = value & ((1u128 << s) - 1);
            let half = 1u128 << (s - 1);
            let up = rest > half || (rest == half && kept & 1 == 1);
            (kept + u64::from(up), exponent + s as i32)
        }
    };
    if mantissa >> (format.mantissa_bits + 1) != 0 {
        mantissa >>= 1;
        final_exponent += 1;
    }
    let biased_bits = ((final_exponent - format.min_exponent) as u64) << format.mantissa_bits;
    let magnitude = biased_bits + mantissa;
    let infinity = format.max_biased << format.mantissa_bits;
    sign | magnitude.min(infinity)
}

fn fused(a: f64, b: f64, c: f64, format: &Format) -> Option<u64> {
    if !(a.is_finite() && b.is_finite() && c.is_finite()) || a == 0.0 || b == 0.0 || c == 0.0 {
        return None;
    }
    let (x, y) = (Wide::of(a), Wide::of(b));
    let product = Wide {
        negative: x.negative != y.negative,
        mantissa: x.mantissa * y.mantissa,
        exponent: x.exponent + y.exponent,
    }
    .normalized();
    let addend = Wide::of(c).normalized();
    let (big, small) = match product.exponent >= addend.exponent {
        true => (product, addend),
        false => (addend, product),
    };
    let distance = (big.exponent - small.exponent) as u32;
    let aligned = shift_right_sticky(small.mantissa, distance);
    let (negative, value) = match big.negative == small.negative {
        true => (big.negative, big.mantissa + aligned),
        false if big.mantissa >= aligned => (big.negative, big.mantissa - aligned),
        false => (small.negative, aligned - big.mantissa),
    };
    let negative = negative && value != 0;
    Some(round(negative, value, big.exponent, format))
}

pub fn fma(a: f64, b: f64, c: f64) -> f64 {
    match fused(a, b, c, &DOUBLE) {
        Some(bits) => f64::from_bits(bits),
        None => a * b + c,
    }
}

pub fn fmaf(a: f32, b: f32, c: f32) -> f32 {
    let (a, b, c) = (f64::from(a), f64::from(b), f64::from(c));
    match fused(a, b, c, &SINGLE) {
        Some(bits) => f32::from_bits(bits as u32),
        None => (a * b + c) as f32,
    }
}
