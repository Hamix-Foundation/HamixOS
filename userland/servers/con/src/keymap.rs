use hxkeymap::Key;
use hxproto::input::KeyEvent;

const CONTROL_MASK: u8 = 0x1f;
const DEL: u8 = 0x7f;

#[derive(Default)]
pub struct Keymap(hxkeymap::Keymap);

pub enum Keys {
    None,
    One(u8),
    Sequence(&'static [u8]),
}

fn control(c: char) -> Keys {
    match u8::try_from(c) {
        Ok(b @ (b'@'..=b'_' | b'a'..=b'z')) => Keys::One(b & CONTROL_MASK),
        _ => Keys::None,
    }
}

impl Keymap {
    pub fn translate(&mut self, event: KeyEvent) -> Keys {
        match self.0.translate(event.code, event.action) {
            Key::None | Key::PageUp | Key::PageDown => Keys::None,
            Key::Char(c) => u8::try_from(c).map_or(Keys::None, Keys::One),
            Key::Ctrl(c) => control(c),
            Key::Escape => Keys::One(0x1b),
            Key::Backspace => Keys::One(DEL),
            Key::Tab => Keys::One(b'\t'),
            Key::Enter => Keys::One(b'\r'),
            Key::Up => Keys::Sequence(b"\x1b[A"),
            Key::Down => Keys::Sequence(b"\x1b[B"),
            Key::Right => Keys::Sequence(b"\x1b[C"),
            Key::Left => Keys::Sequence(b"\x1b[D"),
            Key::Home => Keys::Sequence(b"\x1b[H"),
            Key::End => Keys::Sequence(b"\x1b[F"),
            Key::Delete => Keys::Sequence(b"\x1b[3~"),
        }
    }
}
