use crate::config::{Config, Entry};
use crate::key::{ATTR_NORMAL, ATTR_SELECTED, InputKey, SCAN_DOWN, SCAN_END, SCAN_ESC, SCAN_HOME, SCAN_UP};
use crate::platform;
use crate::print;

pub const CMDLINE_MAX: usize = 1024;

const TICK_US: usize = 10_000;
const TICKS_PER_SECOND: u32 = 100;
const FIRST_ENTRY_ROW: usize = 2;
const ENTER: u16 = 0x0d;
const BACKSPACE: u16 = 0x08;

fn help_row(cfg: &Config) -> usize {
    FIRST_ENTRY_ROW + cfg.count + 1
}

fn draw_entries(cfg: &Config, selected: usize) {
    for (i, e) in cfg.entries().iter().enumerate() {
        platform::set_cursor(0, FIRST_ENTRY_ROW + i);
        let marker = if i == selected { '>' } else { ' ' };
        platform::set_attribute(if i == selected { ATTR_SELECTED } else { ATTR_NORMAL });
        print!("{marker} {}. {}", i + 1, e.name);
        platform::set_attribute(ATTR_NORMAL);
        print!("  ");
    }
}

fn draw_countdown(cfg: &Config, seconds: Option<u32>) {
    platform::set_cursor(0, help_row(cfg) + 1);
    match seconds {
        Some(s) => print!("Booting the selected entry in {s} s "),
        None => print!("                                     "),
    }
}

fn draw(cfg: &Config, selected: usize, seconds: Option<u32>) {
    platform::clear_screen();
    platform::show_cursor(false);
    platform::set_cursor(0, 0);
    print!("{}", cfg.title);
    draw_entries(cfg, selected);
    platform::set_cursor(0, help_row(cfg));
    print!("Up/Down or 1-9 select, Enter boots, e edits the command line");
    draw_countdown(cfg, seconds);
}

fn edit(cfg: &Config, entry: &Entry, buf: &mut [u8; CMDLINE_MAX]) -> Option<usize> {
    let mut len = 0;
    for c in entry.cmdline.chars() {
        if len + c.len_utf8() > buf.len() {
            break;
        }
        len += c.encode_utf8(&mut buf[len..]).len();
    }
    let row = help_row(cfg) + 3;
    platform::set_cursor(0, row - 1);
    print!("{} {} (Enter boots, Esc cancels)", entry.kind.keyword(), entry.path);
    platform::show_cursor(true);
    let mut shown = 0;
    loop {
        let text = core::str::from_utf8(&buf[..len]).unwrap_or("");
        platform::set_cursor(0, row);
        print!("> {text}");
        let width = text.chars().count();
        for _ in width..shown {
            print!(" ");
        }
        platform::set_cursor(2 + width, row);
        shown = width;
        let key = wait_key();
        match key.unicode_char {
            ENTER => {
                platform::show_cursor(false);
                return Some(len);
            }
            BACKSPACE => {
                if let Some(c) = text.chars().next_back() {
                    len -= c.len_utf8();
                }
            }
            c @ 0x20..=0x7e if len < buf.len() => {
                buf[len] = c as u8;
                len += 1;
            }
            _ if key.scan_code == SCAN_ESC => {
                platform::show_cursor(false);
                return None;
            }
            _ => {}
        }
    }
}

pub fn wait_key() -> InputKey {
    loop {
        if let Some(k) = platform::read_key() {
            return k;
        }
        platform::stall(TICK_US);
    }
}

pub fn choose<'b>(cfg: &Config<'b>, buf: &'b mut [u8; CMDLINE_MAX], force: bool) -> Entry<'b> {
    let held = platform::read_key().or(force.then_some(InputKey::default()));
    if cfg.timeout == 0 && held.is_none() {
        return cfg.entries()[cfg.default];
    }
    let mut selected = cfg.default;
    let mut ticks = held.is_none().then_some(cfg.timeout * TICKS_PER_SECOND);
    draw(cfg, selected, ticks.map(|t| t / TICKS_PER_SECOND));
    let chosen = loop {
        let Some(key) = platform::read_key() else {
            if let Some(t) = ticks.as_mut() {
                if *t == 0 {
                    break None;
                }
                *t -= 1;
                if *t % TICKS_PER_SECOND == 0 {
                    draw_countdown(cfg, Some(*t / TICKS_PER_SECOND));
                }
            }
            platform::stall(TICK_US);
            continue;
        };
        if ticks.take().is_some() {
            draw_countdown(cfg, None);
        }
        let count = cfg.count;
        match (key.scan_code, key.unicode_char) {
            (SCAN_UP, _) | (_, 0x6b) => selected = (selected + count - 1) % count,
            (SCAN_DOWN, _) | (_, 0x6a) => selected = (selected + 1) % count,
            (SCAN_HOME, _) => selected = 0,
            (SCAN_END, _) => selected = count - 1,
            (_, ENTER) => break None,
            (_, c @ 0x31..=0x39) if usize::from(c - 0x31) < count => selected = usize::from(c - 0x31),
            (_, 0x65) => {
                if let Some(len) = edit(cfg, &cfg.entries()[selected], buf) {
                    break Some(len);
                }
                draw(cfg, selected, None);
            }
            _ => {}
        }
        draw_entries(cfg, selected);
    };
    platform::clear_screen();
    platform::show_cursor(true);
    crate::banner();
    let entry = cfg.entries()[selected];
    let buf: &'b [u8] = buf;
    match chosen {
        Some(len) => Entry {
            cmdline: core::str::from_utf8(&buf[..len]).unwrap_or(""),
            ..entry
        },
        None => entry,
    }
}
