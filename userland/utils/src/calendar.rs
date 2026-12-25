use std::time::{SystemTime, UNIX_EPOCH};

use crate::util::{Flags, Status, Tool, civil};

const NAMES: [&str; 12] = [
    "January",
    "February",
    "March",
    "April",
    "May",
    "June",
    "July",
    "August",
    "September",
    "October",
    "November",
    "December",
];
const WEEK: usize = 7;
const ROWS: usize = 6;
const WIDTH: usize = 20;
const LAST_YEAR: i64 = 9999;
const REFORM: Reform = Reform {
    year: 1752,
    month: 9,
    last: 2,
    next: 14,
};
const DAYS: [i64; 12] = [31, 28, 31, 30, 31, 30, 31, 31, 30, 31, 30, 31];

struct Reform {
    year: i64,
    month: usize,
    last: i64,
    next: i64,
}

fn is_julian(year: i64, month: usize) -> bool {
    (year, month) <= (REFORM.year, REFORM.month)
}

fn is_leap(year: i64) -> bool {
    match year > REFORM.year {
        true => year % 4 == 0 && (year % 100 != 0 || year % 400 == 0),
        false => year % 4 == 0,
    }
}

fn length(year: i64, month: usize) -> i64 {
    DAYS[month - 1] + i64::from(month == 2 && is_leap(year))
}

fn weekday_of_first(year: i64, month: usize) -> usize {
    let (y, m) = match month > 2 {
        true => (year, month as i64 - 3),
        false => (year - 1, month as i64 + 9),
    };
    let days = 365 * y + y.div_euclid(4) + (153 * m + 2) / 5;
    let shifted = match is_julian(year, month) {
        true => days + 1,
        false => days - y.div_euclid(100) + y.div_euclid(400) + 3,
    };
    shifted.rem_euclid(WEEK as i64) as usize
}

fn days(year: i64, month: usize) -> impl Iterator<Item = i64> {
    let reformed = (year, month) == (REFORM.year, REFORM.month);
    (1..=length(year, month)).filter(move |day| !reformed || *day <= REFORM.last || *day >= REFORM.next)
}

fn rows(year: i64, month: usize, monday: bool) -> Vec<String> {
    let first = (weekday_of_first(year, month) + if monday { WEEK - 1 } else { 0 }) % WEEK;
    let mut rows = vec![String::new(); ROWS];
    let blanks = (0..first).map(|_| "  ".to_string());
    for (at, cell) in blanks
        .chain(days(year, month).map(|day| format!("{day:2}")))
        .enumerate()
    {
        let row = &mut rows[at / WEEK];
        if at % WEEK != 0 {
            row.push(' ');
        }
        row.push_str(&cell);
    }
    rows
}

fn heading(monday: bool) -> &'static str {
    match monday {
        true => "Mo Tu We Th Fr Sa Su",
        false => "Su Mo Tu We Th Fr Sa",
    }
}

fn print_month(year: i64, month: usize, monday: bool) {
    let title = format!("{} {year}", NAMES[month - 1]);
    println!("{}", format!("{title:^WIDTH$}").trim_end());
    println!("{}", heading(monday));
    rows(year, month, monday).iter().for_each(|row| println!("{row}"));
}

fn print_year(year: i64, monday: bool) {
    const ACROSS: usize = 3;
    const GAP: &str = "  ";
    let whole = WIDTH * ACROSS + GAP.len() * (ACROSS - 1);
    println!("{}\n", format!("{year:^whole$}").trim_end());
    for quarter in (1..=NAMES.len()).step_by(ACROSS) {
        let months: Vec<usize> = (quarter..quarter + ACROSS).collect();
        let line = |cells: Vec<String>| println!("{}", cells.join(GAP).trim_end());
        line(months.iter().map(|m| format!("{:^WIDTH$}", NAMES[m - 1])).collect());
        line(months.iter().map(|_| heading(monday).to_string()).collect());
        let blocks: Vec<Vec<String>> = months.iter().map(|&m| rows(year, m, monday)).collect();
        for row in 0..ROWS {
            line(blocks.iter().map(|block| format!("{:WIDTH$}", block[row])).collect());
        }
    }
}

fn today() -> (i64, usize) {
    let seconds = SystemTime::now().duration_since(UNIX_EPOCH).map_or(0, |d| d.as_secs());
    let (year, month, ..) = civil(i64::try_from(seconds).unwrap_or(i64::MAX));
    (year, month as usize)
}

fn month_number(text: &str) -> Option<usize> {
    let named = || {
        let wanted = text.to_ascii_lowercase();
        let matches = |name: &&str| wanted.len() >= 3 && name.to_ascii_lowercase().starts_with(&wanted);
        NAMES.iter().position(matches).map(|at| at + 1)
    };
    text.parse()
        .ok()
        .or_else(named)
        .filter(|m| (1..=NAMES.len()).contains(m))
}

pub fn cal(tool: &mut Tool, args: &[String]) -> Status {
    let flags = match Flags::parse(args, "my") {
        Ok(flags) if flags.operands.len() <= 2 => flags,
        _ => return tool.usage("[-my] [[month] year]"),
    };
    let monday = flags.has('m');
    let (this_year, this_month) = today();
    let year_of = |text: &String| text.parse::<i64>().ok().filter(|y| (1..=LAST_YEAR).contains(y));
    let wanted = match flags.operands.as_slice() {
        [] if flags.has('y') => Some((this_year, None)),
        [] => Some((this_year, Some(this_month))),
        [year] => year_of(year).map(|year| (year, None)),
        [month, year, ..] => year_of(year)
            .zip(month_number(month))
            .map(|(year, month)| (year, Some(month))),
    };
    match wanted {
        Some((year, Some(month))) => print_month(year, month, monday),
        Some((year, None)) => print_year(year, monday),
        None => tool.warn("year must be 1-9999 and month 1-12"),
    }
    tool.status
}
