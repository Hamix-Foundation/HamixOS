use hxzone::{Rules, parse_posix, parse_tzif};

const KYIV: &[u8] = b"EET-2EEST,M3.5.0/3,M10.5.0/4";
const HOUR: i64 = 3600;
const SPRING_2026: i64 = 1_774_746_000;
const AUTUMN_2026: i64 = 1_792_890_000;

#[test]
fn summer_time_starts_and_ends_on_the_last_sunday() {
    let rules = Rules::Posix(parse_posix(KYIV).unwrap());
    for (utc, hours) in [
        (SPRING_2026 - 1, 2),
        (SPRING_2026, 3),
        (AUTUMN_2026 - 1, 3),
        (AUTUMN_2026, 2),
    ] {
        assert_eq!(rules.local(utc).offset, hours * HOUR, "{utc}");
    }
}

#[test]
fn half_hours_and_the_southern_summer_work() {
    let india = Rules::Posix(parse_posix(b"IST-5:30").unwrap());
    assert_eq!(india.local(0).offset, 5 * HOUR + HOUR / 2);
    let sydney = Rules::Posix(parse_posix(b"AEST-10AEDT,M10.1.0,M4.1.0/3").unwrap());
    assert_eq!(sydney.local(SPRING_2026).offset, 11 * HOUR);
    assert_eq!(sydney.local(SPRING_2026 + 90 * 24 * HOUR).offset, 10 * HOUR);
}

#[test]
fn damaged_rules_are_refused() {
    for text in [&b""[..], b"X", b"EET", b"EET-2EEST,M13.1.0,M1.1.0", b"EET-2EEST,M3.5.0"] {
        assert!(parse_posix(text).is_none());
    }
    assert!(parse_tzif(b"TZif").is_none());
}

#[test]
fn a_file_promising_more_than_it_holds_is_refused() {
    let mut data = [0u8; 64];
    data[..4].copy_from_slice(b"TZif");
    for (at, count) in [(32, i32::MAX), (36, 1), (40, 1)] {
        data[at..at + 4].copy_from_slice(&count.to_be_bytes());
    }
    assert!(parse_tzif(&data).is_none());
}
