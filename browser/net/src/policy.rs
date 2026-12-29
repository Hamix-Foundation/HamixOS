use std::net::{IpAddr, Ipv4Addr, Ipv6Addr};

use hxweb_wire::{Credentials, Destination, Origin, Request, Response, Url};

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

const SHARED_SUFFIXES: &[&str] = &[
    "appspot.com",
    "azurewebsites.net",
    "blogspot.com",
    "cloudfront.net",
    "firebaseapp.com",
    "github.io",
    "gitlab.io",
    "herokuapp.com",
    "netlify.app",
    "pages.dev",
    "s3.amazonaws.com",
    "vercel.app",
    "web.app",
    "workers.dev",
];

fn translated(address: Ipv6Addr) -> Option<Ipv4Addr> {
    let [first, second, third, .., high, low] = address.segments();
    let carried = |high: u16, low: u16| Ipv4Addr::from(u32::from(high) << 16 | u32::from(low));
    match (first, second) {
        (0x64, 0xff9b) => Some(carried(high, low)),
        (0x2002, _) => Some(carried(second, third)),
        _ => None,
    }
}

pub fn is_private(address: IpAddr) -> bool {
    match address {
        IpAddr::V4(v4) => {
            let [a, b, ..] = v4.octets();
            a == 0
                || a >= 224
                || v4.is_loopback()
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
                    || v6.is_multicast()
                    || translated(v6).is_some_and(|v4| is_private(IpAddr::V4(v4)))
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

pub fn is_simple_method(method: &str) -> bool {
    SIMPLE_METHODS.contains(&method)
}

pub fn is_simple_header(name: &str, value: &str) -> bool {
    let value = value.to_ascii_lowercase();
    match name.to_ascii_lowercase().as_str() {
        "accept" | "accept-language" | "content-language" => true,
        "content-type" => ["application/x-www-form-urlencoded", "multipart/form-data", "text/plain"]
            .iter()
            .any(|kind| value.starts_with(kind)),
        _ => false,
    }
}

pub fn site_of(host: &str) -> &str {
    if host.parse::<IpAddr>().is_ok() {
        return host;
    }
    let labels: Vec<&str> = host.rsplitn(4, '.').collect();
    let wide = labels.len() > 2 && labels[0].len() == 2 && labels[1].len() <= 3;
    let is_under = |suffix: &&str| host.strip_suffix(*suffix).is_some_and(|rest| rest.ends_with('.'));
    let shared = SHARED_SUFFIXES
        .iter()
        .find(|s| is_under(s))
        .map(|s| s.split('.').count() + 1);
    let keep = shared.unwrap_or(if wide { 3 } else { 2 });
    let mut starts = host.rmatch_indices('.').map(|(at, _)| at + 1);
    &host[starts.nth(keep - 1).unwrap_or(0)..]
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
    allows_reader(request.credentials, &page.to_string(), response)
}

pub fn allows_reader(credentials: Credentials, origin: &str, response: &Response) -> bool {
    let allowed = response.header("access-control-allow-origin").map(str::trim);
    match credentials {
        Credentials::Include => {
            let confirmed = response.header("access-control-allow-credentials").map(str::trim);
            allowed == Some(origin) && confirmed == Some("true")
        }
        Credentials::Omit | Credentials::SameOrigin => allowed.is_some_and(|o| o == "*" || o == origin),
    }
}

#[cfg(test)]
mod tests {
    use super::site_of;

    #[test]
    fn tenants_of_a_shared_host_are_different_sites() {
        assert_eq!(site_of("a.b.example.com"), "example.com");
        assert_eq!(site_of("www.bbc.co.uk"), "bbc.co.uk");
        assert_eq!(site_of("x.alice.github.io"), "alice.github.io");
        assert_eq!(site_of("github.io"), "github.io");
        assert_eq!(site_of("files.bob.s3.amazonaws.com"), "bob.s3.amazonaws.com");
        assert_eq!(site_of("localhost"), "localhost");
    }
}

#[cfg(test)]
mod reach_tests {
    use super::is_private;

    #[test]
    fn addresses_that_lead_inside_are_private() {
        for inside in ["0.1.2.3", "224.0.0.1", "64:ff9b::7f00:1", "2002:c0a8:101::1", "ff02::1"] {
            assert!(is_private(inside.parse().unwrap()), "{inside}");
        }
        for outside in ["93.184.215.14", "64:ff9b::5db8:d70e", "2606:4700::1111"] {
            assert!(!is_private(outside.parse().unwrap()), "{outside}");
        }
    }
}

#[cfg(test)]
mod credential_tests {
    use hxweb_wire::{Credentials, Response};

    use super::allows_reader;

    fn answer(headers: &[(&str, &str)]) -> Response {
        Response {
            status: 200,
            url: String::new(),
            headers: headers.iter().map(|(n, v)| (n.to_string(), v.to_string())).collect(),
            cookies: None,
            body: Vec::new(),
        }
    }

    #[test]
    fn a_reply_to_cookies_must_name_the_reader() {
        let any = answer(&[("access-control-allow-origin", "*")]);
        let named = answer(&[("access-control-allow-origin", "https://a.example")]);
        let confirmed = answer(&[
            ("access-control-allow-origin", "https://a.example"),
            ("access-control-allow-credentials", "true"),
        ]);
        assert!(allows_reader(Credentials::SameOrigin, "https://a.example", &any));
        assert!(!allows_reader(Credentials::Include, "https://a.example", &any));
        assert!(!allows_reader(Credentials::Include, "https://a.example", &named));
        assert!(allows_reader(Credentials::Include, "https://a.example", &confirmed));
        assert!(!allows_reader(Credentials::Include, "https://b.example", &confirmed));
    }
}
