use std::collections::HashMap;
use std::net::{IpAddr, SocketAddr, ToSocketAddrs};
use std::sync::{Mutex, PoisonError};
use std::time::{Duration, Instant};

use hxweb_wire::{Failure, Url};

use crate::policy::is_private;
use crate::stream::Problem;

const FRESH: Duration = Duration::from_secs(60);
const USABLE: Duration = Duration::from_secs(3600);
const TRIES: usize = 3;
const PAUSE: Duration = Duration::from_millis(150);
const MAX_NAMES: usize = 512;

struct Known {
    since: Instant,
    addresses: Vec<IpAddr>,
}

#[derive(Default)]
pub struct Names(Mutex<HashMap<String, Known>>);

fn ask(host: &str) -> Result<Vec<IpAddr>, Problem> {
    let mut problem = host.to_owned();
    for attempt in 0..TRIES {
        if attempt > 0 {
            std::thread::sleep(PAUSE);
        }
        match (host, 0).to_socket_addrs() {
            Ok(found) => {
                let mut addresses: Vec<IpAddr> = found.map(|a| a.ip()).collect();
                addresses.sort_by_key(IpAddr::is_ipv6);
                addresses.dedup();
                if !addresses.is_empty() {
                    return Ok(addresses);
                }
            }
            Err(e) => problem = e.to_string(),
        }
    }
    Err((Failure::NoSuchHost, problem))
}

impl Names {
    fn recall(&self, host: &str, age: Duration) -> Option<Vec<IpAddr>> {
        let known = self.0.lock().unwrap_or_else(PoisonError::into_inner);
        let own = known.get(host).filter(|k| k.since.elapsed() < age)?;
        Some(own.addresses.clone())
    }

    fn remember(&self, host: &str, addresses: &[IpAddr]) {
        let mut known = self.0.lock().unwrap_or_else(PoisonError::into_inner);
        if known.len() >= MAX_NAMES {
            known.retain(|_, k| k.since.elapsed() < FRESH);
        }
        if known.len() < MAX_NAMES {
            let own = Known {
                since: Instant::now(),
                addresses: addresses.to_vec(),
            };
            known.insert(host.into(), own);
        }
    }

    pub fn resolve(&self, url: &Url, public_only: bool) -> Result<Vec<SocketAddr>, Problem> {
        let host = url.host.as_str();
        let addresses = match self.recall(host, FRESH) {
            Some(known) => known,
            None => match ask(host) {
                Ok(found) => {
                    self.remember(host, &found);
                    found
                }
                Err(problem) => self.recall(host, USABLE).ok_or(problem)?,
            },
        };
        if public_only && addresses.iter().any(|a| is_private(*a)) {
            return Err((Failure::Blocked, "a public page asked for a private address".into()));
        }
        let port = url.effective_port();
        Ok(addresses.into_iter().map(|a| SocketAddr::new(a, port)).collect())
    }
}
