use std::collections::HashMap;

use hxweb_wire::{Credentials, Origin, Request, Response, Url};

use crate::policy::{allows_header, allows_reader, is_simple_header, is_simple_method};

const DEFAULT_AGE: u64 = 5;
const MAX_AGE: u64 = 7200;
const MAX_ENTRIES: usize = 512;

#[derive(Clone, Debug, PartialEq, Eq, Hash)]
struct Question {
    page: String,
    url: String,
    method: String,
    headers: Vec<String>,
    credentials: Credentials,
}

#[derive(Default)]
pub struct Permits {
    until: HashMap<Question, u64>,
}

pub struct Preflight {
    question: Question,
    pub headers: Vec<(String, String)>,
}

fn listed(response: &Response, name: &str) -> Vec<String> {
    let lines = response.headers.iter().filter(|(n, _)| n.eq_ignore_ascii_case(name));
    let words = lines.flat_map(|(_, value)| value.split(','));
    words
        .map(|w| w.trim().to_ascii_lowercase())
        .filter(|w| !w.is_empty())
        .collect()
}

impl Preflight {
    pub fn new(request: &Request, method: &str, page: &Origin, url: &Url) -> Option<Self> {
        let unusual = request
            .headers
            .iter()
            .filter(|(name, value)| allows_header(name, value) && !is_simple_header(name, value));
        let mut names: Vec<String> = unusual.map(|(name, _)| name.to_ascii_lowercase()).collect();
        names.sort_unstable();
        names.dedup();
        if names.is_empty() && is_simple_method(method) {
            return None;
        }
        let mut headers = vec![("Access-Control-Request-Method".into(), method.into())];
        if !names.is_empty() {
            headers.push(("Access-Control-Request-Headers".into(), names.join(",")));
        }
        let question = Question {
            page: page.to_string(),
            url: url.to_string(),
            method: method.into(),
            headers: names,
            credentials: request.credentials,
        };
        Some(Self { question, headers })
    }

    pub fn accepts(&self, response: &Response) -> bool {
        let question = &self.question;
        let methods = listed(response, "access-control-allow-methods");
        let headers = listed(response, "access-control-allow-headers");
        let is_open = question.credentials != Credentials::Include;
        let any_header = is_open && headers.iter().any(|h| h == "*");
        let knows_method = is_simple_method(&question.method)
            || methods
                .iter()
                .any(|m| is_open && m == "*" || m.eq_ignore_ascii_case(&question.method));
        let knows_header = |name: &String| headers.contains(name) || (any_header && name != "authorization");
        (200..300).contains(&response.status)
            && allows_reader(question.credentials, &question.page, response)
            && knows_method
            && question.headers.iter().all(knows_header)
    }
}

impl Permits {
    pub fn holds(&self, preflight: &Preflight, now: u64) -> bool {
        self.until.get(&preflight.question).is_some_and(|until| *until > now)
    }

    pub fn keep(&mut self, preflight: Preflight, response: &Response, now: u64) {
        let asked = response
            .header("access-control-max-age")
            .and_then(|a| a.trim().parse().ok());
        if self.until.len() >= MAX_ENTRIES {
            self.until.retain(|_, until| *until > now);
        }
        if self.until.len() < MAX_ENTRIES {
            let age = asked.unwrap_or(DEFAULT_AGE).min(MAX_AGE);
            self.until.insert(preflight.question, now + age);
        }
    }
}
