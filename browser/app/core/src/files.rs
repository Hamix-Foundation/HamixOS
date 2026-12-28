use alloc::string::String;

const MAX_NAME: usize = 200;
const FALLBACK: &str = "download";

const KINDS: [(&str, &str); 28] = [
    ("txt", "text/plain"),
    ("md", "text/markdown"),
    ("htm", "text/html"),
    ("html", "text/html"),
    ("css", "text/css"),
    ("csv", "text/csv"),
    ("js", "text/javascript"),
    ("json", "application/json"),
    ("xml", "application/xml"),
    ("pdf", "application/pdf"),
    ("zip", "application/zip"),
    ("gz", "application/gzip"),
    ("tar", "application/x-tar"),
    ("png", "image/png"),
    ("jpg", "image/jpeg"),
    ("jpeg", "image/jpeg"),
    ("gif", "image/gif"),
    ("webp", "image/webp"),
    ("svg", "image/svg+xml"),
    ("bmp", "image/bmp"),
    ("ico", "image/x-icon"),
    ("mp3", "audio/mpeg"),
    ("wav", "audio/wav"),
    ("ogg", "audio/ogg"),
    ("mp4", "video/mp4"),
    ("webm", "video/webm"),
    ("mkv", "video/x-matroska"),
    ("wasm", "application/wasm"),
];

pub fn kind_of_name(name: &str) -> &'static str {
    let ending = name.rsplit_once('.').map_or("", |(_, ending)| ending);
    let found = KINDS.iter().find(|(known, _)| ending.eq_ignore_ascii_case(known));
    found.map_or("application/octet-stream", |(_, kind)| kind)
}

fn is_unsafe_in_name(letter: char) -> bool {
    letter.is_control() || matches!(letter, '/' | '\\' | '\u{202a}'..='\u{202e}' | '\u{2066}'..='\u{2069}')
}

pub fn safe_name(offered: &str) -> String {
    let cleaned: String = offered
        .chars()
        .map(|letter| if is_unsafe_in_name(letter) { '_' } else { letter })
        .collect();
    let mut name = String::from(cleaned.trim().trim_start_matches('.'));
    let excess = name.len().saturating_sub(MAX_NAME);
    if let Some(start) = (excess..=name.len()).find(|at| name.is_char_boundary(*at)) {
        name.drain(..start);
    }
    match name.is_empty() {
        true => String::from(FALLBACK),
        false => name,
    }
}
