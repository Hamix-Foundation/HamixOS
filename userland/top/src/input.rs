#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Input {
    Char(char),
    Up,
    Down,
    PageUp,
    PageDown,
    Home,
    End,
    Enter,
    Escape,
    Backspace,
    Interrupt,
    Click { x: usize, y: usize },
    Wheel { up: bool },
}

const ESC: u8 = 0x1b;
const CTRL_C: u8 = 0x03;
const DELETE: u8 = 0x7f;
const BACKSPACE: u8 = 0x08;
const WHEEL_UP: usize = 64;
const WHEEL_DOWN: usize = 65;
const LEFT_BUTTON: usize = 0;
const BUTTON_BITS: usize = 0b1100_0011;

fn csi(body: &[u8], last: u8) -> Option<Input> {
    Some(match (body, last) {
        ([], b'A') => Input::Up,
        ([], b'B') => Input::Down,
        ([], b'H') | (b"1" | b"7", b'~') => Input::Home,
        ([], b'F') | (b"4" | b"8", b'~') => Input::End,
        (b"5", b'~') => Input::PageUp,
        (b"6", b'~') => Input::PageDown,
        ([b'<', rest @ ..], b'M') => return mouse(rest),
        _ => return None,
    })
}

fn mouse(body: &[u8]) -> Option<Input> {
    let text = std::str::from_utf8(body).ok()?;
    let mut parts = text.split(';').map(|p| p.parse::<usize>().ok());
    let (code, column, row) = (parts.next()??, parts.next()??, parts.next()??);
    let (x, y) = (column.checked_sub(1)?, row.checked_sub(1)?);
    match code & BUTTON_BITS {
        WHEEL_UP => Some(Input::Wheel { up: true }),
        WHEEL_DOWN => Some(Input::Wheel { up: false }),
        LEFT_BUTTON => Some(Input::Click { x, y }),
        _ => None,
    }
}

fn escape(bytes: &[u8]) -> (Option<Input>, usize) {
    match bytes.get(1) {
        None => (Some(Input::Escape), 1),
        Some(b'[') => {
            let Some(end) = bytes[2..].iter().position(|b| (0x40..=0x7e).contains(b)) else {
                return (None, bytes.len());
            };
            let last = bytes[2 + end];
            (csi(&bytes[2..2 + end], last), 3 + end)
        }
        Some(b'O') => match bytes.get(2) {
            Some(b'A') => (Some(Input::Up), 3),
            Some(b'B') => (Some(Input::Down), 3),
            Some(b'H') => (Some(Input::Home), 3),
            Some(b'F') => (Some(Input::End), 3),
            Some(_) => (None, 3),
            None => (None, 2),
        },
        Some(_) => (Some(Input::Escape), 1),
    }
}

pub fn decode(bytes: &[u8]) -> Vec<Input> {
    let mut inputs = Vec::new();
    let mut at = 0;
    while at < bytes.len() {
        let rest = &bytes[at..];
        let (input, used) = match rest[0] {
            ESC => escape(rest),
            CTRL_C => (Some(Input::Interrupt), 1),
            b'\r' | b'\n' => (Some(Input::Enter), 1),
            DELETE | BACKSPACE => (Some(Input::Backspace), 1),
            _ => {
                let length = utf8_length(rest[0]).min(rest.len());
                let ch = std::str::from_utf8(&rest[..length]).ok().and_then(|s| s.chars().next());
                (ch.map(Input::Char), length)
            }
        };
        inputs.extend(input);
        at += used.max(1);
    }
    inputs
}

const fn utf8_length(first: u8) -> usize {
    match first {
        0xf0..=0xf7 => 4,
        0xe0..=0xef => 3,
        0xc0..=0xdf => 2,
        _ => 1,
    }
}
