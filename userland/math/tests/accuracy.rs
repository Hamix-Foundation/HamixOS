unsafe extern "C" {
    #[link_name = "asinh"]
    fn glibc_asinh(x: f64) -> f64;
    #[link_name = "acosh"]
    fn glibc_acosh(x: f64) -> f64;
    #[link_name = "atanh"]
    fn glibc_atanh(x: f64) -> f64;
}

fn reference_asinh(x: f64) -> f64 {
    unsafe { glibc_asinh(x) }
}

fn reference_acosh(x: f64) -> f64 {
    unsafe { glibc_acosh(x) }
}

fn reference_atanh(x: f64) -> f64 {
    unsafe { glibc_atanh(x) }
}

struct Sequence(u64);

impl Sequence {
    fn next(&mut self) -> u64 {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 7;
        self.0 ^= self.0 << 17;
        self.0
    }

    fn uniform(&mut self, low: f64, high: f64) -> f64 {
        low + (high - low) * ((self.next() >> 11) as f64 / (1u64 << 53) as f64)
    }

    fn any_finite(&mut self) -> f64 {
        loop {
            let x = f64::from_bits(self.next());
            if x.is_finite() {
                return x;
            }
        }
    }
}

const SAMPLES: usize = 200_000;

fn ulps(a: f64, b: f64) -> u64 {
    if a.is_nan() && b.is_nan() {
        return 0;
    }
    if a == b {
        return if a.to_bits() == b.to_bits() { 0 } else { u64::MAX };
    }
    if a.is_nan() || b.is_nan() || a.is_infinite() || b.is_infinite() || (a < 0.0) != (b < 0.0) {
        return u64::MAX;
    }
    a.to_bits().abs_diff(b.to_bits())
}

fn check1(name: &str, ours: fn(f64) -> f64, reference: fn(f64) -> f64, inputs: &[f64], limit: u64) {
    let mut worst = (0, 0.0);
    for &x in inputs {
        let e = ulps(ours(x), reference(x));
        if e > worst.0 {
            worst = (e, x);
        }
    }
    assert!(
        worst.0 <= limit,
        "{name}({:e}) = {:e}, expected {:e} ({} ulp)",
        worst.1,
        ours(worst.1),
        reference(worst.1),
        worst.0
    );
}

fn check2(name: &str, ours: fn(f64, f64) -> f64, reference: fn(f64, f64) -> f64, inputs: &[(f64, f64)], limit: u64) {
    let mut worst = (0, (0.0, 0.0));
    for &(x, y) in inputs {
        let e = ulps(ours(x, y), reference(x, y));
        if e > worst.0 {
            worst = (e, (x, y));
        }
    }
    let (x, y) = worst.1;
    assert!(
        worst.0 <= limit,
        "{name}({x:e}, {y:e}) = {:e}, expected {:e} ({} ulp)",
        ours(x, y),
        reference(x, y),
        worst.0
    );
}

const SPECIAL: [f64; 18] = [
    0.0,
    -0.0,
    1.0,
    -1.0,
    0.5,
    -0.5,
    2.0,
    f64::INFINITY,
    f64::NEG_INFINITY,
    f64::NAN,
    f64::MIN_POSITIVE,
    5e-324,
    -5e-324,
    f64::MAX,
    f64::MIN,
    core::f64::consts::PI,
    core::f64::consts::FRAC_PI_2,
    1e-300,
];

fn inputs(low: f64, high: f64) -> Vec<f64> {
    let mut s = Sequence(0x9e37_79b9_7f4a_7c15);
    let mut v: Vec<f64> = SPECIAL.to_vec();
    v.extend((0..SAMPLES).map(|_| s.uniform(low, high)));
    v.extend((0..SAMPLES / 4).map(|_| s.any_finite()));
    v
}

fn pairs(low: f64, high: f64, ylow: f64, yhigh: f64) -> Vec<(f64, f64)> {
    let mut s = Sequence(0x2545_f491_4f6c_dd1d);
    let mut v = Vec::new();
    for &a in &SPECIAL {
        for &b in &SPECIAL {
            v.push((a, b));
        }
    }
    v.extend((0..SAMPLES).map(|_| (s.uniform(low, high), s.uniform(ylow, yhigh))));
    v.extend((0..SAMPLES / 4).map(|_| (s.any_finite(), s.any_finite())));
    v
}

#[test]
fn rounding() {
    let v = inputs(-1e6, 1e6);
    check1("floor", hxmath::floor, f64::floor, &v, 0);
    check1("ceil", hxmath::ceil, f64::ceil, &v, 0);
    check1("trunc", hxmath::trunc, f64::trunc, &v, 0);
    check1("round", hxmath::round, f64::round, &v, 0);
    check1("rint", hxmath::rint, f64::round_ties_even, &v, 0);
    check1("sqrt", hxmath::sqrt, f64::sqrt, &v, 0);
    check1("cbrt", hxmath::cbrt, f64::cbrt, &v, 1);
    let halves: Vec<f64> = (-20..20).map(|i| f64::from(i) + 0.5).collect();
    check1("round halves", hxmath::round, f64::round, &halves, 0);
    check1("rint halves", hxmath::rint, f64::round_ties_even, &halves, 0);
}

#[test]
fn remainders() {
    let v = pairs(-1e3, 1e3, -50.0, 50.0);
    check2("fmod", hxmath::fmod, |x, y| x % y, &v, 0);
    for &(x, y) in &v {
        let r = hxmath::remainder(x, y);
        if x.is_finite() && y != 0.0 && y.is_finite() && !x.is_nan() && !y.is_nan() {
            assert!(r.abs() <= y.abs() / 2.0, "remainder({x}, {y}) = {r}");
        }
    }
    assert_eq!(hxmath::remainder(5.0, 2.0), 1.0);
    assert_eq!(hxmath::remainder(7.0, 2.0), -1.0);
    assert_eq!(hxmath::remainder(-7.0, 2.0), 1.0);
    assert_eq!(hxmath::frexp(8.0), (0.5, 4));
    assert_eq!(hxmath::frexp(5e-324), (0.5, -1073));
    assert_eq!(hxmath::ldexp(0.5, -1073), 5e-324);
    assert_eq!(hxmath::ilogb(5e-324), -1074);
    assert_eq!(hxmath::modf(-3.25), (-0.25, -3.0));
    assert_eq!(hxmath::nextafter(1.0, 2.0), 1.0 + f64::EPSILON);
}

#[test]
fn exponentials() {
    check1("exp", hxmath::exp, f64::exp, &inputs(-745.0, 710.0), 1);
    check1("exp2", hxmath::exp2, f64::exp2, &inputs(-1075.0, 1024.0), 1);
    check1("expm1", hxmath::expm1, f64::exp_m1, &inputs(-40.0, 710.0), 2);
    check1("expm1 small", hxmath::expm1, f64::exp_m1, &inputs(-1.0, 1.0), 2);
}

#[test]
fn logarithms() {
    for (low, high) in [(0.0, 10.0), (0.5, 2.0), (0.0, 1e300)] {
        let v = inputs(low, high);
        check1("log", hxmath::log, f64::ln, &v, 1);
        check1("log2", hxmath::log2, f64::log2, &v, 1);
        check1("log10", hxmath::log10, f64::log10, &v, 2);
    }
    check1("log1p", hxmath::log1p, f64::ln_1p, &inputs(-1.0, 10.0), 1);
    check1("log1p small", hxmath::log1p, f64::ln_1p, &inputs(-1e-5, 1e-5), 1);
}

#[test]
fn trigonometry() {
    for (low, high) in [(-1.0, 1.0), (-100.0, 100.0), (-1e22, 1e22), (1e300, 1.7e308)] {
        let v = inputs(low, high);
        check1("sin", hxmath::sin, f64::sin, &v, 1);
        check1("cos", hxmath::cos, f64::cos, &v, 1);
        check1("tan", hxmath::tan, f64::tan, &v, 2);
    }
    let near: Vec<f64> = (1..2000).map(|k| f64::from(k) * core::f64::consts::FRAC_PI_2).collect();
    check1("sin near k·pi/2", hxmath::sin, f64::sin, &near, 1);
    check1("cos near k·pi/2", hxmath::cos, f64::cos, &near, 1);
    let worst = 6.381_956_970_095_103e297;
    check1("sin hardest", hxmath::sin, f64::sin, &[worst], 1);
}

#[test]
fn inverse_trigonometry() {
    let v = inputs(-1.0, 1.0);
    check1("asin", hxmath::asin, f64::asin, &v, 1);
    check1("acos", hxmath::acos, f64::acos, &v, 1);
    check1("atan", hxmath::atan, f64::atan, &inputs(-100.0, 100.0), 1);
    check2("atan2", hxmath::atan2, f64::atan2, &pairs(-10.0, 10.0, -10.0, 10.0), 2);
}

#[test]
fn hyperbolic() {
    let v = inputs(-30.0, 30.0);
    check1("sinh", hxmath::sinh, f64::sinh, &v, 2);
    check1("cosh", hxmath::cosh, f64::cosh, &v, 2);
    check1("tanh", hxmath::tanh, f64::tanh, &v, 3);
    check1("sinh large", hxmath::sinh, f64::sinh, &inputs(700.0, 711.0), 2);
    check1("asinh", hxmath::asinh, reference_asinh, &inputs(-1e10, 1e10), 2);
    check1("acosh", hxmath::acosh, reference_acosh, &inputs(1.0, 1e10), 2);
    check1("atanh", hxmath::atanh, reference_atanh, &inputs(-1.0, 1.0), 2);
}

#[test]
fn powers() {
    check2("pow", hxmath::pow, f64::powf, &pairs(0.0, 100.0, -100.0, 100.0), 1);
    check2(
        "pow near one",
        hxmath::pow,
        f64::powf,
        &pairs(0.999, 1.001, -1e6, 1e6),
        1,
    );
    check2(
        "pow negative",
        hxmath::pow,
        f64::powf,
        &pairs(-10.0, 0.0, -20.0, 20.0),
        1,
    );
    let integers: Vec<(f64, f64)> = (-30..30)
        .flat_map(|y| [(-2.5, f64::from(y)), (3.0, f64::from(y))])
        .collect();
    check2("pow integers", hxmath::pow, f64::powf, &integers, 1);
    assert_eq!(hxmath::pow(2.0, 0.5).to_bits(), std::f64::consts::SQRT_2.to_bits());
    check2("hypot", hxmath::hypot, f64::hypot, &pairs(-1e10, 1e10, -1e-10, 1e10), 1);
}

#[test]
fn log1p_wide() {
    check1("log1p wide", hxmath::log1p, f64::ln_1p, &inputs(10.0, 1e6), 1);
}

unsafe extern "C" {
    #[link_name = "erf"]
    fn glibc_erf(x: f64) -> f64;
    #[link_name = "erfc"]
    fn glibc_erfc(x: f64) -> f64;
    #[link_name = "tgamma"]
    fn glibc_tgamma(x: f64) -> f64;
    #[link_name = "lgamma"]
    fn glibc_lgamma(x: f64) -> f64;
    #[link_name = "fma"]
    fn glibc_fma(a: f64, b: f64, c: f64) -> f64;
    #[link_name = "fmaf"]
    fn glibc_fmaf(a: f32, b: f32, c: f32) -> f32;
}

fn relative(a: f64, b: f64) -> f64 {
    match (a.is_nan(), b.is_nan()) {
        (true, true) => 0.0,
        (true, false) | (false, true) => f64::INFINITY,
        _ if a == b => 0.0,
        _ if a.is_infinite() || b.is_infinite() => f64::INFINITY,
        _ if b.abs() < f64::MIN_POSITIVE => (a - b).abs() / f64::MIN_POSITIVE,
        _ => ((a - b) / b).abs(),
    }
}

fn check_relative(
    name: &str,
    ours: fn(f64) -> f64,
    reference: unsafe extern "C" fn(f64) -> f64,
    inputs: &[f64],
    limit: f64,
) {
    let mut worst = (0.0, 0.0);
    for &x in inputs {
        let e = relative(ours(x), unsafe { reference(x) });
        if e > worst.0 {
            worst = (e, x);
        }
    }
    let x = worst.1;
    assert!(
        worst.0 <= limit,
        "{name}({x:e}) = {:e}, expected {:e} (relative {:e})",
        ours(x),
        unsafe { reference(x) },
        worst.0
    );
}

#[test]
fn error_function() {
    let values = inputs(-7.0, 7.0);
    check_relative("erf", hxmath::erf, glibc_erf, &values, 1e-14);
    let tail = inputs(-6.0, 27.0);
    check_relative("erfc", hxmath::erfc, glibc_erfc, &tail, 1e-13);
}

#[test]
fn gamma_and_complementary_error_are_close_to_the_last_bit() {
    let mut sequence = Sequence(0x9e37_79b9_7f4a_7c15);
    let mut drawn = |low: f64, high: f64| {
        (0..SAMPLES / 4)
            .map(|_| sequence.uniform(low, high))
            .collect::<Vec<_>>()
    };
    let erfc_inputs = [drawn(-6.0, 1.0), drawn(0.5, 2.0), drawn(1.0, 26.0)].concat();
    let gamma_inputs = [drawn(1e-3, 12.0), drawn(12.0, 171.6), drawn(-170.0, -0.001)].concat();
    let log_gamma_inputs = [drawn(1e-3, 12.0), drawn(12.0, 1e6), drawn(0.7, 2.3)].concat();
    check1("erfc", hxmath::erfc, |x| unsafe { glibc_erfc(x) }, &erfc_inputs, 6);
    check1(
        "tgamma",
        hxmath::tgamma,
        |x| unsafe { glibc_tgamma(x) },
        &gamma_inputs,
        8,
    );
    check1(
        "lgamma",
        hxmath::lgamma,
        |x| unsafe { glibc_lgamma(x) },
        &log_gamma_inputs,
        6,
    );
}

#[test]
fn gamma_function() {
    let values = inputs(-30.0, 171.0);
    check_relative("tgamma", hxmath::tgamma, glibc_tgamma, &values, 1e-12);
    let wide: Vec<f64> = inputs(-100.0, 1e6)
        .into_iter()
        .filter(|x| (x - 1.0).abs() > 0.1 && (x - 2.0).abs() > 0.1)
        .collect();
    check_relative("lgamma", hxmath::lgamma, glibc_lgamma, &wide, 1e-12);
}

#[test]
fn fused_multiply_add() {
    let mut s = Sequence(0x1234_5678_9abc_def1);
    for _ in 0..SAMPLES {
        let (a, b, c) = (s.any_finite(), s.any_finite(), s.any_finite());
        let (x, y, z) = (s.uniform(-4.0, 4.0), s.uniform(-4.0, 4.0), s.uniform(-16.0, 16.0));
        for (p, q, r) in [(a, b, c), (x, y, z), (x, y, -x * y), (a, 1.0, c)] {
            let ours = hxmath::fma(p, q, r);
            let expected = unsafe { glibc_fma(p, q, r) };
            assert!(
                ours.to_bits() == expected.to_bits() || (ours.is_nan() && expected.is_nan()),
                "fma({p:e}, {q:e}, {r:e}) = {ours:e}, expected {expected:e}"
            );
            let (p, q, r) = (p as f32, q as f32, r as f32);
            let ours = hxmath::fmaf(p, q, r);
            let expected = unsafe { glibc_fmaf(p, q, r) };
            assert!(
                ours.to_bits() == expected.to_bits() || (ours.is_nan() && expected.is_nan()),
                "fmaf({p:e}, {q:e}, {r:e}) = {ours:e}, expected {expected:e}"
            );
        }
    }
    for &(p, q, r) in &[
        (5e-324, 0.5, 0.0),
        (1e-310, 1e-10, 5e-324),
        (f64::MAX, 2.0, -f64::MAX),
        (1.0, 1.0, -1.0),
    ] {
        assert_eq!(
            hxmath::fma(p, q, r).to_bits(),
            unsafe { glibc_fma(p, q, r) }.to_bits(),
            "fma({p:e}, {q:e}, {r:e})"
        );
    }
}
