use hxweb_wire::Url;

use crate::policy::site_of;

const MAX_COOKIES: usize = 2048;
const MAX_LENGTH: usize = 4096;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Author {
    Server,
    Script,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum Reach {
    Strict,
    Lax,
    Anywhere,
}

struct Cookie {
    name: String,
    value: String,
    domain: String,
    host_only: bool,
    path: String,
    secure: bool,
    hidden: bool,
    reach: Reach,
    expires: Option<u64>,
}

#[derive(Default)]
pub struct Jar {
    cookies: Vec<Cookie>,
}

fn covers_domain(domain: &str, host: &str) -> bool {
    host == domain || host.strip_suffix(domain).is_some_and(|rest| rest.ends_with('.'))
}

fn covers_path(cookie: &str, path: &str) -> bool {
    path.strip_prefix(cookie)
        .is_some_and(|rest| rest.is_empty() || cookie.ends_with('/') || rest.starts_with('/'))
}

fn month(name: &str) -> Option<u64> {
    const MONTHS: [&str; 12] = [
        "jan", "feb", "mar", "apr", "may", "jun", "jul", "aug", "sep", "oct", "nov", "dec",
    ];
    let name = name.get(..3)?.to_ascii_lowercase();
    MONTHS.iter().position(|m| *m == name).map(|m| m as u64 + 1)
}

pub fn parse_date(text: &str) -> Option<u64> {
    let mut parts = text
        .split([' ', '-', ','])
        .filter(|p| !p.is_empty())
        .skip_while(|p| !p.starts_with(|c: char| c.is_ascii_digit()));
    let day: u64 = parts.next()?.parse().ok()?;
    let month = month(parts.next()?)?;
    let year: u64 = match parts.next()?.parse().ok()? {
        y @ 0..=69 => 2000 + y,
        y @ 70..=99 => 1900 + y,
        y @ 1970..=9999 => y,
        _ => return None,
    };
    let mut clock = parts.next()?.split(':').map(|p| p.parse::<u64>().ok());
    let seconds = clock.next()?? * 3600 + clock.next()?? * 60 + clock.next()??;
    let (y, m) = if month <= 2 {
        (year - 1, month + 9)
    } else {
        (year, month - 3)
    };
    let days = 365 * y + y / 4 - y / 100 + y / 400 + (153 * m + 2) / 5 + day.max(1) - 1;
    Some(days.saturating_sub(719_468) * 86_400 + seconds)
}

impl Jar {
    pub fn header(&self, url: &Url, reach: Reach, now: u64) -> Option<String> {
        self.listed(url, now, |c| c.reach >= reach)
    }

    pub fn visible(&self, url: &Url, now: u64) -> String {
        self.listed(url, now, |c| !c.hidden).unwrap_or_default()
    }

    fn listed(&self, url: &Url, now: u64, fits: impl Fn(&Cookie) -> bool) -> Option<String> {
        let mut chosen: Vec<&Cookie> = self
            .cookies
            .iter()
            .filter(|c| match c.host_only {
                true => c.domain == url.host,
                false => covers_domain(&c.domain, &url.host),
            })
            .filter(|c| covers_path(&c.path, &url.path) && (!c.secure || url.is_secure()))
            .filter(|c| c.expires.is_none_or(|e| e > now) && fits(c))
            .collect();
        chosen.sort_by_key(|c| std::cmp::Reverse(c.path.len()));
        let pairs: Vec<String> = chosen.iter().map(|c| format!("{}={}", c.name, c.value)).collect();
        (!pairs.is_empty()).then(|| pairs.join("; "))
    }

    pub fn store(&mut self, url: &Url, line: &str, author: Author, now: u64) {
        if line.len() > MAX_LENGTH || line.bytes().any(|b| b < b' ' && b != b'\t') {
            return;
        }
        let mut parts = line.split(';');
        let Some((name, value)) = parts.next().and_then(|pair| pair.split_once('=')) else {
            return;
        };
        let default_path = url
            .path
            .rfind('/')
            .filter(|at| *at > 0)
            .map_or("/", |at| &url.path[..at]);
        let mut cookie = Cookie {
            name: name.trim().into(),
            value: value.trim().into(),
            domain: url.host.clone(),
            host_only: true,
            path: default_path.into(),
            secure: false,
            hidden: false,
            reach: Reach::Lax,
            expires: None,
        };
        let mut lifetime = None;
        for part in parts {
            let (key, value) = part.split_once('=').unwrap_or((part, ""));
            let value = value.trim();
            match key.trim().to_ascii_lowercase().as_str() {
                "domain" if !value.is_empty() => {
                    let domain = value.trim_start_matches('.').to_ascii_lowercase();
                    let wide_enough = site_of(&url.host).len() <= domain.len();
                    if !covers_domain(&domain, &url.host) || !wide_enough {
                        return;
                    }
                    cookie.domain = domain;
                    cookie.host_only = false;
                }
                "path" if value.starts_with('/') => cookie.path = value.into(),
                "secure" => cookie.secure = true,
                "httponly" => cookie.hidden = true,
                "samesite" => {
                    cookie.reach = match value.to_ascii_lowercase().as_str() {
                        "strict" => Reach::Strict,
                        "none" => Reach::Anywhere,
                        _ => Reach::Lax,
                    }
                }
                "expires" => cookie.expires = parse_date(value).or(cookie.expires),
                "max-age" => lifetime = value.parse::<i64>().ok(),
                _ => {}
            }
        }
        if let Some(seconds) = lifetime {
            cookie.expires = Some(now.saturating_add_signed(seconds));
        }
        let host_bound = cookie.name.starts_with("__Host-");
        let bound = host_bound && (!cookie.host_only || cookie.path != "/");
        let prefixed = host_bound || cookie.name.starts_with("__Secure-");
        if cookie.name.is_empty() || bound || ((prefixed || cookie.secure) && !(cookie.secure && url.is_secure())) {
            return;
        }
        let is_same = |c: &Cookie| c.name == cookie.name && c.domain == cookie.domain && c.path == cookie.path;
        let is_forbidden = cookie.hidden || self.cookies.iter().any(|c| c.hidden && c.name == cookie.name);
        if author == Author::Script && is_forbidden {
            return;
        }
        self.cookies
            .retain(|c| !is_same(c) && c.expires.is_none_or(|e| e > now));
        if cookie.expires.is_none_or(|e| e > now) {
            if self.cookies.len() >= MAX_COOKIES {
                self.cookies.remove(0);
            }
            self.cookies.push(cookie);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn url(text: &str) -> Url {
        Url::parse(text).unwrap()
    }

    #[test]
    fn cookies_stay_on_their_site() {
        let mut jar = Jar::default();
        jar.store(
            &url("https://a.site.org/x/y"),
            "one=1; Path=/; Secure",
            Author::Server,
            10,
        );
        jar.store(
            &url("https://a.site.org/x/y"),
            "all=2; Domain=site.org; Path=/",
            Author::Server,
            10,
        );
        jar.store(&url("https://a.site.org/"), "bad=3; Domain=org", Author::Server, 10);
        jar.store(
            &url("https://a.site.org/"),
            "other=4; Domain=evil.org",
            Author::Server,
            10,
        );
        assert_eq!(
            jar.header(&url("https://a.site.org/"), Reach::Lax, 11).unwrap(),
            "one=1; all=2"
        );
        assert_eq!(jar.header(&url("http://b.site.org/"), Reach::Lax, 11).unwrap(), "all=2");
        assert_eq!(jar.header(&url("https://evilsite.org/"), Reach::Lax, 11), None);
    }

    #[test]
    fn cookies_expire() {
        let mut jar = Jar::default();
        jar.store(&url("https://a.org/"), "k=v; Max-Age=5", Author::Server, 10);
        assert!(jar.header(&url("https://a.org/"), Reach::Lax, 14).is_some());
        assert!(jar.header(&url("https://a.org/"), Reach::Lax, 15).is_none());
        assert_eq!(parse_date("Thu, 01 Jan 1970 00:00:10 GMT"), Some(10));
        assert_eq!(parse_date("Sat, 26-Dec-2026 00:00:00 GMT"), Some(1_798_243_200));
    }

    #[test]
    fn scripts_cannot_touch_hidden_cookies() {
        let mut jar = Jar::default();
        let here = url("https://a.org/");
        jar.store(&here, "session=1; HttpOnly; SameSite=Strict", Author::Server, 10);
        jar.store(&here, "open=2; SameSite=None; Secure", Author::Server, 10);
        jar.store(&here, "session=evil", Author::Script, 10);
        jar.store(&here, "other=3; HttpOnly", Author::Script, 10);
        jar.store(&here, "mine=4", Author::Script, 10);
        assert_eq!(jar.visible(&here, 11), "open=2; mine=4");
        assert_eq!(
            jar.header(&here, Reach::Strict, 11).unwrap(),
            "session=1; open=2; mine=4"
        );
        assert_eq!(jar.header(&here, Reach::Lax, 11).unwrap(), "open=2; mine=4");
        assert_eq!(jar.header(&here, Reach::Anywhere, 11).unwrap(), "open=2");
    }
}
