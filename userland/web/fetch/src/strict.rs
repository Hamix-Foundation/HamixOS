use std::collections::HashMap;
use std::net::IpAddr;

const MAX_HOSTS: usize = 4096;

struct Rule {
    expires: u64,
    with_subdomains: bool,
}

#[derive(Default)]
pub struct StrictHosts(HashMap<String, Rule>);

impl StrictHosts {
    pub fn learn(&mut self, host: &str, header: &str, now: u64) {
        if host.parse::<IpAddr>().is_ok() {
            return;
        }
        let mut age = None;
        let mut with_subdomains = false;
        for part in header.split(';') {
            let (name, value) = part.split_once('=').unwrap_or((part, ""));
            match name.trim().to_ascii_lowercase().as_str() {
                "max-age" => age = value.trim().trim_matches('"').parse::<u64>().ok(),
                "includesubdomains" => with_subdomains = true,
                _ => {}
            }
        }
        let host = host.to_ascii_lowercase();
        match age {
            None => {}
            Some(0) => {
                self.0.remove(&host);
            }
            Some(age) => {
                if self.0.len() >= MAX_HOSTS {
                    self.0.retain(|_, rule| rule.expires > now);
                }
                if self.0.len() < MAX_HOSTS || self.0.contains_key(&host) {
                    let expires = now.saturating_add(age);
                    self.0.insert(
                        host,
                        Rule {
                            expires,
                            with_subdomains,
                        },
                    );
                }
            }
        }
    }

    pub fn covers(&self, host: &str, now: u64) -> bool {
        let host = host.to_ascii_lowercase();
        let mut name = host.as_str();
        loop {
            let is_covered = self
                .0
                .get(name)
                .is_some_and(|rule| rule.expires > now && (rule.with_subdomains || name == host));
            if is_covered {
                return true;
            }
            let Some((_, parent)) = name.split_once('.') else {
                return false;
            };
            name = parent;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::StrictHosts;

    #[test]
    fn a_host_stays_secure_until_its_rule_ends() {
        let mut hosts = StrictHosts::default();
        hosts.learn("Example.com", "max-age=100", 10);
        assert!(hosts.covers("example.com", 109));
        assert!(!hosts.covers("example.com", 110));
        assert!(!hosts.covers("www.example.com", 20));
        hosts.learn("example.com", "max-age=100; includeSubDomains", 10);
        assert!(hosts.covers("a.www.example.com", 20));
        assert!(!hosts.covers("badexample.com", 20));
        hosts.learn("example.com", "max-age=0", 30);
        assert!(!hosts.covers("example.com", 31));
        hosts.learn("127.0.0.1", "max-age=100", 10);
        assert!(!hosts.covers("127.0.0.1", 20));
    }
}
