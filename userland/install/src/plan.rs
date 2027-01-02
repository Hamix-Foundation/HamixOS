use alloc::format;
use alloc::string::{String, ToString};
use alloc::vec::Vec;
use core::fmt;

use hxparts::{Kind, PartError, Range, Scheme};

use crate::wire;

const NAME_MOST: usize = 31;
const HOST_MOST: usize = 63;
const PASSWORD_LEAST: usize = 6;
const PASSWORD_MOST: usize = 128;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PlanError {
    Malformed,
    Name,
    Host,
    ShortPassword,
    LongPassword,
    DiskPassword,
    Missing(Kind),
    Twice(Kind),
    TooSmall(Kind),
    DiskTooSmall,
    NoTable,
    Part(PartError),
}

impl From<PartError> for PlanError {
    fn from(e: PartError) -> Self {
        Self::Part(e)
    }
}

impl fmt::Display for PlanError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let what = |kind: &Kind| wire::kind_name(*kind);
        match self {
            Self::Malformed => f.write_str("the installation plan is damaged"),
            Self::Name => f.write_str("a user name has up to 31 of a-z, 0-9, _ and -, and starts with a letter"),
            Self::Host => f.write_str("a computer name has letters, digits and - between them"),
            Self::ShortPassword => f.write_str("the password needs at least 6 characters"),
            Self::LongPassword => f.write_str("the password is longer than 128 characters"),
            Self::DiskPassword => f.write_str("the disk password needs 8 to 128 English letters, digits and signs"),
            Self::Missing(kind) => write!(f, "choose a {} partition", what(kind)),
            Self::Twice(kind) => write!(f, "there must be only one {} partition", what(kind)),
            Self::TooSmall(kind) => write!(f, "the {} partition is too small", what(kind)),
            Self::DiskTooSmall => f.write_str("the disk is too small"),
            Self::NoTable => f.write_str("the disk has no partition table, create one first"),
            Self::Part(PartError::Occupied) => f.write_str("the place on the disk is taken"),
            Self::Part(PartError::Full) => f.write_str("the partition table has no room for another partition"),
            Self::Part(PartError::TooLarge) => f.write_str("the disk is too large for an MBR table, use GPT"),
            Self::Part(PartError::NotFound) => f.write_str("the partition does not exist any more"),
            Self::Part(PartError::Damaged) => f.write_str("the partition table is damaged"),
            Self::Part(PartError::Disk(_)) => f.write_str("the disk cannot be read or written"),
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct NewPart {
    pub kind: Kind,
    pub range: Range,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Layout {
    Whole {
        swap: u64,
    },
    Manual {
        label: Option<Scheme>,
        removed: Vec<u32>,
        created: Vec<NewPart>,
    },
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Person {
    pub name: String,
    pub password: String,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Plan {
    pub disk: u32,
    pub layout: Layout,
    pub host: String,
    pub person: Person,
    pub disk_password: Option<String>,
}

pub fn check_name(name: &str) -> Result<(), PlanError> {
    let is_plain = |c: char| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '_' || c == '-';
    let starts_well = name.starts_with(|c: char| c.is_ascii_lowercase() || c == '_');
    let is_good = starts_well && name.chars().all(is_plain) && name.len() <= NAME_MOST;
    is_good.then_some(()).ok_or(PlanError::Name)
}

pub fn check_host(name: &str) -> Result<(), PlanError> {
    let is_plain = |c: char| c.is_ascii_alphanumeric() || c == '-';
    let is_good = (1..=HOST_MOST).contains(&name.len())
        && name.chars().all(is_plain)
        && !name.starts_with('-')
        && !name.ends_with('-');
    is_good.then_some(()).ok_or(PlanError::Host)
}

pub fn check_password(password: &str) -> Result<(), PlanError> {
    match password.chars().count() {
        0..PASSWORD_LEAST => Err(PlanError::ShortPassword),
        _ if password.len() > PASSWORD_MOST => Err(PlanError::LongPassword),
        _ if password.contains(char::is_control) => Err(PlanError::Malformed),
        _ => Ok(()),
    }
}

pub fn check_disk_password(password: &str) -> Result<(), PlanError> {
    hxvault::check_password(password).map_err(|_| PlanError::DiskPassword)
}

impl Plan {
    pub fn check(&self) -> Result<(), PlanError> {
        check_host(&self.host)?;
        check_name(&self.person.name)?;
        check_password(&self.person.password)?;
        self.disk_password.as_deref().map_or(Ok(()), check_disk_password)
    }

    pub fn render(&self) -> String {
        let mut text = format!("disk {}\n", self.disk);
        match &self.layout {
            Layout::Whole { swap } => text += &format!("whole {swap}\n"),
            Layout::Manual {
                label,
                removed,
                created,
            } => {
                text += "manual\n";
                if let Some(scheme) = label {
                    text += &format!("label {}\n", wire::scheme_name(*scheme));
                }
                for number in removed {
                    text += &format!("remove {number}\n");
                }
                for NewPart { kind, range } in created {
                    text += &format!("create {} {} {}\n", wire::kind_name(*kind), range.start, range.sectors);
                }
            }
        }
        text += &format!(
            "host {}\nuser {}\npassword {}\n",
            self.host, self.person.name, self.person.password
        );
        if let Some(password) = &self.disk_password {
            text += &format!("encrypt {password}\n");
        }
        text += "end\n";
        text
    }

    pub fn parse(text: &str) -> Result<Self, PlanError> {
        Self::read(text).ok_or(PlanError::Malformed)
    }

    fn read(text: &str) -> Option<Self> {
        let (mut disk, mut layout) = (None, None);
        let (mut host, mut person, mut disk_password) = (String::new(), Person::default(), None);
        for line in text.lines() {
            let (word, rest) = line.split_once(' ').unwrap_or((line, ""));
            match word {
                "disk" => disk = Some(rest.parse().ok()?),
                "whole" => {
                    layout = Some(Layout::Whole {
                        swap: rest.parse().ok()?,
                    });
                }
                "manual" => {
                    layout = Some(Layout::Manual {
                        label: None,
                        removed: Vec::new(),
                        created: Vec::new(),
                    });
                }
                "label" | "remove" | "create" => change(layout.as_mut()?, word, rest)?,
                "host" => host = rest.to_string(),
                "user" => person.name = rest.to_string(),
                "password" => person.password = rest.to_string(),
                "encrypt" => disk_password = Some(rest.to_string()),
                "end" => {
                    return Some(Self {
                        disk: disk?,
                        layout: layout?,
                        host,
                        person,
                        disk_password,
                    });
                }
                _ => return None,
            }
        }
        None
    }
}

fn change(layout: &mut Layout, word: &str, rest: &str) -> Option<()> {
    let Layout::Manual {
        label,
        removed,
        created,
    } = layout
    else {
        return None;
    };
    let mut words = rest.split(' ');
    match word {
        "label" => *label = Some(wire::scheme(words.next()?)?),
        "remove" => removed.push(words.next()?.parse().ok()?),
        _ => created.push(NewPart {
            kind: wire::kind(words.next()?)?,
            range: wire::range(&mut words)?,
        }),
    }
    Some(())
}
