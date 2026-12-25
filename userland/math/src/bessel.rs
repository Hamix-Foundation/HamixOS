use core::f64::consts::{EULER_GAMMA, FRAC_2_PI, PI};

use crate::{cos, fabs, log, sin, sqrt};

const DISTANT: f64 = 25.0;
const TERMS: usize = 96;
const HUGE: f64 = 1e250;

struct Orders {
    values: [f64; TERMS],
}

impl Orders {
    fn at(x: f64) -> Self {
        let mut values = [0.0; TERMS];
        let (mut above, mut here) = (0.0, 1e-300);
        let mut total = 0.0;
        for order in (0..TERMS).rev() {
            values[order] = here;
            if order % 2 == 0 {
                total += if order == 0 { here } else { 2.0 * here };
            }
            let below = 2.0 * order as f64 / x * here - above;
            above = here;
            here = below;
            if fabs(here) > HUGE {
                values.iter_mut().for_each(|v| *v /= HUGE);
                above /= HUGE;
                here /= HUGE;
                total /= HUGE;
            }
        }
        values.iter_mut().for_each(|v| *v /= total);
        Self { values }
    }

    fn slope(&self, order: usize) -> f64 {
        let above = self.values.get(order + 1).copied().unwrap_or(0.0);
        (self.values[order - 1] - above) / 2.0
    }

    fn second_kind(&self, x: f64) -> [f64; 2] {
        let lead = log(x / 2.0) + EULER_GAMMA;
        let (mut zeroth, mut slope) = (0.0, 0.0);
        for k in (1..TERMS / 2).rev() {
            let share = if k % 2 == 0 { 1.0 } else { -1.0 } / k as f64;
            zeroth += share * self.values[2 * k];
            slope += share * self.slope(2 * k);
        }
        let [j0, j1] = [self.values[0], self.values[1]];
        [
            FRAC_2_PI * (lead * j0 - 2.0 * zeroth),
            -FRAC_2_PI * (j0 / x - lead * j1 - 2.0 * slope),
        ]
    }
}

struct Waves {
    first: f64,
    second: f64,
}

fn distant(order: f64, x: f64) -> Waves {
    let square = 4.0 * order * order;
    let (mut even, mut odd, mut term) = (1.0, 0.0, 1.0);
    for k in 1..60 {
        let step = 2.0 * f64::from(k) - 1.0;
        let next = term * (square - step * step) / (f64::from(k) * 8.0 * x);
        if fabs(next) >= fabs(term) || fabs(next) < f64::EPSILON / 8.0 {
            break;
        }
        term = next;
        match k % 4 {
            0 => even += term,
            1 => odd += term,
            2 => even -= term,
            _ => odd -= term,
        }
    }
    let (s, c) = (sin(x), cos(x));
    let half = core::f64::consts::FRAC_1_SQRT_2;
    let (sine, cosine) = match order == 0.0 {
        true => ((s - c) * half, (c + s) * half),
        false => ((-s - c) * half, (s - c) * half),
    };
    let size = sqrt(FRAC_2_PI / x);
    Waves {
        first: size * (even * cosine - odd * sine),
        second: size * (even * sine + odd * cosine),
    }
}

fn of_first_kind(x: f64) -> [f64; 2] {
    if x == 0.0 {
        return [1.0, 0.0];
    }
    if x.is_infinite() {
        return [0.0, 0.0];
    }
    match x < DISTANT {
        true => {
            let orders = Orders::at(x);
            [orders.values[0], orders.values[1]]
        }
        false => [distant(0.0, x).first, distant(1.0, x).first],
    }
}

fn of_second_kind(x: f64) -> [f64; 2] {
    if x == 0.0 {
        return [f64::NEG_INFINITY; 2];
    }
    if x.is_infinite() {
        return [0.0, 0.0];
    }
    match x < DISTANT {
        true => Orders::at(x).second_kind(x),
        false => [distant(0.0, x).second, distant(1.0, x).second],
    }
}

pub fn j0(x: f64) -> f64 {
    match x.is_nan() {
        true => x,
        false => of_first_kind(fabs(x))[0],
    }
}

pub fn j1(x: f64) -> f64 {
    match () {
        () if x.is_nan() => x,
        () if x < 0.0 => -of_first_kind(-x)[1],
        () => of_first_kind(x)[1],
    }
}

fn high_order(order: u32, x: f64) -> f64 {
    let start = order + 40 + sqrt(40.0 * f64::from(order)) as u32;
    let start = start + start % 2;
    let (mut above, mut here, mut total, mut wanted) = (0.0, 1e-300, 0.0, 0.0);
    for k in (0..=start).rev() {
        if k == order {
            wanted = here;
        }
        if k % 2 == 0 {
            total += if k == 0 { here } else { 2.0 * here };
        }
        let below = 2.0 * f64::from(k) / x * here - above;
        above = here;
        here = below;
        if fabs(here) > HUGE {
            above /= HUGE;
            here /= HUGE;
            total /= HUGE;
            wanted /= HUGE;
        }
    }
    wanted / total
}

fn climbed(order: u32, x: f64, [mut below, mut here]: [f64; 2]) -> f64 {
    for k in 1..order {
        let above = 2.0 * f64::from(k) / x * here - below;
        below = here;
        here = above;
        if here.is_infinite() {
            break;
        }
    }
    here
}

fn sign_of(order: i32, x: f64) -> f64 {
    let odd = order % 2 != 0;
    match odd && (order < 0) != (x < 0.0) {
        true => -1.0,
        false => 1.0,
    }
}

pub fn jn(order: i32, x: f64) -> f64 {
    if x.is_nan() {
        return x;
    }
    let (size, n) = (fabs(x), order.unsigned_abs());
    let value = match n {
        0 => return j0(x),
        _ if size == 0.0 || size.is_infinite() => 0.0,
        1 => of_first_kind(size)[1],
        _ if f64::from(n) > size => high_order(n, size),
        _ => climbed(n, size, of_first_kind(size)),
    };
    sign_of(order, x) * value
}

pub fn y0(x: f64) -> f64 {
    match x.is_nan() || x < 0.0 {
        true => f64::NAN,
        false => of_second_kind(x)[0],
    }
}

pub fn y1(x: f64) -> f64 {
    match () {
        () if x.is_nan() || x < 0.0 => f64::NAN,
        () if x < f64::MIN_POSITIVE * PI => f64::NEG_INFINITY,
        () => of_second_kind(x)[1],
    }
}

pub fn yn(order: i32, x: f64) -> f64 {
    if x.is_nan() || x < 0.0 {
        return f64::NAN;
    }
    let n = order.unsigned_abs();
    let sign = if order < 0 && n % 2 == 1 { -1.0 } else { 1.0 };
    let value = match n {
        0 => y0(x),
        1 => y1(x),
        _ if x == 0.0 => f64::NEG_INFINITY,
        _ => climbed(n, x, of_second_kind(x)),
    };
    sign * value
}
