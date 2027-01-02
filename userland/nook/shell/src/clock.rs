use alloc::string::String;

use hxproto::time;
use nook_ui::app::config_value;
use nook_ui::zones::{DEFAULT_ZONE, ZONE_KEY, Zone};

const NS_PER_SECOND: i64 = 1_000_000_000;
const MINUTES_PER_DAY: i64 = 1_440;
const NS_PER_MINUTE: i64 = 60 * NS_PER_SECOND;
const WEEKDAYS: [&str; 7] = ["Thu", "Fri", "Sat", "Sun", "Mon", "Tue", "Wed"];
const MONTHS: [&str; 12] = [
    "Jan", "Feb", "Mar", "Apr", "May", "Jun", "Jul", "Aug", "Sep", "Oct", "Nov", "Dec",
];
const UNSET_CLOCK: i64 = 0;

fn date_text(days: i64) -> String {
    const DAYS_PER_ERA: i64 = 146_097;
    const DAYS_FROM_MARCH_0000: i64 = 719_468;
    let of_era = (days + DAYS_FROM_MARCH_0000).rem_euclid(DAYS_PER_ERA);
    let year = (of_era - of_era / 1_460 + of_era / 36_524 - of_era / (DAYS_PER_ERA - 1)) / 365;
    let of_year = of_era - (365 * year + year / 4 - year / 100);
    let from_march = (5 * of_year + 2) / 153;
    let day = of_year - (153 * from_march + 2) / 5 + 1;
    let month = (from_march + 2) % 12;
    let weekday = days.rem_euclid(WEEKDAYS.len() as i64);
    alloc::format!("{} {day} {}", WEEKDAYS[weekday as usize], MONTHS[month as usize])
}

#[derive(Default)]
pub struct Clock {
    shown: Option<i64>,
}

impl Clock {
    fn minute() -> Option<i64> {
        let realtime_at_zero = time::realtime_at_zero().filter(|&zero| zero != UNSET_CLOCK)?;
        let now = realtime_at_zero.saturating_add(hxrt::time::monotonic_ns() as i64);
        let zone = config_value(ZONE_KEY).as_deref().and_then(Zone::named);
        let ahead = zone.unwrap_or(DEFAULT_ZONE).offset(now.div_euclid(NS_PER_SECOND));
        Some((now + ahead * NS_PER_SECOND).div_euclid(NS_PER_MINUTE))
    }

    pub fn forget(&mut self) {
        self.shown = None;
    }

    pub fn changed(&mut self) -> Option<(String, String)> {
        let minute = Self::minute()?;
        if self.shown == Some(minute) {
            return None;
        }
        self.shown = Some(minute);
        let days = minute.div_euclid(MINUTES_PER_DAY);
        let minute = minute.rem_euclid(MINUTES_PER_DAY);
        let (hour, minute) = (minute / 60, minute % 60);
        let time = match config_value("clock").as_deref() {
            Some("12h") => {
                let suffix = if hour < 12 { "AM" } else { "PM" };
                alloc::format!("{}:{minute:02} {suffix}", (hour + 11) % 12 + 1)
            }
            _ => alloc::format!("{hour:02}:{minute:02}"),
        };
        Some((time, date_text(days)))
    }
}
