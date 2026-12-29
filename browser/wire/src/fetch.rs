use crate::referrer::Referrer;
use alloc::string::String;
use alloc::vec::Vec;

use hxweb_scene::codec::{Reader, Writer};

const MAX_HEADERS: u32 = 256;
const MAX_COOKIES: u32 = 256;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Destination {
    Document,
    Frame,
    Style,
    Script,
    Image,
    Data,
    Media,
    Font,
}

const DESTINATIONS: [Destination; 8] = [
    Destination::Document,
    Destination::Frame,
    Destination::Style,
    Destination::Script,
    Destination::Image,
    Destination::Data,
    Destination::Media,
    Destination::Font,
];

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub enum Credentials {
    Omit,
    SameOrigin,
    #[default]
    Include,
}

const CREDENTIALS: [Credentials; 3] = [Credentials::Omit, Credentials::SameOrigin, Credentials::Include];

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Request {
    pub id: u32,
    pub destination: Destination,
    pub method: String,
    pub url: String,
    pub page: Option<String>,
    pub top: Option<String>,
    pub cookies: Vec<String>,
    pub headers: Vec<(String, String)>,
    pub body: Vec<u8>,
    pub fresh: bool,
    pub referrer: Referrer,
    pub credentials: Credentials,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Response {
    pub status: u16,
    pub url: String,
    pub headers: Vec<(String, String)>,
    pub cookies: Option<String>,
    pub body: Vec<u8>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Failure {
    BadUrl,
    Blocked,
    NoSuchHost,
    Unreachable,
    Insecure,
    BadReply,
    TooLarge,
    Redirects,
}

const FAILURES: [Failure; 8] = [
    Failure::BadUrl,
    Failure::Blocked,
    Failure::NoSuchHost,
    Failure::Unreachable,
    Failure::Insecure,
    Failure::BadReply,
    Failure::TooLarge,
    Failure::Redirects,
];

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Reply {
    pub id: u32,
    pub outcome: Result<Response, (Failure, String)>,
}

fn write_headers(w: &mut Writer, headers: &[(String, String)]) {
    w.number(headers.len() as u32);
    for (name, value) in headers {
        w.text(name);
        w.text(value);
    }
}

fn read_headers(r: &mut Reader) -> Option<Vec<(String, String)>> {
    let count = r.number().filter(|n| *n <= MAX_HEADERS)?;
    (0..count).map(|_| Some((r.text()?, r.text()?))).collect()
}

fn read_lines(r: &mut Reader) -> Option<Vec<String>> {
    let count = r.number().filter(|n| *n <= MAX_COOKIES)?;
    (0..count).map(|_| r.text()).collect()
}

fn header<'a>(headers: &'a [(String, String)], name: &str) -> Option<&'a str> {
    let mut found = headers.iter().filter(|(n, _)| n.eq_ignore_ascii_case(name));
    found.next().map(|(_, v)| v.as_str())
}

impl Request {
    pub fn get(id: u32, destination: Destination, url: String, page: Option<String>) -> Self {
        Self {
            id,
            destination,
            method: String::from("GET"),
            url,
            page,
            top: None,
            cookies: Vec::new(),
            headers: Vec::new(),
            body: Vec::new(),
            fresh: false,
            referrer: Referrer::default(),
            credentials: Credentials::default(),
        }
    }

    pub fn encode(&self) -> Vec<u8> {
        let mut w = Writer::default();
        w.number(self.id);
        w.byte(self.destination as u8);
        w.text(&self.method);
        w.text(&self.url);
        w.flag(self.page.is_some());
        if let Some(page) = &self.page {
            w.text(page);
        }
        w.flag(self.top.is_some());
        if let Some(top) = &self.top {
            w.text(top);
        }
        w.number(self.cookies.len() as u32);
        self.cookies.iter().for_each(|line| w.text(line));
        write_headers(&mut w, &self.headers);
        w.block(&self.body);
        w.flag(self.fresh);
        w.byte(self.referrer.byte());
        w.byte(self.credentials as u8);
        w.bytes
    }

    pub fn decode(bytes: &[u8]) -> Option<Self> {
        let mut r = Reader::new(bytes);
        Some(Self {
            id: r.number()?,
            destination: *DESTINATIONS.get(usize::from(r.byte()?))?,
            method: r.text()?,
            url: r.text()?,
            page: if r.flag()? { Some(r.text()?) } else { None },
            top: if r.flag()? { Some(r.text()?) } else { None },
            cookies: read_lines(&mut r)?,
            headers: read_headers(&mut r)?,
            body: r.block()?.to_vec(),
            fresh: r.flag()?,
            referrer: Referrer::from_byte(r.byte()?)?,
            credentials: *CREDENTIALS.get(usize::from(r.byte()?))?,
        })
    }
}

impl Response {
    pub fn header(&self, name: &str) -> Option<&str> {
        header(&self.headers, name)
    }
}

impl Reply {
    pub fn encode(&self) -> Vec<u8> {
        let mut w = Writer::default();
        w.number(self.id);
        match &self.outcome {
            Ok(response) => {
                w.bytes.reserve(response.body.len() + 1024);
                w.flag(true);
                w.number(u32::from(response.status));
                w.text(&response.url);
                write_headers(&mut w, &response.headers);
                w.flag(response.cookies.is_some());
                if let Some(cookies) = &response.cookies {
                    w.text(cookies);
                }
                w.block(&response.body);
            }
            Err((failure, detail)) => {
                w.flag(false);
                w.byte(*failure as u8);
                w.text(detail);
            }
        }
        w.bytes
    }

    pub fn decode(bytes: &[u8]) -> Option<Self> {
        let mut r = Reader::new(bytes);
        let id = r.number()?;
        let outcome = match r.flag()? {
            true => Ok(Response {
                status: u16::try_from(r.number()?).ok()?,
                url: r.text()?,
                headers: read_headers(&mut r)?,
                cookies: if r.flag()? { Some(r.text()?) } else { None },
                body: r.block()?.to_vec(),
            }),
            false => Err((*FAILURES.get(usize::from(r.byte()?))?, r.text()?)),
        };
        Some(Self { id, outcome })
    }
}
