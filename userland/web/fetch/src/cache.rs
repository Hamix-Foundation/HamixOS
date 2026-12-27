use std::collections::HashMap;

use hxweb_wire::Response;

const MAX_BYTES: usize = 12 << 20;
const MAX_ENTRY: usize = 4 << 20;

struct Entry {
    response: Response,
    expires: u64,
    used: u64,
}

#[derive(Default)]
pub struct Cache {
    entries: HashMap<String, Entry>,
    bytes: usize,
    clock: u64,
}

fn lifetime(response: &Response) -> Option<u64> {
    let control = response.header("cache-control")?.to_ascii_lowercase();
    let mut age = None;
    for directive in control.split(',').map(str::trim) {
        match directive.split_once('=') {
            Some(("max-age", seconds)) => age = seconds.trim_matches('"').parse().ok(),
            None if matches!(directive, "no-store" | "no-cache") => return None,
            _ => {}
        }
    }
    age.filter(|a| *a > 0)
}

impl Cache {
    pub fn get(&mut self, url: &str, now: u64) -> Option<Response> {
        self.clock += 1;
        let entry = self.entries.get_mut(url)?;
        if entry.expires <= now {
            self.bytes -= entry.response.body.len();
            self.entries.remove(url);
            return None;
        }
        entry.used = self.clock;
        Some(entry.response.clone())
    }

    pub fn put(&mut self, url: &str, response: &Response, now: u64) {
        let size = response.body.len();
        let varies = response
            .header("vary")
            .is_some_and(|v| v.contains('*') || v.to_ascii_lowercase().contains("cookie"));
        let Some(age) = lifetime(response) else {
            return;
        };
        if response.status != 200 || size > MAX_ENTRY || (varies && response.header("set-cookie").is_some()) {
            return;
        }
        self.clock += 1;
        let entry = Entry {
            response: response.clone(),
            expires: now.saturating_add(age),
            used: self.clock,
        };
        self.bytes += size;
        if let Some(old) = self.entries.insert(url.into(), entry) {
            self.bytes -= old.response.body.len();
        }
        while self.bytes > MAX_BYTES {
            let oldest = self.entries.iter().min_by_key(|(_, e)| e.used).map(|(k, _)| k.clone());
            let Some(old) = oldest.and_then(|k| self.entries.remove(&k)) else {
                return;
            };
            self.bytes -= old.response.body.len();
        }
    }
}
