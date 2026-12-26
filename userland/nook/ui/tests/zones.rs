use nook_ui::zones::{ZONES, Zone};

const JANUARY_2027: i64 = 1_800_000_000;
const JULY_2026: i64 = 1_784_000_000;

fn told_hours(zone: &Zone) -> f64 {
    let number = zone.hint.split(',').next().unwrap().trim_start_matches("UTC");
    match number.split_once(':') {
        Some((hours, minutes)) => hours.parse::<f64>().unwrap() + minutes.parse::<f64>().unwrap() / 60.0,
        None => number.parse().unwrap_or(0.0),
    }
}

#[test]
fn every_zone_keeps_its_told_offset() {
    for zone in &ZONES {
        let (winter, summer) = (zone.offset(JANUARY_2027), zone.offset(JULY_2026));
        assert_eq!(winter.min(summer) as f64 / 3600.0, told_hours(zone), "{}", zone.id);
        assert_eq!(winter != summer, zone.hint.contains("summer"), "{}", zone.id);
        assert!(Zone::named(zone.id).is_some_and(|found| found.title == zone.title));
    }
}
