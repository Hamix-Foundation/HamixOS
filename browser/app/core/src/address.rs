use alloc::format;
use alloc::string::String;

use hxweb_wire::{Url, encode_form};

pub const START: &str = "about:start";
pub const SEARCH: &str = "https://html.duckduckgo.com/html/?q=";

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Trust {
    Own,
    Secure,
    Open,
    Failed,
}

pub fn trust(url: &str) -> Trust {
    match url.split_once(':') {
        Some(("https", _)) => Trust::Secure,
        Some(("http", _)) => Trust::Open,
        _ => Trust::Own,
    }
}

pub fn is_web(url: &str) -> bool {
    trust(url) != Trust::Own
}

fn is_host(text: &str) -> bool {
    let host = text.split(['/', '?', '#']).next().unwrap_or("");
    let (name, port) = host.split_once(':').unwrap_or((host, ""));
    let is_port = port.bytes().all(|b| b.is_ascii_digit());
    let ending = name.rsplit('.').next().unwrap_or("");
    let is_named = name.contains('.') && !name.starts_with('.') && !ending.is_empty();
    is_port && (name == "localhost" || is_named)
}

fn is_this_computer(host: &str) -> bool {
    let name = host.split([':', '/', '?', '#']).next().unwrap_or("");
    name == "localhost" || name.starts_with("127.") && name.bytes().all(|b| b == b'.' || b.is_ascii_digit())
}

pub fn resolve(typed: &str) -> String {
    let typed = typed.trim();
    if typed.is_empty() {
        return START.into();
    }
    let is_plain = typed.contains(char::is_whitespace);
    if !is_plain && let Some(url) = Url::parse(typed).filter(|u| u.is_web() || typed == START) {
        return format!("{url}");
    }
    match !is_plain && is_host(typed) {
        true if is_this_computer(typed) => format!("http://{typed}"),
        true => format!("https://{typed}"),
        false => format!("{SEARCH}{}", encode_form(typed)),
    }
}

fn unescaped(text: &str) -> Option<(char, usize)> {
    let mut bytes = [0u8; 4];
    for count in 1..=bytes.len() {
        let code = text.get((count - 1) * 3..count * 3)?.strip_prefix('%')?;
        bytes[count - 1] = u8::from_str_radix(code, 16).ok()?;
        if let Ok(decoded) = core::str::from_utf8(&bytes[..count]) {
            let letter = decoded.chars().next()?;
            return (!letter.is_ascii() && letter.is_alphanumeric()).then_some((letter, count * 3));
        }
    }
    None
}

pub fn shown(url: &str) -> String {
    let mut out = String::with_capacity(url.len());
    let mut rest = if url == START { "" } else { url };
    while let Some(next) = rest.chars().next() {
        let (letter, length) = unescaped(rest).unwrap_or((next, next.len_utf8()));
        out.push(letter);
        rest = &rest[length..];
    }
    out
}

#[cfg(test)]
mod tests {
    use super::{SEARCH, resolve};

    #[test]
    fn typed_text_becomes_an_address_or_a_search() {
        assert_eq!(resolve("example.com/a"), "https://example.com/a");
        assert_eq!(resolve("localhost:8080"), "http://localhost:8080");
        assert_eq!(resolve("127.0.0.1:80/x"), "http://127.0.0.1:80/x");
        assert_eq!(resolve("127.example.com"), "https://127.example.com");
        assert!(resolve("two words").starts_with(SEARCH));
    }
}
