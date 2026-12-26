use alloc::string::{String, ToString};
use alloc::vec::Vec;

const DEFAULT_STOP_SECONDS: u64 = 5;
const MAX_STOP_SECONDS: u64 = 600;
const LOGIN: &str = "/bin/login";
const LOGIN_AS: &str = "-f";

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Restart {
    #[default]
    Never,
    Failure,
    Always,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Service {
    pub name: String,
    pub argv: Vec<String>,
    pub needs: Vec<String>,
    pub restart: Restart,
    pub oneshot: bool,
    pub terminal: bool,
    pub graphical: bool,
    pub user: Option<String>,
    pub stop_seconds: u64,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Idle {
    #[default]
    Wait,
    Exit,
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Config {
    pub services: Vec<Service>,
    pub idle: Idle,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct BadLine(pub usize);

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Defect {
    Duplicate,
    NoCommand,
    MissingNeed,
    Cycle,
}

fn valid_name(name: &str) -> bool {
    !name.is_empty() && name.bytes().all(|b| b.is_ascii_alphanumeric() || b"-_.".contains(&b))
}

fn directive(service: &mut Service, keyword: &str, words: &[&str]) -> Option<()> {
    let owned = |words: &[&str]| words.iter().map(ToString::to_string).collect::<Vec<_>>();
    match (keyword, words) {
        ("command", [_, ..]) => service.argv = owned(words),
        ("needs", [_, ..]) => service.needs.extend(owned(words)),
        ("restart", ["never"]) => service.restart = Restart::Never,
        ("restart", ["failure"]) => service.restart = Restart::Failure,
        ("restart", ["always"]) => service.restart = Restart::Always,
        ("oneshot", []) => service.oneshot = true,
        ("terminal", []) => service.terminal = true,
        ("graphical", []) => service.graphical = true,
        ("user", [name]) if valid_name(name) && !name.starts_with('-') => service.user = Some(name.to_string()),
        ("stop", [seconds]) => {
            service.stop_seconds = seconds.parse().ok().filter(|&s| s <= MAX_STOP_SECONDS)?;
        }
        _ => return None,
    }
    Some(())
}

pub fn parse(text: &str) -> Result<Config, BadLine> {
    let mut config = Config::default();
    for (index, line) in text.lines().enumerate() {
        let line = line.split('#').next().unwrap_or("");
        let words: Vec<&str> = line.split_ascii_whitespace().collect();
        let Some((&keyword, rest)) = words.split_first() else {
            continue;
        };
        let understood = match (keyword, rest) {
            ("service", [name]) if valid_name(name) => {
                config.services.push(Service {
                    name: name.to_string(),
                    argv: Vec::new(),
                    needs: Vec::new(),
                    restart: Restart::Never,
                    oneshot: false,
                    terminal: false,
                    graphical: false,
                    user: None,
                    stop_seconds: DEFAULT_STOP_SECONDS,
                });
                Some(())
            }
            ("idle", ["wait"]) => {
                config.idle = Idle::Wait;
                Some(())
            }
            ("idle", ["exit"]) => {
                config.idle = Idle::Exit;
                Some(())
            }
            _ => config
                .services
                .last_mut()
                .and_then(|service| directive(service, keyword, rest)),
        };
        understood.ok_or(BadLine(index + 1))?;
    }
    Ok(config)
}

impl Service {
    pub fn launch(&self) -> Vec<&str> {
        let command = self.argv.iter().map(String::as_str);
        match &self.user {
            Some(name) => [LOGIN, LOGIN_AS, name].into_iter().chain(command).collect(),
            None => command.collect(),
        }
    }
}

impl Config {
    pub fn drop_defective(&mut self) -> Vec<(String, Defect)> {
        let mut dropped = Vec::new();
        let mut kept: Vec<Service> = Vec::new();
        for service in core::mem::take(&mut self.services) {
            let defect = if kept.iter().any(|k| k.name == service.name) {
                Some(Defect::Duplicate)
            } else if service.argv.is_empty() {
                Some(Defect::NoCommand)
            } else {
                None
            };
            match defect {
                Some(defect) => dropped.push((service.name, defect)),
                None => kept.push(service),
            }
        }
        while let Some(at) = kept
            .iter()
            .position(|s| s.needs.iter().any(|n| !kept.iter().any(|k| k.name == *n)))
        {
            dropped.push((kept.remove(at).name, Defect::MissingNeed));
        }
        while let Some(at) = kept.iter().position(|s| {
            !self.services.iter().any(|d| d.name == s.name)
                && s.needs.iter().all(|n| self.services.iter().any(|d| d.name == *n))
        }) {
            self.services.push(kept.remove(at));
        }
        dropped.extend(kept.into_iter().map(|s| (s.name, Defect::Cycle)));
        dropped
    }
}
