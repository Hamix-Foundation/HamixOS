use std::ops::RangeInclusive;

pub const PRIORITIES_RANGE: RangeInclusive<usize> = 16..=256;
pub const ROOT_CNODE_BITS_RANGE: RangeInclusive<usize> = 10..=16;
pub const DOMAINS_RANGE: RangeInclusive<usize> = 1..=16;
pub const TRACE_BUFFER_MAX: usize = 1 << 16;
pub const ENV: &str = "MICROHX_CONFIG";

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Config {
    pub debug_syscalls: bool,
    pub priorities: usize,
    pub root_cnode_bits: usize,
    pub trace_buffer: usize,
    pub domains: usize,
    pub coverage: bool,
    pub panic_screen: bool,
}

impl Config {
    pub const DEFAULT: Config = Config {
        debug_syscalls: true,
        priorities: 256,
        root_cnode_bits: 12,
        trace_buffer: 4096,
        domains: 4,
        coverage: false,
        panic_screen: true,
    };

    pub fn parse(text: &str) -> Result<Config, String> {
        let mut config = Config::DEFAULT;
        let mut seen: Vec<&str> = Vec::new();
        for (index, raw) in text.lines().enumerate() {
            let line = raw.trim();
            if line.is_empty() || line.starts_with('#') {
                continue;
            }
            let at = |msg: String| format!("line {}: {msg}", index + 1);
            let (key, value) = line
                .split_once('=')
                .ok_or_else(|| at("expected `key = value`".into()))?;
            let (key, value) = (key.trim(), value.trim());
            if seen.contains(&key) {
                return Err(at(format!("`{key}` is set twice")));
            }
            seen.push(key);
            match key {
                "debug_syscalls" => config.debug_syscalls = parse_bool(value).map_err(at)?,
                "priorities" => config.priorities = parse_in(value, PRIORITIES_RANGE).map_err(at)?,
                "root_cnode_bits" => config.root_cnode_bits = parse_in(value, ROOT_CNODE_BITS_RANGE).map_err(at)?,
                "trace_buffer" => config.trace_buffer = parse_trace(value).map_err(at)?,
                "domains" => config.domains = parse_in(value, DOMAINS_RANGE).map_err(at)?,
                "coverage" => config.coverage = parse_bool(value).map_err(at)?,
                "panic_screen" => config.panic_screen = parse_bool(value).map_err(at)?,
                _ => return Err(at(format!("unknown key `{key}`"))),
            }
        }
        if config.coverage && !config.debug_syscalls {
            return Err("`coverage` needs `debug_syscalls = true` to be read".into());
        }
        if config.trace_buffer != 0 && !config.debug_syscalls {
            return Err("`trace_buffer` needs `debug_syscalls = true` to be read".into());
        }
        Ok(config)
    }

    pub fn describe(&self) -> String {
        let trace = match self.trace_buffer {
            0 => "no trace".to_string(),
            n => format!("trace {n} events"),
        };
        format!(
            "debug syscalls {}, {} priorities, root CNode 2^{} slots, {trace}, {} domain(s){}{}",
            if self.debug_syscalls { "on" } else { "off" },
            self.priorities,
            self.root_cnode_bits,
            self.domains,
            if self.coverage { ", edge coverage" } else { "" },
            if self.panic_screen { ", panic screen" } else { "" }
        )
    }
}

fn parse_bool(value: &str) -> Result<bool, String> {
    match value {
        "true" | "yes" | "on" => Ok(true),
        "false" | "no" | "off" => Ok(false),
        _ => Err(format!("`{value}` is not a boolean")),
    }
}

fn parse_trace(value: &str) -> Result<usize, String> {
    match value.parse::<usize>() {
        Ok(n) if n == 0 || (n.is_power_of_two() && n <= TRACE_BUFFER_MAX) => Ok(n),
        _ => Err(format!("`{value}` is not 0 or a power of two up to {TRACE_BUFFER_MAX}")),
    }
}

fn parse_in(value: &str, range: RangeInclusive<usize>) -> Result<usize, String> {
    match value.parse::<usize>() {
        Ok(n) if range.contains(&n) => Ok(n),
        _ => Err(format!(
            "`{value}` is not a number in {}..={}",
            range.start(),
            range.end()
        )),
    }
}
