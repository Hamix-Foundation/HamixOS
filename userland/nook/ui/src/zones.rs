use hxzone::{Local, Rules, parse_posix};

pub const ZONE_KEY: &str = "timezone";
pub const DEFAULT_ZONE: &Zone = &ZONES[0];

pub struct Zone {
    pub id: &'static str,
    pub title: &'static str,
    pub hint: &'static str,
    pub rules: &'static str,
}

const fn zone(id: &'static str, title: &'static str, hint: &'static str, rules: &'static str) -> Zone {
    Zone { id, title, hint, rules }
}

pub const ZONES: [Zone; 22] = [
    zone("utc", "UTC", "Universal time", "UTC0"),
    zone("honolulu", "Honolulu", "UTC-10", "HST10"),
    zone(
        "los-angeles",
        "Los Angeles, Vancouver",
        "UTC-8, summer time",
        "PST8PDT,M3.2.0,M11.1.0",
    ),
    zone("denver", "Denver", "UTC-7, summer time", "MST7MDT,M3.2.0,M11.1.0"),
    zone("chicago", "Chicago", "UTC-6, summer time", "CST6CDT,M3.2.0,M11.1.0"),
    zone(
        "new-york",
        "New York, Toronto",
        "UTC-5, summer time",
        "EST5EDT,M3.2.0,M11.1.0",
    ),
    zone("sao-paulo", "São Paulo, Buenos Aires", "UTC-3", "<-03>3"),
    zone(
        "london",
        "London, Dublin, Lisbon",
        "UTC+0, summer time",
        "GMT0BST,M3.5.0/1,M10.5.0",
    ),
    zone(
        "berlin",
        "Warsaw, Berlin, Paris, Rome",
        "UTC+1, summer time",
        "CET-1CEST,M3.5.0,M10.5.0/3",
    ),
    zone(
        "kyiv",
        "Kyiv, Vilnius, Helsinki, Athens",
        "UTC+2, summer time",
        "EET-2EEST,M3.5.0/3,M10.5.0/4",
    ),
    zone("johannesburg", "Johannesburg", "UTC+2", "SAST-2"),
    zone("istanbul", "Istanbul, Riyadh, Nairobi", "UTC+3", "<+03>-3"),
    zone("dubai", "Dubai, Tbilisi, Baku", "UTC+4", "<+04>-4"),
    zone("tashkent", "Tashkent, Karachi, Astana", "UTC+5", "<+05>-5"),
    zone("delhi", "Delhi, Mumbai", "UTC+5:30", "IST-5:30"),
    zone("dhaka", "Dhaka", "UTC+6", "<+06>-6"),
    zone("bangkok", "Bangkok, Hanoi, Jakarta", "UTC+7", "<+07>-7"),
    zone("singapore", "Singapore, Shanghai, Taipei, Perth", "UTC+8", "<+08>-8"),
    zone("tokyo", "Tokyo, Seoul", "UTC+9", "<+09>-9"),
    zone("brisbane", "Brisbane", "UTC+10", "AEST-10"),
    zone(
        "sydney",
        "Sydney, Melbourne",
        "UTC+10, summer time",
        "AEST-10AEDT,M10.1.0,M4.1.0/3",
    ),
    zone(
        "auckland",
        "Auckland",
        "UTC+12, summer time",
        "NZST-12NZDT,M9.5.0,M4.1.0/3",
    ),
];

impl Zone {
    pub fn named(id: &str) -> Option<&'static Self> {
        ZONES.iter().find(|zone| zone.id == id)
    }

    pub fn offset(&self, utc: i64) -> i64 {
        let rules = parse_posix(self.rules.as_bytes()).map_or(Rules::Fixed(Local::UTC), Rules::Posix);
        rules.local(utc).offset
    }
}
