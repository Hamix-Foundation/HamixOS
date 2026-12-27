use hxweb_wire::Failure;

use crate::stream::{Problem, Stream};

const MAX_HEAD: usize = 128 << 10;
const MAX_FIELDS: usize = 200;
pub const MAX_BODY: usize = 64 << 20;
const CHUNK: usize = 32 << 10;

pub struct Head {
    pub status: u16,
    pub headers: Vec<(String, String)>,
    keep: bool,
}

pub struct Answer {
    pub head: Head,
    pub body: Vec<u8>,
    pub reusable: bool,
}

trait Source {
    fn receive(&mut self, buffer: &mut [u8]) -> Result<usize, Problem>;
}

impl Source for Stream {
    fn receive(&mut self, buffer: &mut [u8]) -> Result<usize, Problem> {
        Stream::receive(self, buffer)
    }
}

struct Input<'a> {
    stream: &'a mut dyn Source,
    buffer: Vec<u8>,
    at: usize,
    received: bool,
}

pub struct Broken {
    pub problem: Problem,
    pub before_answer: bool,
}

fn malformed(what: &str) -> Problem {
    (Failure::BadReply, what.into())
}

impl Input<'_> {
    fn fill(&mut self) -> Result<usize, Problem> {
        if self.at == self.buffer.len() {
            self.buffer.clear();
            self.at = 0;
        }
        let start = self.buffer.len();
        self.buffer.resize(start + CHUNK, 0);
        let outcome = self.stream.receive(&mut self.buffer[start..]);
        self.buffer.truncate(start + *outcome.as_ref().unwrap_or(&0));
        self.received |= self.buffer.len() > start;
        outcome
    }

    fn line(&mut self, limit: usize) -> Result<String, Problem> {
        let mut searched = 0;
        loop {
            let unread = &self.buffer[self.at..];
            if let Some(end) = unread[searched..].iter().position(|b| *b == b'\n') {
                let line = &unread[..searched + end];
                let text = String::from_utf8_lossy(line.strip_suffix(b"\r").unwrap_or(line)).into_owned();
                self.at += searched + end + 1;
                return Ok(text);
            }
            searched = unread.len();
            if searched > limit {
                return Err(malformed("a header line is too long"));
            }
            if self.fill()? == 0 {
                return Err(malformed("the answer was cut off"));
            }
        }
    }

    fn exactly(&mut self, length: usize, out: &mut Vec<u8>) -> Result<(), Problem> {
        if out.len().saturating_add(length) > MAX_BODY {
            return Err((Failure::TooLarge, "the answer is too large".into()));
        }
        let mut left = length;
        while left > 0 {
            if self.at == self.buffer.len() && self.fill()? == 0 {
                return Err(malformed("the answer was cut off"));
            }
            let take = left.min(self.buffer.len() - self.at);
            out.extend_from_slice(&self.buffer[self.at..self.at + take]);
            self.at += take;
            left -= take;
        }
        Ok(())
    }

    fn read_rest(&mut self, out: &mut Vec<u8>) -> Result<(), Problem> {
        loop {
            let ready = self.buffer.len() - self.at;
            self.exactly(ready, out)?;
            if self.fill()? == 0 {
                return Ok(());
            }
        }
    }

    fn chunked(&mut self, out: &mut Vec<u8>) -> Result<(), Problem> {
        loop {
            let line = self.line(1024)?;
            let digits = line.split(';').next().unwrap_or("").trim();
            let size = usize::from_str_radix(digits, 16).map_err(|_| malformed("a bad chunk size"))?;
            if size == 0 {
                while !self.line(MAX_HEAD)?.is_empty() {}
                return Ok(());
            }
            self.exactly(size, out)?;
            if !self.line(2)?.is_empty() {
                return Err(malformed("a bad chunk"));
            }
        }
    }

    fn head(&mut self) -> Result<Head, Problem> {
        let line = self.line(MAX_HEAD)?;
        let version = line.strip_prefix("HTTP/1.").ok_or(malformed("not an HTTP answer"))?;
        let status = version.get(2..5).and_then(|c| c.parse().ok());
        let mut keep = version.starts_with('1');
        let mut headers: Vec<(String, String)> = Vec::new();
        let mut total = 0;
        loop {
            let line = self.line(MAX_HEAD)?;
            total += line.len();
            if line.is_empty() {
                break;
            }
            if total > MAX_HEAD || headers.len() >= MAX_FIELDS {
                return Err(malformed("too many headers"));
            }
            let Some((name, value)) = line.split_once(':') else {
                continue;
            };
            let (name, value) = (name.trim().to_ascii_lowercase(), value.trim().to_string());
            if name == "connection" {
                keep = !value.eq_ignore_ascii_case("close") && (keep || value.eq_ignore_ascii_case("keep-alive"));
            }
            headers.push((name, value));
        }
        Ok(Head {
            status: status.ok_or(malformed("a bad status line"))?,
            headers,
            keep,
        })
    }
}

impl Head {
    pub fn get(&self, name: &str) -> Option<&str> {
        self.headers.iter().find(|(n, _)| n == name).map(|(_, v)| v.as_str())
    }
}

fn answer(input: &mut Input, without_body: bool) -> Result<Answer, Problem> {
    let mut head = input.head()?;
    while (100..200).contains(&head.status) {
        head = input.head()?;
    }
    let mut body = Vec::new();
    let mut reusable = head.keep;
    if !without_body && !matches!(head.status, 204 | 304) {
        let chunked = head
            .get("transfer-encoding")
            .is_some_and(|v| v.to_ascii_lowercase().ends_with("chunked"));
        let length = head.get("content-length").map(str::parse::<usize>);
        match (chunked, length) {
            (true, _) => input.chunked(&mut body)?,
            (false, Some(Ok(length))) => input.exactly(length, &mut body)?,
            (false, Some(Err(_))) => return Err(malformed("a bad content length")),
            (false, None) => {
                reusable = false;
                input.read_rest(&mut body)?;
            }
        }
    }
    if input.at != input.buffer.len() {
        reusable = false;
    }
    let packed = head.get("content-encoding").map(str::to_ascii_lowercase);
    body = match packed.as_deref() {
        _ if body.is_empty() => body,
        None | Some("identity" | "") => body,
        Some("gzip" | "x-gzip") => unpack(hxweb_inflate::gzip(&body, MAX_BODY))?,
        Some("deflate") => {
            unpack(hxweb_inflate::zlib(&body, MAX_BODY).or_else(|_| hxweb_inflate::inflate(&body, MAX_BODY)))?
        }
        Some("br") => hxweb_brotli::decompress(&body, MAX_BODY).map_err(|e| match e {
            hxweb_brotli::BrotliError::TooLarge => (Failure::TooLarge, "the answer is too large".into()),
            _ => malformed("a damaged compressed answer"),
        })?,
        Some(other) => return Err(malformed(&format!("unknown content encoding {other}"))),
    };
    Ok(Answer { head, body, reusable })
}

fn unpack(outcome: Result<Vec<u8>, hxweb_inflate::InflateError>) -> Result<Vec<u8>, Problem> {
    outcome.map_err(|e| match e {
        hxweb_inflate::InflateError::TooLarge => (Failure::TooLarge, "the answer is too large".into()),
        _ => malformed("a damaged compressed answer"),
    })
}

pub fn exchange(stream: &mut Stream, request: &[u8], without_body: bool) -> Result<Answer, Broken> {
    let sent = stream.send(request);
    let mut input = Input {
        stream,
        buffer: Vec::new(),
        at: 0,
        received: false,
    };
    sent.and_then(|()| answer(&mut input, without_body))
        .map_err(|problem| Broken {
            problem,
            before_answer: !input.received,
        })
}

#[cfg(test)]
mod tests {
    use super::{Input, Source, answer};
    use crate::stream::Problem;

    struct Recorded<'a>(&'a [u8]);

    impl Source for Recorded<'_> {
        fn receive(&mut self, buffer: &mut [u8]) -> Result<usize, Problem> {
            let length = buffer.len().min(self.0.len()).min(7);
            let (now, later) = self.0.split_at(length);
            buffer[..length].copy_from_slice(now);
            self.0 = later;
            Ok(length)
        }
    }

    #[test]
    fn damaged_answers_are_refused_without_a_crash() {
        let seeds: [&[u8]; 3] = [
            b"HTTP/1.1 100 Continue\r\n\r\nHTTP/1.1 200 OK\r\nContent-Length: 5\r\nSet-Cookie: a=b\r\n\r\nhello",
            b"HTTP/1.1 200 OK\r\nTransfer-Encoding: chunked\r\n\r\n5;x=y\r\nhello\r\n0\r\nA: b\r\n\r\n",
            b"HTTP/1.0 301 Moved\r\nLocation: /a\r\nContent-Encoding: gzip\r\n\r\n\x1f\x8b\x08\0\0\0\0\0\0\x03",
        ];
        hxweb_fuzz::survive("answers", &seeds, 20_000, |data| {
            let mut wire = Recorded(data);
            let mut input = Input {
                stream: &mut wire,
                buffer: Vec::new(),
                at: 0,
                received: false,
            };
            let _ = answer(&mut input, false);
        });
    }
}
