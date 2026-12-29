use alloc::format;
use alloc::string::{String, ToString};
use alloc::vec::Vec;
use core::fmt;

const MAX_URL: usize = 1 << 21;

#[derive(Clone, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct Url {
    pub scheme: String,
    pub host: String,
    pub port: Option<u16>,
    pub path: String,
    pub query: Option<String>,
    pub fragment: Option<String>,
}

#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub struct Origin {
    pub scheme: String,
    pub host: String,
    pub port: u16,
}

pub const OPAQUE_PAGE: &str = "https://null.invalid/";
const OPAQUE_HOST: &str = "null.invalid";

fn default_port(scheme: &str) -> Option<u16> {
    match scheme {
        "http" => Some(80),
        "https" => Some(443),
        _ => None,
    }
}

fn escape(out: &mut String, text: &str, keep: impl Fn(u8) -> bool) {
    const DIGITS: &[u8; 16] = b"0123456789ABCDEF";
    for byte in text.bytes() {
        match byte > b' ' && byte < 0x7f && keep(byte) {
            true => out.push(byte as char),
            false => {
                out.push('%');
                out.push(DIGITS[usize::from(byte >> 4)] as char);
                out.push(DIGITS[usize::from(byte & 15)] as char);
            }
        }
    }
}

fn escaped(text: &str, refused: &[u8]) -> String {
    let mut out = String::with_capacity(text.len());
    escape(&mut out, text, |b| !refused.contains(&b));
    out
}

pub fn encode_form(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    for (i, part) in text.split(' ').enumerate() {
        if i > 0 {
            out.push('+');
        }
        escape(&mut out, part, |b| b.is_ascii_alphanumeric() || b"*-._".contains(&b));
    }
    out
}

pub fn decode_percent(text: &str) -> String {
    let bytes = text.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let digit = |at: usize| bytes.get(at).and_then(|b| (*b as char).to_digit(16));
    let mut i = 0;
    while i < bytes.len() {
        match (bytes[i], digit(i + 1), digit(i + 2)) {
            (b'%', Some(high), Some(low)) => {
                out.push((high * 16 + low) as u8);
                i += 3;
            }
            (byte, ..) => {
                out.push(byte);
                i += 1;
            }
        }
    }
    String::from_utf8_lossy(&out).into_owned()
}

fn flatten(path: &str) -> String {
    let mut parts: Vec<&str> = Vec::new();
    let segments: Vec<&str> = path.split('/').skip(1).collect();
    let last = segments.len().saturating_sub(1);
    for (i, segment) in segments.iter().enumerate() {
        match segment.to_ascii_lowercase().as_str() {
            "." | "%2e" => {
                if i == last {
                    parts.push("");
                }
            }
            ".." | ".%2e" | "%2e." | "%2e%2e" => {
                parts.pop();
                if i == last {
                    parts.push("");
                }
            }
            _ => parts.push(segment),
        }
    }
    format!("/{}", parts.join("/"))
}

fn split_scheme(text: &str) -> Option<(&str, &str)> {
    let (scheme, rest) = text.split_once(':')?;
    let mut bytes = scheme.bytes();
    let starts = bytes.next().is_some_and(|b| b.is_ascii_alphabetic());
    let clean = bytes.all(|b| b.is_ascii_alphanumeric() || b"+-.".contains(&b));
    (starts && clean).then_some((scheme, rest))
}

fn split_tail(text: &str) -> (&str, Option<&str>, Option<&str>) {
    let (rest, fragment) = match text.split_once('#') {
        Some((rest, fragment)) => (rest, Some(fragment)),
        None => (text, None),
    };
    match rest.split_once('?') {
        Some((path, query)) => (path, Some(query), fragment),
        None => (rest, None, fragment),
    }
}

fn clean_host(host: &str) -> Option<String> {
    let host = decode_percent(host).to_lowercase();
    let host = host.strip_suffix('.').unwrap_or(&host);
    let labels = host.split('.').map(|label| match label.is_ascii() {
        true => Some(label.to_string()),
        false => punycode(label).map(|p| format!("xn--{p}")),
    });
    let host = labels.collect::<Option<Vec<_>>>()?.join(".");
    let valid = |b: u8| b.is_ascii_alphanumeric() || b"-_.".contains(&b);
    (!host.is_empty() && host.len() < 254 && host.bytes().all(valid)).then_some(host)
}

fn punycode(label: &str) -> Option<String> {
    const BASE: u32 = 36;
    const DIGITS: &[u8; 36] = b"abcdefghijklmnopqrstuvwxyz0123456789";
    let mut out: String = label.chars().filter(char::is_ascii).collect();
    let basic = out.len() as u32;
    let total = label.chars().count() as u32;
    if basic > 0 {
        out.push('-');
    }
    let (mut n, mut delta, mut bias, mut handled) = (128u32, 0u32, 72u32, basic);
    while handled < total {
        let next = label.chars().map(u32::from).filter(|c| *c >= n).min()?;
        delta = delta.checked_add((next - n).checked_mul(handled + 1)?)?;
        n = next;
        for c in label.chars().map(u32::from) {
            if c < n {
                delta += 1;
            }
            if c != n {
                continue;
            }
            let (mut q, mut k) = (delta, BASE);
            loop {
                let t = k.saturating_sub(bias).clamp(1, 26);
                if q < t {
                    break;
                }
                out.push(DIGITS[(t + (q - t) % (BASE - t)) as usize] as char);
                q = (q - t) / (BASE - t);
                k += BASE;
            }
            out.push(DIGITS[q as usize] as char);
            let mut d = if handled == basic { delta / 700 } else { delta / 2 };
            d += d / (handled + 1);
            let mut k = 0;
            while d > 455 {
                d /= 35;
                k += BASE;
            }
            bias = k + 36 * d / (d + 38);
            delta = 0;
            handled += 1;
        }
        delta += 1;
        n += 1;
    }
    Some(out)
}

impl Url {
    pub fn parse(text: &str) -> Option<Self> {
        let text: String = text
            .trim()
            .chars()
            .filter(|c| !matches!(c, '\t' | '\n' | '\r'))
            .collect();
        if text.len() > MAX_URL {
            return None;
        }
        let (scheme, rest) = split_scheme(&text)?;
        let scheme = scheme.to_ascii_lowercase();
        if default_port(&scheme).is_none() {
            if let Some(tail) = rest.strip_prefix('/') {
                return Self::hierarchical(scheme, tail);
            }
            let (path, fragment) = match rest.split_once('#') {
                Some((path, fragment)) if scheme != "data" => (path, Some(fragment.to_string())),
                _ => (rest, None),
            };
            return Some(Self {
                scheme,
                host: String::new(),
                port: None,
                path: path.to_string(),
                query: None,
                fragment,
            });
        }
        let rest = rest.trim_start_matches(['/', '\\']);
        let end = rest.find(['/', '\\', '?', '#']).unwrap_or(rest.len());
        let (authority, tail) = rest.split_at(end);
        let authority = authority.rsplit_once('@').map_or(authority, |(_, host)| host);
        let (host, port) = match authority.split_once(':') {
            Some((host, "")) => (host, None),
            Some((host, port)) => (host, Some(port.parse().ok()?)),
            None => (authority, None),
        };
        let mut url = Self {
            port: port.filter(|p| Some(*p) != default_port(&scheme)),
            scheme,
            host: clean_host(host)?,
            path: String::new(),
            query: None,
            fragment: None,
        };
        url.set_tail(tail);
        Some(url)
    }

    fn hierarchical(scheme: String, tail: &str) -> Option<Self> {
        let (authority, tail) = match tail.strip_prefix('/') {
            Some(rest) => rest.split_at(rest.find(['/', '?', '#']).unwrap_or(rest.len())),
            None => ("", tail),
        };
        let authority = authority.rsplit_once('@').map_or(authority, |(_, host)| host);
        let (host, port) = match authority.rsplit_once(':') {
            Some((host, port)) => (host, port.parse().ok()),
            None => (authority, None),
        };
        let mut url = Self {
            scheme,
            host: host.into(),
            port,
            path: String::new(),
            query: None,
            fragment: None,
        };
        url.set_tail(tail);
        Some(url)
    }

    fn set_tail(&mut self, tail: &str) {
        let (path, query, fragment) = split_tail(tail);
        let path = path.replace('\\', "/");
        let path = if path.starts_with('/') {
            path
        } else {
            format!("/{path}")
        };
        self.path = escaped(&flatten(&path), b"\"<>`{}");
        self.query = query.map(|q| escaped(q, b"\"<>'"));
        self.fragment = fragment.map(|f| escaped(f, b"\"<>`"));
    }

    pub fn is_blob(&self) -> bool {
        self.scheme == "blob"
    }

    pub fn is_loadable(&self) -> bool {
        self.is_web() || self.is_blob()
    }

    pub fn is_web(&self) -> bool {
        default_port(&self.scheme).is_some()
    }

    pub fn is_secure(&self) -> bool {
        self.scheme == "https"
    }

    pub fn join(&self, text: &str) -> Option<Self> {
        let text = text.trim();
        if let Some((scheme, rest)) = split_scheme(text) {
            let same = scheme.eq_ignore_ascii_case(&self.scheme) && self.is_web() && !rest.starts_with('/');
            return match same {
                true => self.join(rest),
                false => Self::parse(text),
            };
        }
        let mut url = self.clone();
        if let Some(fragment) = text.strip_prefix('#') {
            url.fragment = Some(escaped(fragment, b"\"<>`"));
            return Some(url);
        }
        if !self.is_web() && !self.path.starts_with('/') {
            return None;
        }
        if text.starts_with("//") || text.starts_with("\\\\") {
            return Self::parse(&format!("{}:{text}", self.scheme));
        }
        url.fragment = None;
        if text.is_empty() {
            return Some(url);
        }
        if text.starts_with('/') || text.starts_with('\\') {
            url.set_tail(text);
            return Some(url);
        }
        if text.starts_with('?') {
            let path = url.path.clone();
            url.set_tail(&format!("{path}{text}"));
            return Some(url);
        }
        let base = url.path.rfind('/').map_or("/", |at| &url.path[..=at]).to_string();
        url.set_tail(&format!("{base}{text}"));
        Some(url)
    }

    pub fn effective_port(&self) -> u16 {
        self.port.or(default_port(&self.scheme)).unwrap_or(0)
    }

    pub fn origin(&self) -> Origin {
        Origin {
            scheme: self.scheme.clone(),
            host: self.host.clone(),
            port: self.effective_port(),
        }
    }

    pub fn authority(&self) -> String {
        match self.port {
            Some(port) => format!("{}:{port}", self.host),
            None => self.host.clone(),
        }
    }

    pub fn target(&self) -> String {
        match &self.query {
            Some(query) => format!("{}?{query}", self.path),
            None => self.path.clone(),
        }
    }

    pub fn same_document(&self, other: &Self) -> bool {
        let strip = |url: &Self| Self {
            fragment: None,
            ..url.clone()
        };
        strip(self) == strip(other)
    }
}

impl fmt::Display for Url {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{}:", self.scheme)?;
        if !self.host.is_empty() || self.scheme == "file" {
            write!(f, "//{}", self.authority())?;
        }
        f.write_str(&self.target())?;
        match &self.fragment {
            Some(fragment) => write!(f, "#{fragment}"),
            None => Ok(()),
        }
    }
}

impl fmt::Display for Origin {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        if self.host == OPAQUE_HOST {
            return f.write_str("null");
        }
        write!(f, "{}://{}", self.scheme, self.host)?;
        match default_port(&self.scheme) == Some(self.port) {
            true => Ok(()),
            false => write!(f, ":{}", self.port),
        }
    }
}
