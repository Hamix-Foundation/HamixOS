use std::collections::HashMap;
use std::io::Read;
use std::sync::{Mutex, MutexGuard, PoisonError};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use hxweb_tls::TrustStore;
use hxweb_wire::{Credentials, Destination, Failure, Origin, Reply, Request, Response, Url};

use crate::USER_AGENT;
use crate::cache::Cache;
use crate::cookies::{Author, Jar, Reach};
use crate::http::{Answer, exchange};
use crate::names::Names;
use crate::policy::{allows_header, is_local_name, is_private, is_token, may_read, shares_site, site_of};
use crate::preflight::{Permits, Preflight};
use crate::stream::{Problem, Stream};
use crate::strict::StrictHosts;

const MAX_REDIRECTS: usize = 10;
const MAX_IDLE: usize = 6;
const IDLE_TIME: Duration = Duration::from_secs(20);
const CLOSED_AT_ONCE: Duration = Duration::from_secs(5);

struct Idle {
    stream: Stream,
    since: Instant,
    is_private: bool,
}

pub struct Fetcher {
    trust: TrustStore,
    entropy: Mutex<Box<dyn Read + Send>>,
    jars: Mutex<HashMap<String, Jar>>,
    cache: Mutex<Cache>,
    permits: Mutex<Permits>,
    names: Names,
    idle: Mutex<HashMap<Origin, Vec<Idle>>>,
    strict: Mutex<StrictHosts>,
}

fn locked<T: ?Sized>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(PoisonError::into_inner)
}

fn now() -> u64 {
    SystemTime::now().duration_since(UNIX_EPOCH).map_or(0, |d| d.as_secs())
}

const fn accepts(destination: Destination) -> &'static str {
    match destination {
        Destination::Document | Destination::Frame => "text/html,application/xhtml+xml,application/xml;q=0.9,*/*;q=0.8",
        Destination::Style => "text/css,*/*;q=0.1",
        Destination::Image => "image/webp,image/png,image/jpeg,image/gif,image/svg+xml;q=0.9,*/*;q=0.5",
        Destination::Script | Destination::Font | Destination::Media | Destination::Data => "*/*",
    }
}

fn blocked(why: &str) -> Problem {
    (Failure::Blocked, why.into())
}

const fn sec_destination(destination: Destination) -> &'static str {
    match destination {
        Destination::Document => "document",
        Destination::Frame => "iframe",
        Destination::Style => "style",
        Destination::Script => "script",
        Destination::Image => "image",
        Destination::Font => "font",
        Destination::Media => "video",
        Destination::Data => "empty",
    }
}

const fn sec_mode(destination: Destination) -> &'static str {
    match destination {
        Destination::Document | Destination::Frame => "navigate",
        Destination::Data | Destination::Font => "cors",
        Destination::Style | Destination::Script | Destination::Image | Destination::Media => "no-cors",
    }
}

fn sec_site(page: Option<&Url>, url: &Url) -> &'static str {
    match page {
        None => "none",
        Some(page) if page.origin() == url.origin() => "same-origin",
        Some(_) if shares_site(page, url) => "same-site",
        Some(_) => "cross-site",
    }
}

fn jar_name(destination: Destination, page: Option<&Url>, top: Option<&Url>, url: &Url) -> Option<String> {
    if destination == Destination::Document {
        return Some(String::new());
    }
    let first = top.or(page);
    match (shares_site(first, url), shares_site(page, url)) {
        (true, true) => Some(String::new()),
        (false, true) => first.map(|f| site_of(&f.host).into()),
        (false, false) if destination == Destination::Frame => first.map(|f| site_of(&f.host).into()),
        _ => None,
    }
}

fn sends_credentials(request: &Request, page: Option<&Url>, url: &Url) -> bool {
    match request.credentials {
        _ if request.destination != Destination::Data => true,
        Credentials::Omit => false,
        Credentials::SameOrigin => page.is_some_and(|p| p.origin() == url.origin()),
        Credentials::Include => true,
    }
}

struct Hop<'a> {
    request: &'a Request,
    page: Option<&'a Url>,
    top: Option<&'a Url>,
    method: &'a str,
    body: &'a [u8],
}

impl Fetcher {
    pub fn new(trust: TrustStore, entropy: Box<dyn Read + Send>) -> Self {
        Self {
            trust,
            entropy: Mutex::new(entropy),
            jars: Mutex::default(),
            cache: Mutex::default(),
            permits: Mutex::default(),
            names: Names::default(),
            idle: Mutex::default(),
            strict: Mutex::default(),
        }
    }

    pub fn fetch(&self, request: &Request) -> Reply {
        Reply {
            id: request.id,
            outcome: self.run(request),
        }
    }

    fn run(&self, request: &Request) -> Result<Response, Problem> {
        let bad = || (Failure::BadUrl, request.url.clone());
        let mut url = Url::parse(&request.url).filter(Url::is_web).ok_or_else(bad)?;
        let page = request.page.as_deref().and_then(Url::parse).filter(Url::is_web);
        let top_page = request.top.as_deref().and_then(Url::parse).filter(Url::is_web);
        self.learn_cookies(request, page.as_ref(), top_page.as_ref());
        if !is_token(&request.method) {
            return Err(blocked("a bad method"));
        }
        let page_origin = page.as_ref().map(Url::origin);
        let top = request.destination == Destination::Document;
        let typed_plain = top && url.scheme == "http" && url.port.is_none() && !is_local_name(&url.host);
        if typed_plain && request.method == "GET" {
            let mut secure = url.clone();
            secure.scheme = "https".into();
            match self.follow(request, page.as_ref(), None, secure) {
                Err((Failure::Unreachable, _)) => {}
                outcome => return outcome,
            }
        }
        if !top && page.as_ref().is_some_and(Url::is_secure) {
            url.scheme = "https".into();
        }
        let response = self.follow(request, page.as_ref(), top_page.as_ref(), url)?;
        let landed = Url::parse(&response.url).ok_or_else(bad)?;
        match may_read(request, page_origin.as_ref(), &landed, &response) {
            true => Ok(response),
            false => Err(blocked("the other site does not allow reading")),
        }
    }

    fn learn_cookies(&self, request: &Request, page: Option<&Url>, top: Option<&Url>) {
        let Some(page) = page.filter(|_| !request.cookies.is_empty()) else {
            return;
        };
        if let Some(name) = jar_name(Destination::Data, Some(page), top, page) {
            let mut jars = locked(&self.jars);
            let jar = jars.entry(name).or_default();
            let lines = request.cookies.iter();
            lines.for_each(|line| jar.store(page, line, Author::Script, now()));
        }
    }

    fn follow(
        &self,
        request: &Request,
        page: Option<&Url>,
        top: Option<&Url>,
        mut url: Url,
    ) -> Result<Response, Problem> {
        let mut method = request.method.clone();
        let mut body = request.body.clone();
        for _ in 0..=MAX_REDIRECTS {
            if url.scheme == "http" && locked(&self.strict).covers(&url.host, now()) {
                url.scheme = "https".into();
            }
            let hop = Hop {
                request,
                page,
                top,
                method: &method,
                body: &body,
            };
            self.ask_permission(&hop, &url)?;
            let response = self.hop(&hop, &url)?;
            let target = match response.status {
                301 | 302 | 303 | 307 | 308 => response.header("location").and_then(|l| url.join(l)),
                _ => None,
            };
            let Some(mut target) = target else {
                return Ok(response);
            };
            if !target.is_web() {
                return Err(blocked("a redirect to an unknown scheme"));
            }
            if url.is_secure() && !target.is_secure() {
                target.scheme = "https".into();
            }
            if target.fragment.is_none() {
                target.fragment.clone_from(&url.fragment);
            }
            if response.status == 303 || (matches!(response.status, 301 | 302) && method == "POST") {
                method = "GET".into();
                body.clear();
            }
            url = target;
        }
        Err((Failure::Redirects, url.to_string()))
    }

    fn ask_permission(&self, hop: &Hop, url: &Url) -> Result<(), Problem> {
        let origin = hop.page.map(Url::origin).filter(|o| *o != url.origin());
        if hop.request.destination != Destination::Data {
            return Ok(());
        }
        let preflight = origin.and_then(|o| Preflight::new(hop.request, hop.method, &o, url));
        let Some(preflight) = preflight.filter(|p| !locked(&self.permits).holds(p, now())) else {
            return Ok(());
        };
        let asking = Request {
            method: "OPTIONS".into(),
            credentials: Credentials::Omit,
            headers: Vec::new(),
            body: Vec::new(),
            ..hop.request.clone()
        };
        let question = Hop {
            request: &asking,
            page: hop.page,
            top: hop.top,
            method: "OPTIONS",
            body: &[],
        };
        let bytes = self.compose(&question, url, None, &preflight.headers);
        let answer = self.exchange(&question, url, &bytes)?;
        let response = Response {
            status: answer.head.status,
            url: url.to_string(),
            headers: answer.head.headers,
            cookies: None,
            body: Vec::new(),
        };
        if !preflight.accepts(&response) {
            return Err(blocked("the other site does not allow this request"));
        }
        locked(&self.permits).keep(preflight, &response, now());
        Ok(())
    }

    fn hop(&self, hop: &Hop, url: &Url) -> Result<Response, Problem> {
        let request = hop.request;
        let key = {
            let mut plain = url.clone();
            plain.fragment = None;
            let first = hop
                .top
                .or(hop.page)
                .filter(|_| request.destination != Destination::Document);
            let reader = hop
                .page
                .filter(|p| request.destination == Destination::Data && p.origin() != url.origin());
            let reader = reader.map_or_else(String::new, |p| p.origin().to_string());
            let site = first.map_or("", |f| site_of(&f.host));
            format!(
                "{site} {reader} {} {plain}",
                u8::from(sends_credentials(request, hop.page, url))
            )
        };
        let cacheable = hop.method == "GET" && request.headers.is_empty();
        if cacheable
            && !request.fresh
            && let Some(mut response) = locked(&self.cache).get(&key, now())
        {
            response.url = url.to_string();
            response.cookies = self.visible_cookies(hop, url);
            return Ok(response);
        }
        let jar =
            jar_name(request.destination, hop.page, hop.top, url).filter(|_| sends_credentials(request, hop.page, url));
        let bytes = self.compose(hop, url, jar.as_deref(), &request.headers);
        let answer = self.exchange(hop, url, &bytes)?;
        let mut headers = answer.head.headers;
        let strictness = headers.iter().find(|(name, _)| name == "strict-transport-security");
        if let Some((_, rule)) = strictness.filter(|_| url.is_secure()) {
            locked(&self.strict).learn(&url.host, rule, now());
        }
        if let Some(name) = jar {
            let mut jars = locked(&self.jars);
            let jar = jars.entry(name).or_default();
            let lines = headers.iter().filter(|(name, _)| name == "set-cookie");
            lines.for_each(|(_, line)| jar.store(url, line, Author::Server, now()));
        }
        headers.retain(|(name, _)| name != "set-cookie" && name != "set-cookie2");
        let mut response = Response {
            status: answer.head.status,
            url: url.to_string(),
            headers,
            cookies: None,
            body: answer.body,
        };
        if cacheable {
            locked(&self.cache).put(&key, &response, now());
        }
        response.cookies = self.visible_cookies(hop, url);
        Ok(response)
    }

    fn visible_cookies(&self, hop: &Hop, url: &Url) -> Option<String> {
        let destination = hop.request.destination;
        let (page, top) = match destination {
            Destination::Document => (url, None),
            Destination::Frame => (url, hop.top),
            Destination::Data => (hop.page?, hop.top),
            _ => return None,
        };
        let name = jar_name(Destination::Data, Some(page), top, page)?;
        let jars = locked(&self.jars);
        Some(jars.get(&name).map_or_else(String::new, |jar| jar.visible(page, now())))
    }

    fn compose(&self, hop: &Hop, url: &Url, jar: Option<&str>, extra: &[(String, String)]) -> Vec<u8> {
        let request = hop.request;
        let encoding = match request.destination {
            Destination::Media => "identity",
            _ => "gzip, br",
        };
        let mut head = format!(
            "{} {} HTTP/1.1\r\nHost: {}\r\nUser-Agent: {USER_AGENT}\r\n\
             Accept-Encoding: {encoding}\r\nConnection: keep-alive\r\n",
            hop.method,
            url.target(),
            url.authority(),
        );
        let mut field = |name: &str, value: &str| {
            head.push_str(name);
            head.push_str(": ");
            head.push_str(value);
            head.push_str("\r\n");
        };
        let usual = [
            ("Accept", accepts(request.destination)),
            ("Accept-Language", "en-US,en;q=0.8"),
        ];
        for (name, value) in usual {
            if !extra
                .iter()
                .any(|(own, v)| own.eq_ignore_ascii_case(name) && allows_header(own, v))
            {
                field(name, value);
            }
        }
        if let Some(page) = hop.page {
            if let Some(referrer) = request.referrer.value(page, url) {
                field("Referer", &referrer);
            }
            let is_foreign_image = request.destination == Destination::Image && page.origin() != url.origin();
            if request.destination == Destination::Data || is_foreign_image || hop.method != "GET" {
                field("Origin", &page.origin().to_string());
            }
        }
        if url.is_secure() {
            field("Sec-Fetch-Dest", sec_destination(request.destination));
            field("Sec-Fetch-Mode", sec_mode(request.destination));
            field("Sec-Fetch-Site", sec_site(hop.page, url));
        }
        if matches!(request.destination, Destination::Document | Destination::Frame) {
            field("Upgrade-Insecure-Requests", "1");
        }
        let reach = match request.destination {
            Destination::Document if shares_site(hop.page, url) => Reach::Strict,
            Destination::Document if hop.method == "GET" => Reach::Lax,
            Destination::Document => Reach::Anywhere,
            _ => Reach::Strict,
        };
        if let Some(cookies) = jar.and_then(|name| locked(&self.jars).get(name)?.header(url, reach, now())) {
            field("Cookie", &cookies);
        }
        let stays = Url::parse(&request.url).is_some_and(|first| first.origin() == url.origin());
        for (name, value) in extra
            .iter()
            .filter(|(n, _)| stays || !n.eq_ignore_ascii_case("authorization"))
        {
            if allows_header(name, value) && (!name.eq_ignore_ascii_case("content-type") || !hop.body.is_empty()) {
                field(name, value);
            }
        }
        if !hop.body.is_empty() || hop.method == "POST" {
            field("Content-Length", &hop.body.len().to_string());
        }
        head.push_str("\r\n");
        let mut bytes = head.into_bytes();
        bytes.extend_from_slice(hop.body);
        bytes
    }

    fn exchange(&self, hop: &Hop, url: &Url, bytes: &[u8]) -> Result<Answer, Problem> {
        let origin = url.origin();
        let without_body = hop.method == "HEAD";
        let sub_resource = hop.request.destination != Destination::Document;
        let public_page = hop.page.is_some_and(|page| !is_local_name(&page.host));
        let public_only = sub_resource && public_page;
        while let Some((mut stream, is_private)) = self.take_idle(&origin, public_only) {
            let sent = Instant::now();
            match exchange(&mut stream, bytes, without_body) {
                Ok(answer) => {
                    self.keep(origin, stream, is_private, answer.reusable);
                    return Ok(answer);
                }
                Err(broken) if broken.before_answer && (hop.method == "GET" || sent.elapsed() < CLOSED_AT_ONCE) => {}
                Err(broken) => return Err(broken.problem),
            }
        }
        let addresses = self.names.resolve(url, public_only)?;
        let reaches_private = addresses.iter().any(|a| is_private(a.ip()));
        let mut stream = Stream::connect(url, &addresses, &self.trust, self.random()?, now())?;
        let answer = exchange(&mut stream, bytes, without_body).map_err(|broken| broken.problem)?;
        self.keep(origin, stream, reaches_private, answer.reusable);
        Ok(answer)
    }

    fn random(&self) -> Result<[u8; 96], Problem> {
        let mut bytes = [0u8; 96];
        locked(&self.entropy)
            .read_exact(&mut bytes)
            .map_err(|e| (Failure::Unreachable, e.to_string()))?;
        Ok(bytes)
    }

    fn take_idle(&self, origin: &Origin, public_only: bool) -> Option<(Stream, bool)> {
        let mut idle = locked(&self.idle);
        let streams = idle.get_mut(origin)?;
        streams.retain(|i| i.since.elapsed() < IDLE_TIME);
        let found = streams.iter().rposition(|i| !(public_only && i.is_private))?;
        let idle = streams.swap_remove(found);
        Some((idle.stream, idle.is_private))
    }

    fn keep(&self, origin: Origin, stream: Stream, is_private: bool, reusable: bool) {
        if !reusable {
            return;
        }
        let mut idle = locked(&self.idle);
        idle.retain(|_, streams| {
            streams.retain(|i| i.since.elapsed() < IDLE_TIME);
            !streams.is_empty()
        });
        let streams = idle.entry(origin).or_default();
        if streams.len() < MAX_IDLE {
            streams.push(Idle {
                stream,
                since: Instant::now(),
                is_private,
            });
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sent(headers: &[(&str, &str)]) -> String {
        let fetcher = Fetcher::new(TrustStore::from_pem(""), Box::new(std::io::empty()));
        let request = Request {
            id: 1,
            destination: Destination::Data,
            method: "GET".into(),
            url: "https://example.com/data".into(),
            page: None,
            top: None,
            cookies: Vec::new(),
            headers: headers.iter().map(|(n, v)| (n.to_string(), v.to_string())).collect(),
            body: Vec::new(),
            fresh: false,
            referrer: Default::default(),
            credentials: Credentials::SameOrigin,
        };
        let hop = Hop {
            request: &request,
            page: None,
            top: None,
            method: "GET",
            body: &[],
        };
        let url = Url::parse(&request.url).expect("url");
        String::from_utf8(fetcher.compose(&hop, &url, None, &request.headers)).expect("text")
    }

    #[test]
    fn a_header_of_the_page_takes_the_place_of_the_usual_one() {
        let own = sent(&[("accept", "application/json")]);
        let named: Vec<&str> = own
            .lines()
            .filter(|l| l.to_ascii_lowercase().starts_with("accept:"))
            .collect();
        assert_eq!(named, ["accept: application/json"]);
        assert!(own.contains("\r\nAccept-Language: "));
        assert!(sent(&[]).contains("\r\nAccept: "));
    }
}
