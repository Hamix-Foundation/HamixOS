use super::exact::{nearest_even, to_integer, trunc};
use super::two_over_pi::TWO_OVER_PI;
use super::value::{LARGEST_EXPONENT, Long, MANTISSA_BITS, Parts, SMALLEST_EXPONENT};

const PI_HALF: (i32, [u128; 3]) = (
    0,
    [
        0xc90f_daa2_2168_c234_c4c6_628b_80dc_1cd1,
        0x2902_4e08_8a67_cc74_020b_bea6_3b13_9b22,
        0x514a_0879_8e34_04dd_ef95_19b3_cd3a_431b,
    ],
);
const LN_2: (i32, [u128; 3]) = (
    -1,
    [
        0xb172_17f7_d1cf_79ab_c9e3_b398_03f2_f6af,
        0x40f3_4326_7298_b62d_8a0d_175b_8baa_fa2b,
        0xe7b8_7620_6deb_ac98_5595_52fb_4afa_1b10,
    ],
);
const LN_10: (i32, u128) = (1, 0x935d_8ddd_aaa8_ac16_ea56_d62b_82d3_0a28);
const STEP_BITS: u32 = 32;
const PIECE_BITS: u32 = MANTISSA_BITS - STEP_BITS;
const PIECES: usize = 384 / PIECE_BITS as usize;
const REACH: i32 = 48;
const WINDOW: usize = 6;
const HALF_TURN: u64 = 1 << 62;
const EXTRA_BITS: i32 = 24;
const LAST_TERM: i32 = MANTISSA_BITS as i32 + 8;

fn one() -> Long {
    Long::whole(1)
}

fn two() -> Long {
    Long::whole(2)
}

fn piece((exponent, words): (i32, [u128; 3]), index: usize) -> Long {
    let start = index as u32 * PIECE_BITS;
    let (word, offset) = ((start / 128) as usize, start % 128);
    let high = words[word] << offset;
    let low = match (offset, words.get(word + 1)) {
        (0, _) | (_, None) => 0,
        (_, Some(next)) => next >> (128 - offset),
    };
    let bits = (high | low) >> (128 - PIECE_BITS) << (128 - PIECE_BITS);
    Long::fixed(exponent - start as i32, bits)
}

#[derive(Clone, Copy)]
struct Pair {
    high: Long,
    low: Long,
}

fn sum(a: Long, b: Long) -> Pair {
    let high = a + b;
    let back = high - a;
    Pair {
        high,
        low: (a - (high - back)) + (b - back),
    }
}

fn halves(x: Long) -> (Long, Long) {
    let factor = one().scaled((MANTISSA_BITS as i32 + 1) / 2) + one();
    let wide = x * factor;
    let high = wide - (wide - x);
    (high, x - high)
}

fn product(a: Long, b: Long) -> Pair {
    let high = a * b;
    let ((ah, al), (bh, bl)) = (halves(a), halves(b));
    Pair {
        high,
        low: ((ah * bh - high) + ah * bl + al * bh) + al * bl,
    }
}

fn without_multiple(x: Long, count: Long, constant: (i32, [u128; 3])) -> Pair {
    let mut left = Pair {
        high: x,
        low: Long::ZERO.value(),
    };
    for index in 0..PIECES {
        let step = sum(left.high, -(count * piece(constant, index)));
        left = sum(step.high, step.low + left.low);
    }
    left
}

struct Turn {
    quarter: i64,
    angle: Pair,
}

fn window(first_bit: i32) -> [u64; WINDOW] {
    let (word, offset) = (first_bit.div_euclid(64), first_bit.rem_euclid(64));
    core::array::from_fn(|i| {
        let digits = |index: i32| usize::try_from(index).ok().and_then(|index| TWO_OVER_PI.get(index));
        let at = |index: usize| u128::from(digits(word + index as i32).copied().unwrap_or(0));
        ((at(i) << 64 | at(i + 1)) << offset >> 64) as u64
    })
}

fn turned_by(mantissa: u128, window: &[u64; WINDOW]) -> [u64; WINDOW] {
    let mut out = [0u64; WINDOW];
    for (shift, factor) in [(0, mantissa as u64), (1, (mantissa >> 64) as u64)] {
        let mut carry = 0;
        for i in (shift..WINDOW).rev() {
            let step = u128::from(window[i]) * u128::from(factor);
            let total = step + u128::from(out[i - shift]) + carry;
            out[i - shift] = total as u64;
            carry = total >> 64;
        }
    }
    out
}

fn distant_turn(x: Long) -> Turn {
    let parts = x.parts();
    let found = turned_by(parts.mantissa, &window(parts.exponent - 2));
    let mut quarter = i64::from((found[0] >> 62) as u8);
    let below = found[0] & (HALF_TURN - 1) >= HALF_TURN >> 1;
    let sign = if below { u64::MAX } else { 0 };
    let first = (found[0] & (HALF_TURN - 1)) ^ if below { HALF_TURN - 1 } else { 0 };
    let words = [
        first,
        found[1] ^ sign,
        found[2] ^ sign,
        found[3] ^ sign,
        found[4] ^ sign,
    ];
    quarter += i64::from(below);
    let share = words
        .iter()
        .enumerate()
        .rev()
        .fold(Long::ZERO.value(), |total, (i, &word)| {
            total
                + Parts {
                    negative: below,
                    exponent: 2 - 64 * (i as i32 + 1),
                    mantissa: word.into(),
                }
                .value()
        });
    let lead = words.iter().enumerate().fold(-share, |total, (i, &word)| {
        total
            + Parts {
                negative: below,
                exponent: 2 - 64 * (i as i32 + 1),
                mantissa: word.into(),
            }
            .value()
    });
    let quarter_turn = Long::fixed(PI_HALF.0, PI_HALF.1[0]);
    let angle = product(share, quarter_turn);
    let low = angle.low + lead * quarter_turn + share * low_quarter();
    let angle = sum(angle.high, low);
    match parts.negative {
        true => Turn {
            quarter: -quarter & 3,
            angle: Pair {
                high: -angle.high,
                low: -angle.low,
            },
        },
        false => Turn {
            quarter: quarter & 3,
            angle,
        },
    }
}

fn turn(x: Long) -> Turn {
    let quarter = piece(PI_HALF, 0);
    let mut left = Pair {
        high: x,
        low: Long::ZERO.value(),
    };
    if x.exponent() > REACH {
        return distant_turn(x);
    }
    let mut quarters = 0;
    while left.high.abs() > quarter.scaled(-1) {
        let count = nearest_even(left.high / quarter);
        let excess = (count.exponent() - STEP_BITS as i32 + 2).max(0);
        let count = trunc(count.scaled(-excess)).scaled(excess);
        if count.is_zero() {
            break;
        }
        let rest = without_multiple(left.high, count, PI_HALF);
        left = sum(rest.high, rest.low + left.low);
        quarters += to_integer(count) & 3;
        if count.abs() <= one() {
            break;
        }
    }
    Turn {
        quarter: quarters & 3,
        angle: left,
    }
}

fn series(first: Long, square: Long, mut index: i64, alternating: bool) -> Long {
    let mut term = first;
    let mut total = Long::ZERO.value();
    let floor = first.exponent() - LAST_TERM;
    while !term.is_zero() && term.exponent() > floor {
        let next = term * square / Long::whole((index + 1) * (index + 2));
        term = if alternating { -next } else { next };
        total = total + term;
        index += 2;
    }
    total
}

fn sine_of(angle: Pair) -> Long {
    let x = angle.high;
    if x.is_zero() {
        return x;
    }
    let square = x * x;
    x + (series(x, square, 1, true) + angle.low * (one() - square.scaled(-1)))
}

fn cosine_of(angle: Pair) -> Long {
    let square = angle.high * angle.high;
    let half = square.scaled(-1);
    let lead = one() - half;
    let lost = (one() - lead) - half;
    let rest = match square.is_zero() {
        true => square,
        false => series(-half, square, 2, true),
    };
    lead + (lost + (rest - angle.high * angle.low))
}

pub fn sine_and_cosine(x: Long) -> (Long, Long) {
    if x.is_nan() || x.is_infinite() {
        return (Long::nan(), Long::nan());
    }
    if x.is_zero() {
        return (x, one());
    }
    let Turn { quarter, angle } = turn(x);
    let (s, c) = (sine_of(angle), cosine_of(angle));
    match quarter {
        0 => (s, c),
        1 => (c, -s),
        2 => (-s, -c),
        _ => (-c, s),
    }
}

pub fn tangent(x: Long) -> Long {
    let (s, c) = sine_and_cosine(x);
    s / c
}

pub fn arc_tangent(x: Long) -> Long {
    if x.is_nan() || x.is_zero() {
        return x;
    }
    if x.abs().is_infinite() || x.exponent() > MANTISSA_BITS as i32 + 2 {
        return Long::fixed(PI_HALF.0, PI_HALF.1[0]).with_sign(x.is_negative());
    }
    if x.exponent() < -(MANTISSA_BITS as i32) {
        return x;
    }
    if x.abs() > one() {
        let quarter = Long::fixed(PI_HALF.0, PI_HALF.1[0]);
        let rest = Long::fixed(PI_HALF.0 - 128, PI_HALF.1[1]);
        let near = arc_tangent(one() / x.abs());
        let answer = quarter - (near - if MANTISSA_BITS > 64 { rest } else { low_quarter() });
        return answer.with_sign(x.is_negative());
    }
    let guess = Long::from(hxmath::atan(x.to_f64()));
    let (s, c) = sine_and_cosine(guess);
    let error = (x * c - s) / (c + x * s);
    guess + (error - error * error * error / Long::whole(3))
}

fn low_quarter() -> Long {
    let whole = Long::fixed(PI_HALF.0, PI_HALF.1[0]);
    let mut rest = Long::ZERO.value() - whole;
    for index in 0..PIECES {
        rest = rest + piece(PI_HALF, index);
    }
    rest
}

pub fn arc_tangent_of(y: Long, x: Long) -> Long {
    if x.is_nan() || y.is_nan() {
        return x + y;
    }
    let half_turn = Long::fixed(PI_HALF.0 + 1, PI_HALF.1[0]);
    let answer = match (y.is_zero(), x.is_zero(), y.is_infinite(), x.is_infinite()) {
        (true, ..) => Long::ZERO.value(),
        (_, true, ..) | (_, _, true, false) => return half_turn.scaled(-1).with_sign(y.is_negative()),
        (_, _, true, true) => half_turn.scaled(-2),
        (_, _, false, true) => Long::ZERO.value(),
        _ if y.exponent() - x.exponent() > MANTISSA_BITS as i32 + 2 => half_turn.scaled(-1),
        _ => arc_tangent((y / x).abs()),
    };
    match x.is_negative() {
        true => half_turn - (answer - low_quarter().scaled(1)),
        false => answer,
    }
    .with_sign(y.is_negative())
}

pub fn arc_sine(x: Long) -> Long {
    match x.is_zero() {
        true => x,
        false => arc_tangent_of(x, ((one() - x) * (one() + x)).sqrt()),
    }
}

pub fn arc_cosine(x: Long) -> Long {
    match x == one() {
        true => Long::ZERO.value(),
        false => arc_tangent_of((one() - x).sqrt(), (one() + x).sqrt()).scaled(1),
    }
}

fn small_exponential_less_one(r: Pair) -> Long {
    let x = r.high;
    if x.is_zero() {
        return x + r.low;
    }
    let (mut term, mut total, mut index) = (x, Long::ZERO.value(), 1);
    let floor = x.exponent() - LAST_TERM;
    while !term.is_zero() && term.exponent() > floor {
        index += 1;
        term = term * x / Long::whole(index);
        total = total + term;
    }
    x + (total + r.low * (one() + x + total))
}

fn exponential_parts(x: Pair) -> (Long, i32) {
    let ln2 = Long::fixed(LN_2.0, LN_2.1[0]);
    let count = nearest_even(x.high / ln2);
    let rest = without_multiple(x.high, count, LN_2);
    let rest = Pair {
        low: rest.low + x.low,
        ..rest
    };
    (small_exponential_less_one(rest), to_integer(count) as i32)
}

fn overflows(x: Long) -> Option<Long> {
    let limit = Long::whole(i64::from(LARGEST_EXPONENT));
    match () {
        () if x.is_nan() => Some(x),
        () if x > limit => Some(Long::INFINITY.value()),
        () if x < -limit => Some(Long::ZERO.value()),
        () => None,
    }
}

fn exponential_of(x: Pair) -> Long {
    if let Some(known) = overflows(x.high) {
        return known;
    }
    let (less_one, power) = exponential_parts(x);
    (one() + less_one).scaled(power)
}

fn alone(x: Long) -> Pair {
    Pair {
        high: x,
        low: Long::ZERO.value(),
    }
}

fn half_exponential(x: Long) -> Long {
    if let Some(known) = overflows(x) {
        return known;
    }
    let (less_one, power) = exponential_parts(alone(x));
    (one() + less_one).scaled(power - 1)
}

pub fn exponential(x: Long) -> Long {
    exponential_of(alone(x))
}

pub fn exponential_less_one(x: Long) -> Long {
    if let Some(known) = overflows(x) {
        return if known.is_zero() { -one() } else { known };
    }
    if x.is_zero() {
        return x;
    }
    let (less_one, power) = exponential_parts(alone(x));
    match power {
        0 => less_one,
        _ if power > MANTISSA_BITS as i32 + 1 => (one() + less_one).scaled(power),
        _ => less_one.scaled(power) + (one().scaled(power) - one()),
    }
}

fn shared_among(x: Pair, count: i64) -> Pair {
    let count = Long::whole(count);
    let high = x.high / count;
    let used = product(high, count);
    sum(high, ((x.high - used.high) - used.low + x.low) / count)
}

fn precise_exponential_less_one(x: Long) -> Pair {
    let (mut term, mut total, mut index) = (alone(x), alone(x), 1);
    let floor = x.exponent() - LAST_TERM - EXTRA_BITS;
    while !term.high.is_zero() && term.high.exponent() > floor {
        index += 1;
        let grown = product(term.high, x);
        let grown = Pair {
            low: grown.low + term.low * x,
            ..grown
        };
        term = shared_among(grown, index);
        let added = sum(total.high, term.high);
        total = sum(added.high, added.low + total.low + term.low);
    }
    total
}

fn logarithm_parts(x: Long, precise: bool) -> (Pair, i32) {
    let mut power = x.exponent();
    let mut mantissa = x.scaled(-power);
    if mantissa.to_f64() > core::f64::consts::SQRT_2 {
        mantissa = mantissa.scaled(-1);
        power += 1;
    }
    let less_one = mantissa - one();
    if less_one.is_zero() {
        return (alone(less_one), power);
    }
    let guess = Long::from(hxmath::log1p(less_one.to_f64()));
    let reached = match precise {
        true => precise_exponential_less_one(guess),
        false => alone(exponential_less_one(guess)),
    };
    let missing = (less_one - reached.high) - reached.low;
    let error = missing.scaled(1) / (two() + less_one + reached.high);
    (
        Pair {
            high: guess,
            low: error,
        },
        power,
    )
}

fn known_logarithm(x: Long) -> Option<Long> {
    match () {
        () if x.is_nan() => Some(x),
        () if x.is_zero() => Some(Long::INFINITY.with_sign(true)),
        () if x.is_negative() => Some(Long::nan()),
        () if x.is_infinite() => Some(x),
        () => None,
    }
}

fn logarithm_pair(x: Long, precise: bool) -> Pair {
    let (rest, power) = logarithm_parts(x, precise);
    let count = Long::whole(power.into());
    let lead = sum(count * piece(LN_2, 0), rest.high);
    let mut low = lead.low + rest.low;
    for index in 1..PIECES {
        low = low + count * piece(LN_2, index);
    }
    sum(lead.high, low)
}

pub fn logarithm(x: Long) -> Long {
    known_logarithm(x).unwrap_or_else(|| {
        let answer = logarithm_pair(x, false);
        answer.high + answer.low
    })
}

pub fn binary_logarithm(x: Long) -> Long {
    known_logarithm(x).unwrap_or_else(|| {
        let (rest, power) = logarithm_parts(x, false);
        let ln2 = Long::fixed(LN_2.0, LN_2.1[0]);
        Long::whole(power.into()) + (rest.high + rest.low) / ln2
    })
}

pub fn decimal_logarithm(x: Long) -> Long {
    known_logarithm(x).unwrap_or_else(|| {
        let near = nearest_even(Long::from(hxmath::log10(x.to_f64())));
        let whole = to_integer(near);
        if (0..=27).contains(&whole) && power_of_whole(Long::whole(10), whole) == x {
            return near;
        }
        logarithm(x) / Long::fixed(LN_10.0, LN_10.1)
    })
}

pub fn logarithm_of_one_and(x: Long) -> Long {
    if x.is_nan() || x.is_zero() || (x.is_infinite() && !x.is_negative()) {
        return x;
    }
    if x.abs() > Long::from(0.25) {
        return logarithm(one() + x);
    }
    let guess = Long::from(hxmath::log1p(x.to_f64()));
    let reached = exponential_less_one(guess);
    guess + (x - reached).scaled(1) / (two() + x + reached)
}

fn power_of_whole(mut base: Long, exponent: i64) -> Long {
    let mut left = exponent.unsigned_abs();
    let mut answer = one();
    while left != 0 {
        if left & 1 == 1 {
            answer = answer * base;
        }
        left >>= 1;
        if left != 0 {
            base = base * base;
        }
    }
    answer
}

fn is_whole(x: Long) -> bool {
    x.is_infinite() || trunc(x) == x
}

fn is_odd(x: Long) -> bool {
    x.is_ordinary() && is_whole(x) && !is_whole(x.scaled(-1))
}

pub fn power(x: Long, y: Long) -> Long {
    if y.is_zero() || x == one() {
        return one();
    }
    if x.is_nan() || y.is_nan() {
        return x + y;
    }
    let negative = x.is_negative() && is_odd(y);
    if x.is_zero() || x.is_infinite() {
        let vanishes = x.is_zero() != y.is_negative();
        return match vanishes {
            true => Long::ZERO.with_sign(negative),
            false => Long::INFINITY.with_sign(negative),
        };
    }
    let size = x.abs();
    if y.is_infinite() {
        return match (size == one(), (size > one()) != y.is_negative()) {
            (true, _) => one(),
            (_, true) => Long::INFINITY.value(),
            (_, false) => Long::ZERO.value(),
        };
    }
    if x.is_negative() && !is_whole(y) {
        return Long::nan();
    }
    if y.exponent() > 40 && size != one() {
        let grows = (size > one()) != y.is_negative();
        return match grows {
            true => Long::INFINITY.with_sign(negative),
            false => Long::ZERO.with_sign(negative),
        };
    }
    let log = logarithm_pair(size, true);
    let lead = product(y, log.high);
    exponential_of(sum(lead.high, lead.low + y * log.low)).with_sign(negative)
}

pub fn binary_exponential(x: Long) -> Long {
    if x.is_nan() {
        return x;
    }
    let whole = nearest_even(x);
    if x.is_infinite() || whole.abs() > Long::whole(20_000) {
        return match x.is_negative() {
            true => Long::ZERO.value(),
            false => Long::INFINITY.value(),
        };
    }
    let rest = product(x - whole, Long::fixed(LN_2.0, LN_2.1[0]));
    (one() + small_exponential_less_one(rest)).scaled(to_integer(whole) as i32)
}

pub fn decimal_exponential(x: Long) -> Long {
    power(Long::whole(10), x)
}

pub fn hyperbolic_sine(x: Long) -> Long {
    if x.is_zero() || x.is_nan() || x.is_infinite() {
        return x;
    }
    let answer = match x.exponent() {
        ..=5 => {
            let less_one = exponential_less_one(x.abs());
            (less_one + less_one / (less_one + one())).scaled(-1)
        }
        _ => half_exponential(x.abs()),
    };
    answer.with_sign(x.is_negative())
}

pub fn hyperbolic_cosine(x: Long) -> Long {
    if x.is_nan() || x.is_infinite() {
        return x.abs();
    }
    match x.exponent() {
        ..=5 => {
            let e = exponential(x.abs());
            (e + one() / e).scaled(-1)
        }
        _ => half_exponential(x.abs()),
    }
}

pub fn hyperbolic_tangent(x: Long) -> Long {
    if x.is_zero() || x.is_nan() {
        return x;
    }
    if x.is_infinite() || x.exponent() > 6 {
        return one().with_sign(x.is_negative());
    }
    let less_one = exponential_less_one(x.abs().scaled(1));
    (less_one / (less_one + two())).with_sign(x.is_negative())
}

pub fn area_sine(x: Long) -> Long {
    if !x.is_ordinary() {
        return x;
    }
    let size = x.abs();
    let answer = match size.exponent() > MANTISSA_BITS as i32 {
        true => logarithm(size) + Long::fixed(LN_2.0, LN_2.1[0]),
        false => {
            let square = size * size;
            logarithm_of_one_and(size + square / (one() + (square + one()).sqrt()))
        }
    };
    answer.with_sign(x.is_negative())
}

pub fn area_cosine(x: Long) -> Long {
    if x < one() {
        return Long::nan();
    }
    if x.exponent() > MANTISSA_BITS as i32 {
        return logarithm(x) + Long::fixed(LN_2.0, LN_2.1[0]);
    }
    let above = x - one();
    logarithm_of_one_and(above + (above * (x + one())).sqrt())
}

pub fn area_tangent(x: Long) -> Long {
    match x.is_zero() {
        true => x,
        false => {
            let size = x.abs();
            logarithm_of_one_and(size.scaled(1) / (one() - size))
                .scaled(-1)
                .with_sign(x.is_negative())
        }
    }
}

pub fn cube_root(x: Long) -> Long {
    if !x.is_ordinary() {
        return x;
    }
    let power = x.exponent().div_euclid(3);
    let target = x.abs().scaled(-3 * power);
    let mut root = Long::from(hxmath::cbrt(target.to_f64()));
    for _ in 0..2 {
        root = root - (root - target / (root * root)) / Long::whole(3);
    }
    root.scaled(power).with_sign(x.is_negative())
}

pub fn hypotenuse(x: Long, y: Long) -> Long {
    if x.is_infinite() || y.is_infinite() {
        return Long::INFINITY.value();
    }
    if x.is_nan() || y.is_nan() {
        return x + y;
    }
    let (x, y) = (x.abs(), y.abs());
    let (big, small) = if x > y { (x, y) } else { (y, x) };
    if small.is_zero() || big.exponent() - small.exponent() > MANTISSA_BITS as i32 + 1 {
        return big + small;
    }
    let power = big.exponent();
    let (big, small) = (big.scaled(-power), small.scaled(-power));
    (big * big + small * small).sqrt().scaled(power)
}

pub fn fused(a: Long, b: Long, c: Long) -> Long {
    let roomy = |x: Long| x.is_ordinary() && x.exponent().abs() < LARGEST_EXPONENT / 4;
    if !(roomy(a) && roomy(b) && roomy(c)) || c.exponent() < SMALLEST_EXPONENT / 4 {
        return a * b + c;
    }
    let exact = product(a, b);
    let total = sum(exact.high, c);
    total.high + (total.low + exact.low)
}
