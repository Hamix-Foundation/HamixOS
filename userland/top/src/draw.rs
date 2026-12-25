use crate::screen::{Rect, Screen, Style};
use crate::theme::{self, Rgb};

const EIGHTHS: [char; 9] = [' ', '▁', '▂', '▃', '▄', '▅', '▆', '▇', '█'];
const FILLED: char = '━';
const EMPTY: char = '─';

pub fn bar(screen: &mut Screen, x: usize, y: usize, width: usize, fraction: f32) {
    let fraction = fraction.clamp(0.0, 1.0);
    let filled = (fraction * width as f32).round() as usize;
    let colour = theme::level(fraction);
    for i in 0..width {
        let (ch, style) = match i < filled {
            true => (FILLED, Style::fg(colour).bold()),
            false => (EMPTY, Style::fg(theme::TRACK)),
        };
        screen.put(x + i, y, ch, style);
    }
}

pub fn spark(screen: &mut Screen, area: Rect, history: &[f32], colour: Option<Rgb>) {
    let samples = history.iter().rev().take(area.width);
    for (offset, &value) in samples.enumerate() {
        let value = value.clamp(0.0, 1.0);
        let x = area.right() - 1 - offset;
        let mut eighths = (value * (area.height * 8) as f32).round() as usize;
        if value > 0.0 && eighths == 0 {
            eighths = 1;
        }
        let style = Style::fg(colour.unwrap_or_else(|| theme::level(value)));
        for row in 0..area.height {
            let level = eighths.saturating_sub(row * 8).min(8);
            let ch = match (level, row) {
                (0, 0) => '_',
                (0, _) => continue,
                (l, _) => EIGHTHS[l],
            };
            let style = if level == 0 { Style::fg(theme::TRACK) } else { style };
            screen.put(x, area.bottom() - 1 - row, ch, style);
        }
    }
}

pub fn bytes(value: u64) -> String {
    const UNITS: [&str; 5] = ["B", "K", "M", "G", "T"];
    let mut amount = value as f64;
    let mut unit = 0;
    while amount >= 1024.0 && unit < UNITS.len() - 1 {
        amount /= 1024.0;
        unit += 1;
    }
    match (unit, amount < 10.0) {
        (0, _) => format!("{value}B"),
        (_, true) => format!("{amount:.1}{}", UNITS[unit]),
        (_, false) => format!("{amount:.0}{}", UNITS[unit]),
    }
}

pub fn duration(ms: u64) -> String {
    let seconds = ms / 1000;
    let (days, hours, minutes, rest) = (seconds / 86_400, seconds / 3600 % 24, seconds / 60 % 60, seconds % 60);
    match days {
        0 => format!("{hours:02}:{minutes:02}:{rest:02}"),
        d => format!("{d}d {hours:02}:{minutes:02}"),
    }
}
