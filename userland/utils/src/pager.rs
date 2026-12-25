use std::io::{self, Write};

use hxposix::fd::{self, Fd};
use hxposix::terminal;

use crate::util::{Status, Tool, describe, inputs, lines, read_all};

const STDIN: Fd = 0;
const STDOUT: Fd = 1;
const STDERR: Fd = 2;
const DEFAULT_ROWS: usize = 24;
const DEFAULT_COLUMNS: usize = 80;
const PROMPT_ROWS: usize = 1;
const CTRL_D: u8 = 0x04;
const CTRL_B: u8 = 0x02;
const CTRL_F: u8 = 0x06;
const ESCAPE: u8 = 0x1b;
const ERASE_LINE: &str = "\r\x1b[K";

enum Command {
    Page,
    Line,
    HalfPage,
    Back,
    Top,
    Bottom,
    Search,
    Quit,
}

fn command(key: u8) -> Option<Command> {
    Some(match key {
        b' ' | b'f' | CTRL_F => Command::Page,
        b'\r' | b'\n' | b'j' => Command::Line,
        b'd' | CTRL_D => Command::HalfPage,
        b'b' | CTRL_B | b'k' => Command::Back,
        b'g' | b'<' => Command::Top,
        b'G' | b'>' => Command::Bottom,
        b'/' => Command::Search,
        b'q' | b'Q' | ESCAPE => Command::Quit,
        _ => return None,
    })
}

fn wrap(text: &[u8], columns: usize) -> Vec<Vec<u8>> {
    let mut rows = Vec::new();
    for line in lines(text) {
        let shown = String::from_utf8_lossy(line);
        let chars: Vec<char> = shown.chars().collect();
        if chars.is_empty() {
            rows.push(Vec::new());
        }
        for piece in chars.chunks(columns.max(1)) {
            rows.push(piece.iter().collect::<String>().into_bytes());
        }
    }
    rows
}

struct Screen {
    input: Fd,
    rows: usize,
    columns: usize,
}

impl Screen {
    fn open() -> Option<(Screen, terminal::Termios)> {
        let input = [STDERR, STDIN].into_iter().find(|&fd| terminal::is_terminal(fd))?;
        let saved = terminal::attributes(input).ok()?;
        terminal::set_attributes_now(input, &terminal::character_mode(&saved)).ok()?;
        let (rows, columns) = terminal::size(STDOUT).map_or((DEFAULT_ROWS, DEFAULT_COLUMNS), |(r, c)| {
            (usize::from(r).max(PROMPT_ROWS + 1), usize::from(c))
        });
        Some((Screen { input, rows, columns }, saved))
    }

    fn key(&self) -> Option<u8> {
        let mut byte = [0u8];
        match fd::read(self.input, &mut byte) {
            Ok(1) => Some(byte[0]),
            _ => None,
        }
    }

    fn line(&self, prompt: &str) -> Option<String> {
        let mut out = io::stdout();
        let _ = write!(out, "{ERASE_LINE}{prompt}");
        let _ = out.flush();
        let mut text = String::new();
        loop {
            match self.key()? {
                b'\r' | b'\n' => return Some(text),
                0x7f | 0x08 => {
                    if text.pop().is_some() {
                        let _ = write!(out, "\x08 \x08");
                    }
                }
                ESCAPE => return None,
                b => {
                    text.push(char::from(b));
                    let _ = write!(out, "{}", char::from(b));
                }
            }
            let _ = out.flush();
        }
    }
}

fn draw(out: &mut impl Write, rows: &[Vec<u8>], from: usize, count: usize) {
    let _ = write!(out, "{ERASE_LINE}");
    for row in rows.iter().skip(from).take(count) {
        let _ = out.write_all(row);
        let _ = out.write_all(b"\n");
    }
}

fn prompt(out: &mut impl Write, name: &str, shown_to: usize, total: usize) {
    let percent = (shown_to * 100).checked_div(total).unwrap_or(100).min(100);
    let _ = write!(out, "\x1b[7m{name} {percent}%\x1b[0m");
    let _ = out.flush();
}

fn page(screen: &Screen, name: &str, text: &[u8]) -> bool {
    let rows = wrap(text, screen.columns);
    let height = screen.rows - PROMPT_ROWS;
    let mut out = io::stdout();
    let mut top = 0;
    draw(&mut out, &rows, top, height);
    let mut bottom = (top + height).min(rows.len());
    while bottom < rows.len() {
        prompt(&mut out, name, bottom, rows.len());
        let Some(key) = screen.key() else {
            return false;
        };
        let last_top = rows.len().saturating_sub(height);
        let (new_top, redraw) = match command(key) {
            Some(Command::Page) => (top + height, false),
            Some(Command::Line) => (top + 1, false),
            Some(Command::HalfPage) => (top + height / 2, false),
            Some(Command::Back) => (top.saturating_sub(height), true),
            Some(Command::Top) => (0, true),
            Some(Command::Bottom) => (last_top, true),
            Some(Command::Search) => {
                let found = screen.line("/").and_then(|pattern| {
                    rows.iter()
                        .enumerate()
                        .skip(top + 1)
                        .find(|(_, r)| r.windows(pattern.len().max(1)).any(|w| w == pattern.as_bytes()))
                        .map(|(i, _)| i)
                });
                (found.unwrap_or(top), true)
            }
            Some(Command::Quit) => {
                let _ = write!(out, "{ERASE_LINE}");
                let _ = out.flush();
                return false;
            }
            None => continue,
        };
        let new_top = new_top.min(last_top);
        match redraw || new_top < top || new_top >= bottom {
            true => draw(&mut out, &rows, new_top, height),
            false => draw(&mut out, &rows, bottom, new_top + height - bottom),
        }
        top = new_top;
        bottom = (top + height).min(rows.len());
    }
    let _ = out.flush();
    true
}

fn copy_through(tool: &mut Tool, files: &[String]) -> Status {
    let mut out = io::stdout().lock();
    for path in files {
        match read_all(path) {
            Ok(data) => {
                let _ = out.write_all(&data);
            }
            Err(e) => tool.fail(path, &e),
        }
    }
    let _ = out.flush();
    tool.status
}

pub fn more(tool: &mut Tool, args: &[String]) -> Status {
    let files = inputs(args);
    if !terminal::is_terminal(STDOUT) {
        return copy_through(tool, &files);
    }
    let Some((screen, saved)) = Screen::open() else {
        return copy_through(tool, &files);
    };
    for path in &files {
        let data = match read_all(path) {
            Ok(d) => d,
            Err(e) => {
                eprintln!("{}: {path}: {}", tool.name, describe(&e));
                tool.status = 1;
                continue;
            }
        };
        let name = match path.as_str() {
            "-" => "(standard input)",
            p => p,
        };
        if !page(&screen, name, &data) {
            break;
        }
    }
    let _ = terminal::set_attributes_now(screen.input, &saved);
    tool.status
}
