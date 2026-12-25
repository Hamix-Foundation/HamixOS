use super::value::{Class, LARGEST_EXPONENT, Long, MANTISSA_BITS, Parts};

fn one() -> Long {
    Long::whole(1)
}

pub fn trunc(x: Long) -> Long {
    if !x.is_ordinary() {
        return x;
    }
    let parts = x.parts();
    match parts.exponent {
        0.. => x,
        e if -e >= MANTISSA_BITS as i32 => Long::ZERO.with_sign(parts.negative),
        e => Parts {
            mantissa: parts.mantissa >> -e << -e,
            ..parts
        }
        .value(),
    }
}

pub fn floor(x: Long) -> Long {
    let whole = trunc(x);
    match whole > x {
        true => whole - one(),
        false => whole,
    }
}

pub fn ceil(x: Long) -> Long {
    let whole = trunc(x);
    match whole < x {
        true => (whole + one()).with_sign(x.is_negative()),
        false => whole,
    }
}

pub fn round(x: Long) -> Long {
    let whole = trunc(x);
    let rest = (x - whole).abs();
    match rest >= Long::from(0.5) {
        true => (whole.abs() + one()).with_sign(x.is_negative()),
        false => whole,
    }
}

pub fn nearest_even(x: Long) -> Long {
    if !x.is_ordinary() {
        return x;
    }
    let whole = trunc(x);
    let rest = (x - whole).abs();
    let half = Long::from(0.5);
    let odd = || !(trunc(whole.scaled(-1)).scaled(1) == whole);
    match rest > half || (rest == half && odd()) {
        true => (whole.abs() + one()).with_sign(x.is_negative()),
        false => whole.with_sign(x.is_negative()),
    }
}

pub fn to_integer(x: Long) -> i64 {
    if !x.is_ordinary() {
        return if x.is_zero() { 0 } else { i64::MIN };
    }
    let parts = trunc(x).parts();
    if parts.mantissa == 0 {
        return 0;
    }
    let magnitude = match parts.exponent {
        ..=-128 => 0,
        e @ -127..0 => parts.mantissa >> -e,
        e @ 0..=14 => parts.mantissa << e,
        _ => return i64::MIN,
    };
    match (i64::try_from(magnitude), parts.negative) {
        (Ok(m), true) => -m,
        (Ok(m), false) => m,
        (Err(_), _) => i64::MIN,
    }
}

pub fn split(x: Long) -> (Long, i32) {
    match x.class() {
        Class::Finite => {
            let exponent = x.exponent() + 1;
            (x.scaled(-exponent), exponent)
        }
        _ => (x, 0),
    }
}

pub fn exponent_of(x: Long) -> Long {
    match x.class() {
        Class::Nan => x,
        Class::Infinite => x.abs(),
        Class::Zero => Long::INFINITY.with_sign(true),
        Class::Finite => Long::whole(x.exponent().into()),
    }
}

pub fn integer_exponent_of(x: Long) -> i32 {
    match x.class() {
        Class::Nan | Class::Infinite => i32::MAX,
        Class::Zero => -i32::MAX,
        Class::Finite => x.exponent(),
    }
}

pub struct Division {
    pub rest: Long,
    pub quotient: u64,
}

pub fn divide(x: Long, y: Long, nearest: bool) -> Division {
    if x.is_nan() || y.is_nan() || x.is_infinite() || y.is_zero() {
        return Division {
            rest: Long::nan(),
            quotient: 0,
        };
    }
    if x.is_zero() || y.is_infinite() {
        return Division { rest: x, quotient: 0 };
    }
    let (a, b) = (x.parts(), y.parts());
    if a.exponent < b.exponent - 1 {
        return Division { rest: x, quotient: 0 };
    }
    let (mut rest, mut quotient) = (a.mantissa, 0u64);
    let exponent = a.exponent.min(b.exponent);
    let divisor = b.mantissa;
    let (mut rest, exponent) = match a.exponent < b.exponent {
        true => (rest, exponent),
        false => {
            for step in (0..=a.exponent - b.exponent).rev() {
                quotient <<= 1;
                if rest >= divisor {
                    rest -= divisor;
                    quotient |= 1;
                }
                if step != 0 {
                    rest <<= 1;
                }
            }
            (rest, exponent)
        }
    };
    let divisor = divisor << (b.exponent - exponent);
    let mut negative = a.negative;
    if nearest {
        let twice = rest << 1;
        if twice > divisor || (twice == divisor && quotient & 1 == 1) {
            rest = divisor - rest;
            quotient = quotient.wrapping_add(1);
            negative = !negative;
        }
    }
    let rest = match rest {
        0 => Long::ZERO.with_sign(a.negative),
        mantissa => Parts {
            negative,
            exponent,
            mantissa,
        }
        .value(),
    };
    Division { rest, quotient }
}

pub fn least(x: Long, y: Long) -> Long {
    match (x.is_nan(), y.is_nan()) {
        (true, _) => y,
        (_, true) => x,
        _ if x == y => x.with_sign(x.is_negative() || y.is_negative()),
        _ if x < y => x,
        _ => y,
    }
}

pub fn greatest(x: Long, y: Long) -> Long {
    match (x.is_nan(), y.is_nan()) {
        (true, _) => y,
        (_, true) => x,
        _ if x == y => x.with_sign(x.is_negative() && y.is_negative()),
        _ if x > y => x,
        _ => y,
    }
}

pub fn next_after(x: Long, y: Long) -> Long {
    match () {
        () if x.is_nan() || y.is_nan() => x + y,
        () if x == y => y,
        () if x.is_infinite() => largest().with_sign(x.is_negative()),
        () => x.next(y > x),
    }
}

fn largest() -> Long {
    Parts {
        negative: false,
        exponent: LARGEST_EXPONENT - MANTISSA_BITS as i32 + 1,
        mantissa: u128::MAX >> (128 - MANTISSA_BITS),
    }
    .value()
}

pub fn strict_extreme(x: Long, y: Long, highest: bool) -> Long {
    match () {
        () if x.is_nan() => x,
        () if y.is_nan() => y,
        () if x == y => match x.is_negative() != highest {
            true => x,
            false => y,
        },
        () if (x > y) == highest => x,
        () => y,
    }
}

pub fn numeric_extreme(x: Long, y: Long, highest: bool) -> Long {
    match (x.is_nan(), y.is_nan()) {
        (true, false) => y,
        (false, true) => x,
        _ => strict_extreme(x, y, highest),
    }
}
