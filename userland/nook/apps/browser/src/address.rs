use alloc::format;
use alloc::string::String;

use hxweb_wire::{Url, encode_form};

pub const START: &str = "about:start";
const SEARCH: &str = "https://html.duckduckgo.com/html/?q=";

fn is_host(text: &str) -> bool {
    let host = text.split(['/', '?', '#']).next().unwrap_or("");
    let (name, port) = host.split_once(':').unwrap_or((host, ""));
    let is_port = port.bytes().all(|b| b.is_ascii_digit());
    let ending = name.rsplit('.').next().unwrap_or("");
    let is_named = name.contains('.') && !name.starts_with('.') && !ending.is_empty();
    is_port && (name == "localhost" || is_named)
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
