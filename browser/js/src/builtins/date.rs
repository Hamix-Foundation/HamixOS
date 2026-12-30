use std::time::{SystemTime, UNIX_EPOCH};

use super::Methods;
use crate::heap::Kind;
use crate::value::Value;
use crate::vm::{Call, Host, Outcome, Vm};

const DAY: f64 = 86_400_000.0;
const MAX_TIME: f64 = 8.64e15;
const MONTHS: [&str; 12] = [
    "Jan", "Feb", "Mar", "Apr", "May", "Jun", "Jul", "Aug", "Sep", "Oct", "Nov", "Dec",
];
const DAYS: [&str; 7] = ["Sun", "Mon", "Tue", "Wed", "Thu", "Fri", "Sat"];

#[derive(Clone, Copy, Default)]
struct Parts {
    year: f64,
    month: f64,
    day: f64,
    hour: f64,
    minute: f64,
    second: f64,
    milli: f64,
}

fn now() -> f64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0.0, |d| d.as_millis() as f64)
}

fn days_from(year: i64, month: i64, day: i64) -> i64 {
    let year = if month <= 2 { year - 1 } else { year };
    let era = year.div_euclid(400);
    let of_era = year.rem_euclid(400);
    let of_year = (153 * ((month + 9) % 12) + 2) / 5 + day - 1;
    era * 146_097 + of_era * 365 + of_era / 4 - of_era / 100 + of_year - 719_468
}

fn split(time: f64) -> Parts {
    let days = (time / DAY).floor();
    let rest = time - days * DAY;
    let shifted = days as i64 + 719_468;
    let era = shifted.div_euclid(146_097);
    let of_era = shifted.rem_euclid(146_097);
    let years = (of_era - of_era / 1460 + of_era / 36_524 - of_era / 146_096) / 365;
    let of_year = of_era - (365 * years + years / 4 - years / 100);
    let index = (5 * of_year + 2) / 153;
    let month = if index < 10 { index + 3 } else { index - 9 };
    Parts {
        year: (years + era * 400 + i64::from(month <= 2)) as f64,
        month: (month - 1) as f64,
        day: (of_year - (153 * index + 2) / 5 + 1) as f64,
        hour: (rest / 3_600_000.0).floor(),
        minute: (rest / 60_000.0).floor() % 60.0,
        second: (rest / 1000.0).floor() % 60.0,
        milli: rest % 1000.0,
    }
}

fn joined(parts: &Parts) -> f64 {
    let all = [
        parts.year,
        parts.month,
        parts.day,
        parts.hour,
        parts.minute,
        parts.second,
        parts.milli,
    ];
    if all.iter().any(|p| !p.is_finite() || p.abs() > 1e14) || parts.year.abs() > 400_000.0 {
        return f64::NAN;
    }
    let [year, month, day, hour, minute, second, milli] = all.map(f64::trunc);
    let year = year + (month / 12.0).floor();
    let days = days_from(year as i64, month.rem_euclid(12.0) as i64 + 1, 1) as f64 + day - 1.0;
    let time = days * DAY + hour * 3_600_000.0 + minute * 60_000.0 + second * 1000.0 + milli;
    if time.abs() > MAX_TIME { f64::NAN } else { time }
}

fn parse_iso(text: &str) -> Option<f64> {
    let (sign, body) = match text.as_bytes().first()? {
        b'+' => (1.0, &text[1..]),
        b'-' => (-1.0, &text[1..]),
        _ => (1.0, text),
    };
    let (date, time) = body.split_once(['T', ' ', 't']).unwrap_or((body, ""));
    let mut fields = date.splitn(3, '-');
    let year = fields.next()?;
    if year.len() < 4 || !year.bytes().all(|b| b.is_ascii_digit()) {
        return None;
    }
    let mut parts = Parts {
        year: sign * year.parse::<f64>().ok()?,
        day: 1.0,
        ..Parts::default()
    };
    if let Some(month) = fields.next() {
        parts.month = month.parse::<f64>().ok().filter(|m| (1.0..=12.0).contains(m))? - 1.0;
    }
    if let Some(day) = fields.next() {
        parts.day = day.parse::<f64>().ok().filter(|d| (1.0..=31.0).contains(d))?;
    }
    let mut offset = 0.0;
    let clock_end = time.find(['Z', 'z', '+', '-']).unwrap_or(time.len());
    let (clock, zone) = time.split_at(clock_end);
    if zone.len() > 1 {
        let digits: String = zone[1..].chars().filter(char::is_ascii_digit).collect();
        let hours: f64 = digits.get(..2)?.parse().ok()?;
        let minutes: f64 = digits.get(2..4).map_or(Some(0.0), |m| m.parse().ok())?;
        offset = (hours * 60.0 + minutes) * if zone.starts_with('-') { -60_000.0 } else { 60_000.0 };
    }
    if !clock.is_empty() {
        let mut fields = clock.trim().split(':');
        parts.hour = fields.next()?.parse().ok()?;
        parts.minute = fields.next()?.parse().ok()?;
        let seconds: f64 = fields.next().map_or(Some(0.0), |s| s.parse().ok())?;
        parts.second = seconds.trunc();
        parts.milli = (seconds.fract() * 1000.0).round();
    }
    Some(joined(&parts) - offset)
}

fn parse_words(text: &str) -> Option<f64> {
    let mut parts = Parts {
        day: f64::NAN,
        month: f64::NAN,
        year: f64::NAN,
        ..Parts::default()
    };
    let mut offset = 0.0;
    let mut is_afternoon = None;
    for word in text.split([' ', ',', '(', ')']).filter(|w| !w.is_empty()) {
        let head = word.get(..3).unwrap_or(word);
        if let Some(month) = MONTHS.iter().position(|m| m.eq_ignore_ascii_case(head)) {
            parts.month = month as f64;
        } else if word.contains(':') {
            let mut fields = word.split(':');
            parts.hour = fields.next()?.parse().ok()?;
            parts.minute = fields.next()?.parse().ok()?;
            parts.second = fields.next().map_or(Some(0.0), |s| s.parse().ok())?;
        } else if word.contains('/') {
            let numbers: Vec<f64> = word.split('/').filter_map(|n| n.parse().ok()).collect();
            let [month, day, year] = numbers[..] else {
                return None;
            };
            (parts.month, parts.day, parts.year) = (month - 1.0, day, year);
        } else if let Ok(number) = word.parse::<f64>()
            && !word.starts_with(['+', '-'])
        {
            if parts.day.is_nan() && number <= 31.0 {
                parts.day = number;
            } else {
                parts.year = number;
            }
        } else if word.eq_ignore_ascii_case("pm") || word.eq_ignore_ascii_case("am") {
            is_afternoon = Some(word.eq_ignore_ascii_case("pm"));
        } else if let Some(at) = word.find(['+', '-']) {
            let digits: String = word[at + 1..].chars().filter(char::is_ascii_digit).collect();
            if digits.len() == 4 {
                let minutes = digits[..2].parse::<f64>().ok()? * 60.0 + digits[2..].parse::<f64>().ok()?;
                offset = minutes
                    * if word[at..].starts_with('-') {
                        -60_000.0
                    } else {
                        60_000.0
                    };
            }
        }
    }
    if let Some(is_afternoon) = is_afternoon {
        parts.hour = parts.hour % 12.0 + if is_afternoon { 12.0 } else { 0.0 };
    }
    if parts.day.is_nan() {
        parts.day = 1.0;
    }
    Some(joined(&parts) - offset).filter(|t| !t.is_nan())
}

fn parse(text: &str) -> f64 {
    let text = text.trim();
    parse_iso(text).or_else(|| parse_words(text)).unwrap_or(f64::NAN)
}

fn weekday(time: f64) -> usize {
    ((time / DAY).floor() + 4.0).rem_euclid(7.0) as usize
}

fn iso(time: f64) -> String {
    let p = split(time);
    let year = match (0.0..=9999.0).contains(&p.year) {
        true => format!("{:04}", p.year),
        false => format!("{}{:06}", if p.year < 0.0 { '-' } else { '+' }, p.year.abs()),
    };
    let month = p.month + 1.0;
    format!(
        "{year}-{month:02}-{:02}T{:02}:{:02}:{:02}.{:03}Z",
        p.day, p.hour, p.minute, p.second, p.milli
    )
}

fn date_text(time: f64) -> String {
    let p = split(time);
    format!(
        "{} {} {:02} {:04}",
        DAYS[weekday(time)],
        MONTHS[p.month as usize],
        p.day,
        p.year
    )
}

fn time_text(time: f64) -> String {
    let p = split(time);
    format!(
        "{:02}:{:02}:{:02} GMT+0000 (Coordinated Universal Time)",
        p.hour, p.minute, p.second
    )
}

fn time_of<H: Host>(vm: &mut Vm<H>, call: &Call) -> Outcome<f64> {
    match vm.kind_of(&call.this) {
        Some(Kind::Date(time)) => Ok(*time),
        _ => vm.type_error("this is not a Date object."),
    }
}

fn shown<H: Host>(vm: &mut Vm<H>, call: &Call, show: fn(f64) -> String) -> Outcome {
    let time = time_of(vm, call)?;
    Ok(if time.is_nan() {
        "Invalid Date".into()
    } else {
        show(time).into()
    })
}

fn parts_from<H: Host>(vm: &mut Vm<H>, host: &mut H, call: &Call) -> Outcome<f64> {
    let mut fields = [0.0, 0.0, 1.0, 0.0, 0.0, 0.0, 0.0];
    for (i, field) in fields.iter_mut().enumerate().take(call.count) {
        *field = vm.number_arg(host, call, i)?;
    }
    let [year, month, day, hour, minute, second, milli] = fields;
    let year = if (0.0..=99.0).contains(&year) {
        year + 1900.0
    } else {
        year
    };
    Ok(joined(&Parts {
        year,
        month,
        day,
        hour,
        minute,
        second,
        milli,
    }))
}

fn change<H: Host>(vm: &mut Vm<H>, host: &mut H, call: &Call, first: usize) -> Outcome {
    let time = time_of(vm, call)?;
    let mut parts = split(if time.is_nan() { 0.0 } else { time });
    let last = if first < 3 { 3 } else { 7 };
    for i in 0..call.count.min(last - first) {
        let value = vm.number_arg(host, call, i)?;
        match first + i {
            0 => parts.year = value,
            1 => parts.month = value,
            2 => parts.day = value,
            3 => parts.hour = value,
            4 => parts.minute = value,
            5 => parts.second = value,
            _ => parts.milli = value,
        }
    }
    let time = if time.is_nan() && first > 0 {
        f64::NAN
    } else {
        joined(&parts)
    };
    put(vm, call, time)
}

fn put<H: Host>(vm: &mut Vm<H>, call: &Call, time: f64) -> Outcome {
    time_of(vm, call)?;
    if let Value::Object(this) = call.this {
        vm.heap.get_mut(this).kind = Kind::Date(time);
    }
    Ok(time.into())
}

pub fn install<H: Host>(vm: &mut Vm<H>) {
    let proto = vm.plain_proto();
    vm.protos.date = Some(proto);
    macro_rules! fields {
        ($($get:literal, $utc:literal => $read:expr),* $(,)?) => {
            $(for name in [$get, $utc] {
                vm.method(proto, name, 0, |vm, _, call| {
                    let time = time_of(vm, &call)?;
                    let read: fn(f64) -> f64 = $read;
                    Ok(if time.is_nan() { time.into() } else { read(time).into() })
                });
            })*
        };
    }
    fields! {
        "getFullYear", "getUTCFullYear" => |t| split(t).year,
        "getMonth", "getUTCMonth" => |t| split(t).month,
        "getDate", "getUTCDate" => |t| split(t).day,
        "getHours", "getUTCHours" => |t| split(t).hour,
        "getMinutes", "getUTCMinutes" => |t| split(t).minute,
        "getSeconds", "getUTCSeconds" => |t| split(t).second,
        "getMilliseconds", "getUTCMilliseconds" => |t| split(t).milli,
        "getDay", "getUTCDay" => |t| weekday(t) as f64,
        "getTime", "valueOf" => |t| t,
        "getTimezoneOffset", "getTimezoneOffset" => |_| 0.0,
    }
    macro_rules! setters {
        ($($set:literal, $utc:literal => $first:literal),* $(,)?) => {
            $(for name in [$set, $utc] {
                vm.method(proto, name, 1, |vm, host, call| change(vm, host, &call, $first));
            })*
        };
    }
    setters! {
        "setFullYear", "setUTCFullYear" => 0,
        "setMonth", "setUTCMonth" => 1,
        "setDate", "setUTCDate" => 2,
        "setHours", "setUTCHours" => 3,
        "setMinutes", "setUTCMinutes" => 4,
        "setSeconds", "setUTCSeconds" => 5,
        "setMilliseconds", "setUTCMilliseconds" => 6,
    }
    let methods: &Methods<H> = &[
        ("setTime", 1, |vm, host, call| {
            let time = vm.number_arg(host, &call, 0)?;
            put(vm, &call, time)
        }),
        ("toISOString", 0, |vm, _, call| {
            let time = time_of(vm, &call)?;
            if time.is_nan() {
                vm.range_error("Invalid time value")
            } else {
                Ok(iso(time).into())
            }
        }),
        ("toJSON", 1, |vm, host, call| {
            let object = Value::Object(vm.to_object(&call.this)?);
            if let Value::Number(time) = vm.to_primitive(host, &object, "number")?
                && !time.is_finite()
            {
                return Ok(Value::Null);
            }
            let to_iso = vm.get_named(host, &object, "toISOString")?;
            vm.call(host, &to_iso, object, &[])
        }),
        ("toString", 0, |vm, _, call| {
            shown(vm, &call, |t| format!("{} {}", date_text(t), time_text(t)))
        }),
        ("toDateString", 0, |vm, _, call| shown(vm, &call, date_text)),
        ("toTimeString", 0, |vm, _, call| shown(vm, &call, time_text)),
        ("toUTCString", 0, |vm, _, call| {
            shown(vm, &call, |t| {
                let p = split(t);
                let (day, month) = (DAYS[weekday(t)], MONTHS[p.month as usize]);
                format!(
                    "{day}, {:02} {month} {:04} {:02}:{:02}:{:02} GMT",
                    p.day, p.year, p.hour, p.minute, p.second
                )
            })
        }),
    ];
    vm.methods(proto, methods);
    vm.symbol_method(
        proto,
        vm.symbols.to_primitive,
        "[Symbol.toPrimitive]",
        |vm, host, call| {
            let is_number = matches!(vm.arg(&call, 0), Value::String(hint) if hint.is("number"));
            let key = if is_number {
                vm.known.value_of
            } else {
                vm.known.to_string
            };
            let method = vm.get(host, &call.this, key)?;
            vm.call(host, &method, call.this, &[])
        },
    );
    let class = vm.class(
        "Date",
        7,
        |vm, host, call| {
            if call.new_target.is_none() {
                let time = now();
                return Ok(format!("{} {}", date_text(time), time_text(time)).into());
            }
            let time = match call.count {
                0 => now(),
                1 => match vm.arg(&call, 0) {
                    value if matches!(vm.kind_of(&value), Some(Kind::Date(_))) => vm.to_number(host, &value)?,
                    value => match vm.to_primitive(host, &value, "default")? {
                        Value::String(text) => parse(&text.to_string()),
                        other => vm.to_number(host, &other)?.trunc(),
                    },
                },
                _ => parts_from(vm, host, &call)?,
            };
            let time = if time.abs() > MAX_TIME { f64::NAN } else { time };
            let proto = vm.proto_from(host, &call, vm.protos.date)?;
            Ok(vm.heap.alloc(proto, Kind::Date(time)).into())
        },
        proto,
    );
    let methods: &Methods<H> = &[
        ("now", 0, |_, _, _| Ok(now().into())),
        ("parse", 1, |vm, host, call| {
            Ok(parse(&vm.text_arg(host, &call, 0)?.to_string()).into())
        }),
        ("UTC", 7, |vm, host, call| Ok(parts_from(vm, host, &call)?.into())),
    ];
    vm.methods(class, methods);
}
