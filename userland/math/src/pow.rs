use crate::bits::{power_of_two, two_product, two_sum};
use crate::exp::expm1_curve;
use crate::round::{fabs, scalbn, trunc};
use crate::table::LOG_TABLE;

const LN2_HI: f64 = f64::from_bits(0x3fe6_2e42_fee0_0000);
const LN2_LO: f64 = f64::from_bits(0x3dea_39ef_3579_3c76);
const INV_LN2: f64 = f64::from_bits(0x3ff7_1547_652b_82fe);
const OVERFLOW: f64 = f64::from_bits(0x4086_2e42_fefa_39ef);
const UNDERFLOW: f64 = -f64::from_bits(0x4087_4910_d52d_3051);
const TABLE_BITS: u32 = 7;
const SERIES: usize = 10;
const DECIDED: f64 = 2048.0;

fn series(r: f64) -> f64 {
    let mut sum = 0.0;
    for k in (3..3 + SERIES).rev() {
        let term = 1.0 / k as f64;
        sum = if k % 2 == 1 { term } else { -term } + r * sum;
    }
    r * r * r * sum
}

pub(crate) fn log_extended(x: f64) -> (f64, f64) {
    let mut bits = x.to_bits();
    let mut k = 0i32;
    if bits >> 52 == 0 {
        bits = (x * power_of_two(54)).to_bits();
        k -= 54;
    }
    k += ((bits >> 52) & 0x7ff) as i32 - 0x3ff;
    let m = f64::from_bits((bits & ((1 << 52) - 1)) | (0x3ffu64 << 52));
    let index = ((bits >> (52 - TABLE_BITS)) & ((1 << TABLE_BITS) - 1)) as usize;
    let (inverse, log_hi, log_lo) = LOG_TABLE[index];
    let (product, error) = two_product(m, inverse);
    let (r_hi, r_lo) = two_sum(product - 1.0, error);
    let (half_hi, half_lo) = two_product(r_hi, r_hi);
    let (half_hi, half_lo) = (0.5 * half_hi, 0.5 * half_lo);
    let kf = f64::from(k);
    let (s1, e1) = two_sum(kf * LN2_HI, log_hi);
    let (s2, e2) = two_sum(s1, r_hi);
    let (s3, e3) = two_sum(s2, -half_hi);
    let small = kf * LN2_LO + log_lo + r_lo - half_lo - r_hi * r_lo + series(r_hi);
    two_sum(s3, e1 + e2 + e3 + small)
}

pub(crate) fn exp_extended(hi: f64, lo: f64) -> f64 {
    if hi > OVERFLOW {
        return f64::INFINITY;
    }
    if hi < UNDERFLOW {
        return 0.0;
    }
    let k = crate::round::rint(hi * INV_LN2);
    let reduced_hi = hi - k * LN2_HI;
    let reduced_lo = k * LN2_LO - lo;
    let curve = expm1_curve(reduced_hi - reduced_lo);
    let (sum, error) = two_sum(1.0, reduced_hi);
    scalbn(sum + (error + (curve - reduced_lo)), k as i32)
}

fn is_integer(y: f64) -> bool {
    y.is_finite() && trunc(y) == y
}

fn is_odd_integer(y: f64) -> bool {
    is_integer(y) && fabs(y) < 9_007_199_254_740_992.0 && (y as i64) & 1 == 1
}

pub fn pow(x: f64, y: f64) -> f64 {
    if y == 0.0 || x == 1.0 {
        return 1.0;
    }
    if x.is_nan() || y.is_nan() {
        return x + y;
    }
    let odd = is_odd_integer(y);
    if x == 0.0 {
        return match (y < 0.0, odd) {
            (true, true) => 1.0 / x,
            (true, false) => f64::INFINITY,
            (false, true) => x,
            (false, false) => 0.0,
        };
    }
    if y.is_infinite() {
        let a = fabs(x);
        return match (a == 1.0, (a > 1.0) == (y > 0.0)) {
            (true, _) => 1.0,
            (false, true) => f64::INFINITY,
            (false, false) => 0.0,
        };
    }
    if x.is_infinite() {
        let magnitude = if y < 0.0 { 0.0 } else { f64::INFINITY };
        return if x < 0.0 && odd { -magnitude } else { magnitude };
    }
    let negative = x < 0.0;
    if negative && !is_integer(y) {
        return f64::NAN;
    }
    if x == -1.0 {
        return if odd { -1.0 } else { 1.0 };
    }
    let (l_hi, l_lo) = log_extended(fabs(x));
    let p = y * l_hi;
    if fabs(p) > DECIDED {
        let magnitude = exp_extended(p, 0.0);
        return if negative && odd { -magnitude } else { magnitude };
    }
    let (p, error) = two_product(y, l_hi);
    let (t_hi, t_lo) = two_sum(p, error + y * l_lo);
    let magnitude = exp_extended(t_hi, t_lo);
    if negative && odd { -magnitude } else { magnitude }
}
