use alloc::string::{String, ToString};
use alloc::vec::Vec;

use hxabi::start::{MAX_NAMES, is_valid_name};

const DEFAULT_QUOTA_MIB: usize = 64;
const MAX_QUOTA_MIB: usize = 1 << 20;
const MIB: usize = 1 << 20;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Idle {
    Wait,
    PowerOff,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Role {
    Provides,
    Uses,
    Holds,
}

pub const ASID_POOL_NAME: &str = "/cap/asid";
pub const DEBUG_CONTROL_NAME: &str = "/cap/debug";
pub const INITRD_SERVICE: &str = "/svc/initrd";
pub const PLATFORM_SERVICE: &str = "/svc/platform";
pub const POWER_SERVICE: &str = "/svc/power";
const ROOT_SERVICES: [&str; 3] = [INITRD_SERVICE, PLATFORM_SERVICE, POWER_SERVICE];
const PRIVILEGED: [&str; 3] = [ASID_POOL_NAME, DEBUG_CONTROL_NAME, PLATFORM_SERVICE];
const NAME_MARKERS: [char; 3] = ['<', '>', '!'];

pub struct NameSpec {
    pub name: String,
    pub role: Role,
}

pub struct ProgramSpec {
    pub args: Vec<String>,
    pub names: Vec<NameSpec>,
    pub memory_bits: u8,
    pub quota: Option<usize>,
}

const MEMORY_MARKER: char = '@';
const QUOTA_MARKER: char = '%';
const UNLIMITED_QUOTA: &str = "*";
const MIB_BITS: u32 = 20;
const MEMORY_BITS: core::ops::RangeInclusive<u8> = 21..=28;

fn memory_bits(mib: &str) -> Result<u8, ConfigError> {
    let mib: usize = mib.parse().map_err(|_| ConfigError::Memory)?;
    let bits = mib
        .checked_next_power_of_two()
        .ok_or(ConfigError::Memory)?
        .trailing_zeros()
        + MIB_BITS;
    u8::try_from(bits)
        .ok()
        .filter(|b| mib > 0 && MEMORY_BITS.contains(b))
        .ok_or(ConfigError::Memory)
}

fn quota_bytes(mib: &str) -> Result<usize, ConfigError> {
    if mib == UNLIMITED_QUOTA {
        return Ok(usize::MAX);
    }
    mib.parse::<usize>()
        .ok()
        .filter(|&m| m > 0 && m <= MAX_QUOTA_MIB)
        .map(|m| m * MIB)
        .ok_or(ConfigError::Quota)
}

pub struct Config {
    pub groups: Vec<Vec<ProgramSpec>>,
    pub quota: usize,
    pub idle: Idle,
    pub vital: Vec<String>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ConfigError {
    Quota,
    Idle,
    EmptyProgram,
    Name,
    TooManyNames,
    DuplicateName,
    Memory,
}

impl Config {
    pub fn uses(&self, name: &str) -> bool {
        self.groups
            .iter()
            .flatten()
            .flat_map(|p| &p.names)
            .any(|n| n.name == name)
    }
}

pub fn parse(cmdline: &str) -> Result<Config, ConfigError> {
    let mut config = Config {
        groups: Vec::new(),
        quota: DEFAULT_QUOTA_MIB * MIB,
        idle: Idle::Wait,
        vital: Vec::new(),
    };
    for arg in cmdline.split_ascii_whitespace() {
        if let Some(list) = arg.strip_prefix("hxroot.start=") {
            for group in list.split(';') {
                config.groups.push(parse_group(group)?);
            }
        } else if let Some(mib) = arg.strip_prefix("hxroot.quota=") {
            config.quota = quota_bytes(mib)?;
        } else if let Some(list) = arg.strip_prefix("hxroot.vital=") {
            for name in list.split(',') {
                if !is_valid_name(name.as_bytes()) {
                    return Err(ConfigError::Name);
                }
                config.vital.push(name.to_string());
            }
        } else if let Some(idle) = arg.strip_prefix("hxroot.idle=") {
            config.idle = match idle {
                "wait" => Idle::Wait,
                "poweroff" => Idle::PowerOff,
                _ => return Err(ConfigError::Idle),
            };
        }
    }
    Ok(config)
}

fn parse_group(group: &str) -> Result<Vec<ProgramSpec>, ConfigError> {
    group.split(',').map(parse_program).collect()
}

fn parse_program(program: &str) -> Result<ProgramSpec, ConfigError> {
    let split = program.find(NAME_MARKERS).unwrap_or(program.len());
    let (command, namespace) = program.split_at(split);
    let mut args: Vec<String> = command.split(':').map(ToString::to_string).collect();
    if args.first().is_none_or(String::is_empty) {
        return Err(ConfigError::EmptyProgram);
    }
    let quota = match args[0].split_once(QUOTA_MARKER) {
        Some((path, mib)) => {
            let bytes = quota_bytes(mib)?;
            args[0] = path.to_string();
            Some(bytes)
        }
        None => None,
    };
    let memory_bits = match args[0].split_once(MEMORY_MARKER) {
        Some((path, mib)) => {
            let bits = memory_bits(mib)?;
            args[0] = path.to_string();
            bits
        }
        None => hxspawn::SERVER_MEMORY_BITS,
    };
    if args[0].is_empty() {
        return Err(ConfigError::EmptyProgram);
    }
    let mut names: Vec<NameSpec> = Vec::new();
    let mut rest = namespace;
    while let Some(marker) = rest.chars().next() {
        let tail = &rest[1..];
        let end = tail.find(NAME_MARKERS).unwrap_or(tail.len());
        let name = &tail[..end];
        rest = &tail[end..];
        if !is_valid_name(name.as_bytes()) {
            return Err(ConfigError::Name);
        }
        if names.iter().any(|n| n.name == name) {
            return Err(ConfigError::DuplicateName);
        }
        let role = match marker {
            '>' => Role::Provides,
            '<' => Role::Uses,
            _ => Role::Holds,
        };
        if (role == Role::Holds) != PRIVILEGED.contains(&name)
            || (role == Role::Provides && ROOT_SERVICES.contains(&name))
        {
            return Err(ConfigError::Name);
        }
        names.push(NameSpec {
            name: name.to_string(),
            role,
        });
    }
    match names.len() <= MAX_NAMES {
        true => Ok(ProgramSpec {
            args,
            names,
            memory_bits,
            quota,
        }),
        false => Err(ConfigError::TooManyNames),
    }
}
