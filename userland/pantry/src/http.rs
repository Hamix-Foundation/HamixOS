use std::fmt;
use std::io::{self, BufRead, BufReader, Read, Write};
use std::net::TcpStream;
use std::time::Duration;

const MAX_REDIRECTS: usize = 5;
const MAX_CHUNK_LINE_BYTES: usize = 256;
const MAX_HEADER_BYTES: usize = 64 * 1024;
const TIMEOUT: Duration = Duration::from_secs(60);
const DEFAULT_PORT: u16 = 80;
const USER_AGENT: &str = concat!("pantry/", env!("CARGO_PKG_VERSION"), " (HamixOS)");

#[derive(Debug)]
pub enum HttpError {
    Url(String),
    Unsupported(String),
    Io(io::Error),
    Status(u16),
    Malformed(&'static str),
    TooLarge(u64),
    Redirects,
    Downloader(String),
}

impl fmt::Display for HttpError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Url(url) => write!(f, "bad url {url}"),
            Self::Unsupported(url) => write!(f, "{url}: only http:// is supported (indexes are signed instead)"),
            Self::Io(e) => write!(f, "{e}"),
            Self::Status(code) => write!(f, "server answered {code}"),
            Self::Malformed(what) => write!(f, "malformed reply: {what}"),
            Self::TooLarge(limit) => write!(f, "reply is larger than {limit} bytes"),
            Self::Redirects => write!(f, "too many redirects"),
            Self::Downloader(what) => write!(f, "{what}"),
        }
    }
}

impl From<io::Error> for HttpError {
    fn from(e: io::Error) -> Self {
        Self::Io(e)
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Url {
    pub host: String,
    pub port: u16,
    pub path: String,
}

impl fmt::Display for Url {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self.port {
            DEFAULT_PORT => write!(f, "http://{}{}", self.host, self.path),
            port => write!(f, "http://{}:{port}{}", self.host, self.path),
        }
    }
}

impl Url {
    pub fn parse(text: &str) -> Result<Self, HttpError> {
        let Some(rest) = text.strip_prefix("http://") else {
            return Err(match text.contains("://") {
                true => HttpError::Unsupported(text.to_string()),
                false => HttpError::Url(text.to_string()),
            });
        };
        let (authority, path) = match rest.find('/') {
            Some(at) => (&rest[..at], &rest[at..]),
            None => (rest, "/"),
        };
        let (host, port) = match authority.rsplit_once(':') {
            Some((host, port)) => (host, port.parse().map_err(|_| HttpError::Url(text.to_string()))?),
            None => (authority, DEFAULT_PORT),
        };
        let clean = |c: char| c.is_ascii_alphanumeric() || matches!(c, '.' | '-');
        if host.is_empty() || !host.chars().all(clean) || path.chars().any(|c| c.is_ascii_control() || c == ' ') {
            return Err(HttpError::Url(text.to_string()));
        }
        Ok(Self {
            host: host.to_string(),
            port,
            path: path.to_string(),
        })
    }

    pub fn join(&self, file: &str) -> Self {
        let base = self.path.trim_end_matches('/');
        Self {
            path: format!("{base}/{file}"),
            ..self.clone()
        }
    }

    fn follow(&self, location: &str) -> Result<Self, HttpError> {
        match location.starts_with('/') {
            true => Ok(Self {
                path: location.to_string(),
                ..self.clone()
            }),
            false => Self::parse(location),
        }
    }

    fn authority(&self) -> String {
        match self.port {
            DEFAULT_PORT => self.host.clone(),
            port => format!("{}:{port}", self.host),
        }
    }
}

struct Head {
    status: u16,
    length: Option<u64>,
    chunked: bool,
    location: Option<String>,
}

fn read_line(reader: &mut impl BufRead, line: &mut String, limit: usize) -> Result<usize, HttpError> {
    line.clear();
    let read = reader.take(limit as u64).read_line(line)?;
    match read == limit && !line.ends_with('\n') {
        true => Err(HttpError::Malformed("line too long")),
        false => Ok(read),
    }
}

fn read_head(reader: &mut impl BufRead) -> Result<Head, HttpError> {
    let mut line = String::new();
    let mut total = 0;
    let mut next_line = |line: &mut String| -> Result<(), HttpError> {
        let left = MAX_HEADER_BYTES
            .checked_sub(total)
            .filter(|&left| left > 0)
            .ok_or(HttpError::Malformed("header too long"))?;
        let n = read_line(reader, line, left)?;
        total += n;
        match n {
            0 => Err(HttpError::Malformed("connection closed in the header")),
            _ => Ok(()),
        }
    };
    next_line(&mut line)?;
    let status = line
        .strip_prefix("HTTP/1.")
        .and_then(|rest| rest.get(2..5))
        .and_then(|code| code.parse().ok())
        .ok_or(HttpError::Malformed("status line"))?;
    let mut head = Head {
        status,
        length: None,
        chunked: false,
        location: None,
    };
    loop {
        next_line(&mut line)?;
        let field = line.trim_end_matches(['\r', '\n']);
        if field.is_empty() {
            return Ok(head);
        }
        let Some((name, value)) = field.split_once(':') else {
            return Err(HttpError::Malformed("header field"));
        };
        let value = value.trim();
        match name.to_ascii_lowercase().as_str() {
            "content-length" => head.length = Some(value.parse().map_err(|_| HttpError::Malformed("length"))?),
            "transfer-encoding" => head.chunked = value.eq_ignore_ascii_case("chunked"),
            "location" => head.location = Some(value.to_string()),
            _ => {}
        }
    }
}

fn read_limited(reader: &mut impl Read, length: u64, limit: u64, out: &mut Vec<u8>) -> Result<(), HttpError> {
    if (out.len() as u64).saturating_add(length) > limit {
        return Err(HttpError::TooLarge(limit));
    }
    let before = out.len();
    reader.take(length).read_to_end(out)?;
    match (out.len() - before) as u64 == length {
        true => Ok(()),
        false => Err(HttpError::Malformed("connection closed in the body")),
    }
}

fn read_chunked(reader: &mut impl BufRead, limit: u64) -> Result<Vec<u8>, HttpError> {
    let mut body = Vec::new();
    let mut line = String::new();
    loop {
        read_line(reader, &mut line, MAX_CHUNK_LINE_BYTES)?;
        let size = line.trim().split(';').next().unwrap_or("");
        let size = u64::from_str_radix(size, 16).map_err(|_| HttpError::Malformed("chunk size"))?;
        if size == 0 {
            return Ok(body);
        }
        read_limited(reader, size, limit, &mut body)?;
        read_line(reader, &mut line, MAX_CHUNK_LINE_BYTES)?;
    }
}

fn read_to_end(reader: &mut impl Read, limit: u64) -> Result<Vec<u8>, HttpError> {
    let mut body = Vec::new();
    reader.take(limit + 1).read_to_end(&mut body)?;
    match body.len() as u64 > limit {
        true => Err(HttpError::TooLarge(limit)),
        false => Ok(body),
    }
}

enum Reply {
    Body(Vec<u8>),
    Moved(String),
}

fn request(url: &Url, limit: u64) -> Result<Reply, HttpError> {
    let stream = TcpStream::connect((url.host.as_str(), url.port))?;
    let _ = stream.set_read_timeout(Some(TIMEOUT));
    let mut writer = stream.try_clone()?;
    write!(
        writer,
        "GET {} HTTP/1.1\r\nHost: {}\r\nUser-Agent: {USER_AGENT}\r\nAccept-Encoding: identity\r\nConnection: close\r\n\r\n",
        url.path,
        url.authority()
    )?;
    writer.flush()?;
    let mut reader = BufReader::new(stream);
    let head = read_head(&mut reader)?;
    match head.status {
        200 => {}
        301 | 302 | 303 | 307 | 308 => {
            return head
                .location
                .map(Reply::Moved)
                .ok_or(HttpError::Malformed("redirect without a location"));
        }
        other => return Err(HttpError::Status(other)),
    }
    let body = match (head.chunked, head.length) {
        (true, _) => read_chunked(&mut reader, limit)?,
        (false, Some(length)) => {
            let mut body = Vec::with_capacity(usize::try_from(length.min(limit)).unwrap_or(0));
            read_limited(&mut reader, length, limit, &mut body)?;
            body
        }
        (false, None) => read_to_end(&mut reader, limit)?,
    };
    Ok(Reply::Body(body))
}

pub fn get(url: &Url, limit: u64) -> Result<Vec<u8>, HttpError> {
    let mut current = url.clone();
    for _ in 0..=MAX_REDIRECTS {
        match request(&current, limit)? {
            Reply::Body(body) => return Ok(body),
            Reply::Moved(location) => current = current.follow(&location)?,
        }
    }
    Err(HttpError::Redirects)
}
