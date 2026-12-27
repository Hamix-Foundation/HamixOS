use std::net::IpAddr;

use hxweb_wire::{Destination, Origin, Request, Response, Url};

const SIMPLE_METHODS: [&str; 3] = ["GET", "HEAD", "POST"];
const FORBIDDEN_HEADERS: [&str; 14] = [
    "host",
    "cookie",
    "connection",
    "content-length",
    "transfer-encoding",
    "origin",
    "referer",
    "user-agent",
    "accept-encoding",
    "keep-alive",
    "te",
    "trailer",
    "upgrade",
    "expect",
];

pub fn is_private(address: IpAddr) -> bool {
    match address {
        IpAddr::V4(v4) => {
            let [a, b, ..] = v4.octets();
            v4.is_loopback()
                || v4.is_private()
                || v4.is_link_local()
                || v4.is_unspecified()
                || (a == 100 && (64..128).contains(&b))
        }
        IpAddr::V6(v6) => match v6.to_ipv4_mapped() {
            Some(v4) => is_private(IpAddr::V4(v4)),
            None => {
                v6.is_loopback()
                    || v6.is_unspecified()
                    || v6.segments()[0] & 0xfe00 == 0xfc00
                    || v6.segments()[0] & 0xffc0 == 0xfe80
            }
        },
    }
}

pub fn is_local_name(host: &str) -> bool {
    match host.parse::<IpAddr>() {
        Ok(address) => is_private(address),
        Err(_) => !host.contains('.') || host.ends_with(".localhost") || host.ends_with(".local"),
    }
}

pub fn is_token(text: &str) -> bool {
    let valid = |b: u8| b.is_ascii_alphanumeric() || b"!#$%&'*+-.^_`|~".contains(&b);
    !text.is_empty() && text.bytes().all(valid)
}

pub fn allows_header(name: &str, value: &str) -> bool {
    let lower = name.to_ascii_lowercase();
    is_token(name)
        && value.bytes().all(|b| b == b'\t' || (b >= b' ' && b != 0x7f))
        && !FORBIDDEN_HEADERS.contains(&lower.as_str())
        && !lower.starts_with("proxy-")
        && !lower.starts_with("sec-")
}

pub fn is_simple(request: &Request) -> bool {
    SIMPLE_METHODS.contains(&request.method.as_str())
        && request.headers.iter().all(|(name, value)| {
            let value = value.to_ascii_lowercase();
            match name.to_ascii_lowercase().as_str() {
                "accept" | "accept-language" => true,
                "content-type" => ["application/x-www-form-urlencoded", "multipart/form-data", "text/plain"]
                    .iter()
                    .any(|kind| value.starts_with(kind)),
                _ => false,
            }
        })
}

pub fn site_of(host: &str) -> &str {
    if host.parse::<IpAddr>().is_ok() {
        return host;
    }
    let labels: Vec<&str> = host.rsplitn(4, '.').collect();
    let wide = labels.len() > 2 && labels[0].len() == 2 && labels[1].len() <= 3;
    let keep = if wide { 3 } else { 2 };
    let length: usize = labels.iter().take(keep).map(|l| l.len() + 1).sum();
    &host[host.len() - (length - 1).min(host.len())..]
}

pub fn shares_site(page: Option<&Url>, target: &Url) -> bool {
    page.is_none_or(|page| site_of(&page.host) == site_of(&target.host))
}

pub fn may_read(request: &Request, page: Option<&Origin>, url: &Url, response: &Response) -> bool {
    if request.destination != Destination::Data {
        return true;
    }
    let Some(page) = page else {
        return false;
    };
    if *page == url.origin() {
        return true;
    }
    let allowed = response.header("access-control-allow-origin").map(str::trim);
    allowed.is_some_and(|o| o == "*" || o == page.to_string())
}
