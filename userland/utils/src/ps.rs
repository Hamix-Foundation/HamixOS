use std::io::Write;

use hxposix::priority::Scope;
use hxposix::system::{self, PROCESS_STOPPED, PROCESS_ZOMBIE, ProcessEntry};
use hxposix::user;

use crate::util::{self, Flags, Status, Tool};

const STATE_RUNNING: u8 = 2;
const DEFAULT_FIELDS: [Field; 4] = [Field::Pid, Field::State, Field::Time, Field::Arguments];

struct Column {
    field: Field,
    header: String,
}

impl Column {
    fn standard(field: Field) -> Self {
        Self {
            field,
            header: field.header().to_string(),
        }
    }
}
const USER_FIELDS: [Field; 8] = [
    Field::User,
    Field::Pid,
    Field::Cpu,
    Field::Rss,
    Field::State,
    Field::Time,
    Field::Ppid,
    Field::Arguments,
];
const KIB: u64 = 1024;
const US_PER_SECOND: u64 = 1_000_000;

#[derive(Clone, Copy, PartialEq, Eq)]
enum Field {
    Pid,
    Ppid,
    User,
    Uid,
    State,
    Time,
    Rss,
    Cpu,
    Niceness,
    Command,
    Arguments,
}

impl Field {
    fn parse(name: &str) -> Option<Self> {
        Some(match name {
            "pid" => Self::Pid,
            "ppid" => Self::Ppid,
            "user" => Self::User,
            "uid" => Self::Uid,
            "stat" | "state" => Self::State,
            "time" | "cputime" => Self::Time,
            "rss" => Self::Rss,
            "%cpu" | "pcpu" => Self::Cpu,
            "nice" | "ni" => Self::Niceness,
            "comm" => Self::Command,
            "command" | "args" => Self::Arguments,
            _ => return None,
        })
    }

    fn header(self) -> &'static str {
        match self {
            Self::Pid => "PID",
            Self::Ppid => "PPID",
            Self::User => "USER",
            Self::Uid => "UID",
            Self::State => "STAT",
            Self::Time => "TIME",
            Self::Rss => "RSS",
            Self::Cpu => "%CPU",
            Self::Niceness => "NI",
            Self::Command | Self::Arguments => "COMMAND",
        }
    }

    fn right_aligned(self) -> bool {
        matches!(
            self,
            Self::Pid | Self::Ppid | Self::Uid | Self::Rss | Self::Cpu | Self::Time | Self::Niceness
        )
    }

    fn value(self, p: &ProcessEntry, uptime_us: u64) -> String {
        match self {
            Self::Pid => pid_text(p),
            Self::Ppid => p.parent.to_string(),
            Self::User => util::user_name(p.uid),
            Self::Uid => p.uid.to_string(),
            Self::State => state_text(p.state).to_string(),
            Self::Time => {
                let seconds = p.runtime_us / US_PER_SECOND;
                format!(
                    "{}:{:02}.{:02}",
                    seconds / 60,
                    seconds % 60,
                    p.runtime_us % US_PER_SECOND / 10_000
                )
            }
            Self::Rss => (p.memory / KIB).to_string(),
            Self::Cpu => match uptime_us {
                0 => String::from("0.0"),
                total => format!("{:.1}", p.runtime_us as f64 * 100.0 / total as f64),
            },
            Self::Niceness => match hxposix::priority::of(Scope::Process(p.pid as u32)) {
                Ok(niceness) if !p.system => niceness.to_string(),
                _ => String::from("-"),
            },
            Self::Command => p.command.clone(),
            Self::Arguments => match system::command_line(p.pid) {
                Ok(words) if !p.system && !words.is_empty() => words.join(" "),
                _ => p.command.clone(),
            },
        }
    }
}

fn pid_text(p: &ProcessEntry) -> String {
    match p.system {
        true => String::from("-"),
        false => p.pid.to_string(),
    }
}

fn state_text(state: u8) -> &'static str {
    match state {
        PROCESS_STOPPED => "T",
        PROCESS_ZOMBIE => "Z",
        STATE_RUNNING => "R",
        _ => "S",
    }
}

fn columns_of(lists: &[String]) -> Result<Vec<Column>, String> {
    let mut columns = Vec::new();
    for list in lists {
        let (names, renamed) = match list.split_once('=') {
            Some((names, header)) => (names, Some(header)),
            None => (list.as_str(), None),
        };
        let fields: Vec<&str> = names.split([',', ' ']).filter(|n| !n.is_empty()).collect();
        for (i, name) in fields.iter().enumerate() {
            let field = Field::parse(name).ok_or_else(|| format!("{name}: keyword not found"))?;
            let header = match (renamed, i + 1 == fields.len()) {
                (Some(h), true) => h.to_string(),
                _ => field.header().to_string(),
            };
            columns.push(Column { field, header });
        }
    }
    Ok(columns)
}

fn bsd_style(args: &[String]) -> Vec<String> {
    match args.first() {
        Some(first) if !first.starts_with('-') && first.chars().all(|c| "auxwj".contains(c)) => {
            let mut converted = vec![format!("-{first}")];
            converted.extend(args[1..].iter().cloned());
            converted
        }
        _ => args.to_vec(),
    }
}

fn pids_of(values: &[String]) -> Result<Vec<i32>, String> {
    values
        .iter()
        .flat_map(|v| v.split(','))
        .map(|p| p.parse().map_err(|_| format!("{p}: invalid process id")))
        .collect()
}

fn uids_of(values: &[String]) -> Result<Vec<u32>, String> {
    values
        .iter()
        .flat_map(|v| v.split(','))
        .map(|name| match name.parse() {
            Ok(uid) => Ok(uid),
            Err(_) => user::by_name(name)
                .map(|u| u.uid)
                .ok_or_else(|| format!("{name}: no such user")),
        })
        .collect()
}

struct Selection {
    everyone: bool,
    with_system: bool,
    pids: Vec<i32>,
    uids: Vec<u32>,
}

impl Selection {
    fn keeps(&self, p: &ProcessEntry) -> bool {
        if !self.pids.is_empty() {
            return self.pids.contains(&p.pid) && !p.system;
        }
        if !self.uids.is_empty() {
            return self.uids.contains(&p.uid);
        }
        if p.system {
            return self.with_system;
        }
        self.everyone || p.uid == user::uid()
    }
}

fn plan(args: &[String]) -> Result<(Selection, Vec<Column>), String> {
    let flags = Flags::parse(&bsd_style(args), "AaejuwxXo:p:U:")?;
    let selection = Selection {
        everyone: flags.has('a') || flags.has('A') || flags.has('e'),
        with_system: flags.has('x') || flags.has('A') || flags.has('e'),
        pids: pids_of(flags.values('p'))?,
        uids: uids_of(flags.values('U'))?,
    };
    let columns = match (flags.values('o').is_empty(), flags.has('u')) {
        (false, _) => columns_of(flags.values('o'))?,
        (true, true) => USER_FIELDS.into_iter().map(Column::standard).collect(),
        (true, false) => DEFAULT_FIELDS.into_iter().map(Column::standard).collect(),
    };
    Ok((selection, columns))
}

pub fn ps(tool: &mut Tool, args: &[String]) -> Status {
    let (selection, columns) = match plan(args) {
        Ok(planned) => planned,
        Err(e) => {
            tool.warn(e);
            return tool.usage("[-AaeuxX] [-o fields] [-p pid[,pid...]] [-U user[,user...]]");
        }
    };
    let processes = match system::processes() {
        Ok(list) => list,
        Err(e) => {
            tool.warn(e.describe());
            return 1;
        }
    };
    let uptime_us = system::uptime_ms().unwrap_or(0) * 1000;
    let mut chosen: Vec<&ProcessEntry> = processes.iter().filter(|p| selection.keeps(p)).collect();
    chosen.sort_by_key(|p| (p.system, p.pid));
    let rows: Vec<Vec<String>> = chosen
        .iter()
        .map(|p| columns.iter().map(|c| c.field.value(p, uptime_us)).collect())
        .collect();
    let widths: Vec<usize> = columns
        .iter()
        .enumerate()
        .map(|(i, c)| {
            rows.iter()
                .map(|r| r[i].len())
                .chain([c.header.len()])
                .max()
                .unwrap_or(0)
        })
        .collect();
    let mut out = util::output();
    let header: Vec<String> = columns.iter().map(|c| c.header.clone()).collect();
    let shows_header = header.iter().any(|h| !h.is_empty());
    let table = shows_header.then_some(&header).into_iter().chain(&rows);
    for row in table {
        let cells: Vec<String> = row
            .iter()
            .zip(&columns)
            .zip(&widths)
            .enumerate()
            .map(
                |(i, ((cell, column), &width))| match (column.field.right_aligned(), i + 1 == columns.len()) {
                    (true, _) => format!("{cell:>width$}"),
                    (false, true) => cell.clone(),
                    (false, false) => format!("{cell:<width$}"),
                },
            )
            .collect();
        let _ = writeln!(out, "{}", cells.join(" "));
    }
    util::finish(&mut out, tool)
}
