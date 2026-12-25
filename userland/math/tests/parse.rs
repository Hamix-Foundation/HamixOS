use hxmath::{Parsed, parse};

struct Sequence(u64);

impl Sequence {
    fn next(&mut self) -> u64 {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 7;
        self.0 ^= self.0 << 17;
        self.0
    }
}

fn whole<F: hxmath::Float + PartialEq + core::fmt::Debug>(text: &str) -> F {
    let parsed: Parsed<F> = parse(text.as_bytes()).unwrap();
    assert_eq!(parsed.length, text.len(), "{text}");
    parsed.value
}

#[test]
fn decimal_round_trip() {
    let mut s = Sequence(0x1234_5678_9abc_def1);
    for _ in 0..100_000 {
        let x = f64::from_bits(s.next());
        if !x.is_finite() {
            continue;
        }
        for text in [format!("{x:e}"), format!("{x:.17e}"), format!("{x:?}")] {
            assert_eq!(whole::<f64>(&text).to_bits(), x.to_bits(), "{text}");
        }
        let y = f32::from_bits(s.next() as u32);
        if y.is_finite() {
            assert_eq!(whole::<f32>(&format!("{y:e}")).to_bits(), y.to_bits());
        }
    }
}

fn hex_of(x: f64) -> String {
    let bits = x.to_bits();
    let sign = if bits >> 63 == 1 { "-" } else { "" };
    let field = ((bits >> 52) & 0x7ff) as i32;
    let fraction = bits & ((1 << 52) - 1);
    match field {
        0 => format!("{sign}0x0.{fraction:013x}p-1022"),
        _ => format!("{sign}0x1.{fraction:013x}p{}", field - 1023),
    }
}

#[test]
fn hexadecimal_round_trip() {
    let mut s = Sequence(0xfeed_beef_1234_5678);
    for _ in 0..100_000 {
        let x = f64::from_bits(s.next());
        if x.is_finite() {
            assert_eq!(whole::<f64>(&hex_of(x)).to_bits(), x.to_bits(), "{}", hex_of(x));
        }
    }
}

#[test]
fn hexadecimal_rounding() {
    assert_eq!(whole::<f64>("0x1.00000000000008p0"), 1.0);
    assert_eq!(whole::<f64>("0x1.00000000000018p0"), 1.0 + 2.0 * f64::EPSILON);
    assert_eq!(whole::<f64>("0x1.000000000000080000000001p0"), 1.0 + f64::EPSILON);
    assert_eq!(whole::<f64>("0x1.fffffffffffff8p0"), 2.0);
    assert_eq!(whole::<f64>("0X1P-1074"), 5e-324);
    assert_eq!(whole::<f64>("0x1p-1075"), 0.0);
    assert_eq!(whole::<f64>("0x1.0000001p-1075"), 5e-324);
    assert_eq!(whole::<f64>("0x1.fffffffffffffp1023"), f64::MAX);
    assert_eq!(whole::<f64>("0x1.fffffffffffff8p1023"), f64::INFINITY);
    assert_eq!(whole::<f64>("0x.8p1"), 1.0);
    assert_eq!(whole::<f64>("0x.8"), 0.5);
    assert_eq!(whole::<f64>("0xff.c"), 255.75);
    assert_eq!(whole::<f32>("0x1.000001p0"), 1.0);
    assert_eq!(whole::<f32>("0x1.000003p0"), 1.0 + 2.0 * f32::EPSILON);
    assert_eq!(whole::<f32>("0x1p-149"), f32::from_bits(1));
    let long = format!("0x1{}p-60", "0".repeat(15));
    assert_eq!(whole::<f64>(&long), 1.0);
}

#[test]
fn prefixes_and_special_values() {
    let check = |text: &str, length: usize, value: f64| {
        let parsed: Parsed<f64> = parse(text.as_bytes()).unwrap();
        assert_eq!(parsed.length, length, "{text}");
        assert!(
            parsed.value == value || (parsed.value.is_nan() && value.is_nan()),
            "{text}"
        );
    };
    check("  -12.5e1x", 9, -125.0);
    check("1e", 1, 1.0);
    check("1e+", 1, 1.0);
    check("1.e3", 4, 1000.0);
    check(".5", 2, 0.5);
    check("0x", 1, 0.0);
    check("0xg", 1, 0.0);
    check("0x1p", 3, 1.0);
    check("0x1p+", 3, 1.0);
    check("-InFiNiTy", 9, f64::NEG_INFINITY);
    check("infinit", 3, f64::INFINITY);
    check("nan(abc_1)z", 10, f64::NAN);
    check("nan(abc", 3, f64::NAN);
    check("1e999999999999999", 17, f64::INFINITY);
    assert!(parse::<f64>(b"").is_none());
    assert!(parse::<f64>(b" +.e1").is_none());
    assert!(parse::<f64>(b"-").is_none());
}

#[test]
fn range() {
    let flagged = |text: &str| parse::<f64>(text.as_bytes()).unwrap().out_of_range;
    assert!(flagged("1e309"));
    assert!(flagged("1e-400"));
    assert!(flagged("1e-310"));
    assert!(!flagged("0e-400"));
    assert!(!flagged("2.2250738585072014e-308"));
    assert!(flagged("0x1p1024"));
    assert!(flagged("0x1p-1080"));
    assert!(!flagged("0x0p99999"));
    assert!(!flagged("inf"));
    assert!(parse::<f32>(b"1e39").unwrap().out_of_range);
}
