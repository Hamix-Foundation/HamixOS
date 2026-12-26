use std::fmt;

pub const MASTER_FIELDS: usize = 10;
const GROUP_FIELDS: usize = 4;
const LONGEST_NAME: usize = 31;
pub const FIRST_FREE_ID: u32 = 1002;
const LAST_FREE_ID: u32 = 59_999;
pub const LOCK_MARK: &str = "*LOCKED*";
pub const NO_PASSWORD_LOGIN: &str = "*";
const HIDDEN_PASSWORD: &str = "*";
pub const NEVER: &str = "0";

#[derive(Debug, PartialEq, Eq)]
pub enum Fault {
    Malformed(&'static str, usize),
    BadName(String),
    BadField(&'static str),
    Exists(String),
    Missing(String),
    IdTaken(u32),
    NoFreeId,
    Protected(String),
    GroupInUse(String),
}

impl fmt::Display for Fault {
    fn fmt(&self, f: &mut fmt::Formatter) -> fmt::Result {
        match self {
            Self::Malformed(file, line) => write!(f, "{file} is malformed at line {line}"),
            Self::BadName(name) => write!(f, "{name:?} is not a valid name"),
            Self::BadField(what) => write!(f, "the {what} is not valid"),
            Self::Exists(name) => write!(f, "{name} already exists"),
            Self::Missing(name) => write!(f, "no such user or group: {name}"),
            Self::IdTaken(id) => write!(f, "the ID {id} is already used"),
            Self::NoFreeId => write!(f, "no free ID is left"),
            Self::Protected(name) => write!(f, "{name} is needed by the system"),
            Self::GroupInUse(user) => write!(f, "it is the login group of {user}"),
        }
    }
}

#[derive(Clone, Debug)]
pub struct Account {
    pub name: String,
    pub password: String,
    pub uid: u32,
    pub gid: u32,
    pub class: String,
    pub change: String,
    pub expire: String,
    pub gecos: String,
    pub home: String,
    pub shell: String,
}

#[derive(Clone, Debug)]
pub struct Group {
    pub name: String,
    pub password: String,
    pub gid: u32,
    pub members: Vec<String>,
}

enum Line<T> {
    Kept(String),
    Entry(T),
}

pub struct Database {
    accounts: Vec<Line<Account>>,
    groups: Vec<Line<Group>>,
}

pub fn valid_name(name: &str) -> Result<(), Fault> {
    let starts_well = name.starts_with(|c: char| c.is_ascii_alphabetic() || c == '_');
    let fits = name.len() <= LONGEST_NAME;
    let clean = name
        .chars()
        .all(|c| c.is_ascii_alphanumeric() || matches!(c, '_' | '-' | '.'));
    match starts_well && fits && clean {
        true => Ok(()),
        false => Err(Fault::BadName(name.to_string())),
    }
}

pub fn valid_text(what: &'static str, text: &str) -> Result<(), Fault> {
    match text.contains(':') || text.chars().any(char::is_control) {
        true => Err(Fault::BadField(what)),
        false => Ok(()),
    }
}

pub fn valid_path(what: &'static str, path: &str) -> Result<(), Fault> {
    valid_text(what, path)?;
    match path.starts_with('/') && !path.split('/').any(|part| part == "..") {
        true => Ok(()),
        false => Err(Fault::BadField(what)),
    }
}

impl Account {
    fn parse(line: &str) -> Option<Self> {
        let fields: Vec<&str> = line.split(':').collect();
        let &[name, password, uid, gid, class, change, expire, gecos, home, shell] = &fields[..] else {
            return None;
        };
        let text = str::to_string;
        Some(Self {
            name: text(name),
            password: text(password),
            uid: uid.parse().ok()?,
            gid: gid.parse().ok()?,
            class: text(class),
            change: text(change),
            expire: text(expire),
            gecos: text(gecos),
            home: text(home),
            shell: text(shell),
        })
    }

    pub fn master_line(&self) -> String {
        format!(
            "{}:{}:{}:{}:{}:{}:{}:{}:{}:{}",
            self.name,
            self.password,
            self.uid,
            self.gid,
            self.class,
            self.change,
            self.expire,
            self.gecos,
            self.home,
            self.shell
        )
    }

    fn public_line(&self) -> String {
        format!(
            "{}:{HIDDEN_PASSWORD}:{}:{}:{}:{}:{}",
            self.name, self.uid, self.gid, self.gecos, self.home, self.shell
        )
    }

    pub fn is_locked(&self) -> bool {
        self.password.starts_with(LOCK_MARK)
    }
}

impl Group {
    fn parse(line: &str) -> Option<Self> {
        let fields: Vec<&str> = line.split(':').collect();
        if fields.len() != GROUP_FIELDS {
            return None;
        }
        Some(Self {
            name: fields[0].to_string(),
            password: fields[1].to_string(),
            gid: fields[2].parse().ok()?,
            members: fields[3]
                .split(',')
                .filter(|member| !member.is_empty())
                .map(str::to_string)
                .collect(),
        })
    }

    pub fn line(&self) -> String {
        format!(
            "{}:{}:{}:{}",
            self.name,
            self.password,
            self.gid,
            self.members.join(",")
        )
    }
}

fn read_lines<T>(file: &'static str, text: &str, parse: impl Fn(&str) -> Option<T>) -> Result<Vec<Line<T>>, Fault> {
    text.lines()
        .enumerate()
        .map(|(at, line)| match line.is_empty() || line.starts_with('#') {
            true => Ok(Line::Kept(line.to_string())),
            false => parse(line).map(Line::Entry).ok_or(Fault::Malformed(file, at + 1)),
        })
        .collect()
}

fn write_lines<T>(lines: &[Line<T>], keeps_comments: bool, write: impl Fn(&T) -> String) -> String {
    lines
        .iter()
        .filter_map(|line| match line {
            Line::Entry(entry) => Some(write(entry) + "\n"),
            Line::Kept(text) => keeps_comments.then(|| format!("{text}\n")),
        })
        .collect()
}

fn entries<T>(lines: &[Line<T>]) -> impl Iterator<Item = &T> {
    lines.iter().filter_map(|line| match line {
        Line::Entry(entry) => Some(entry),
        Line::Kept(_) => None,
    })
}

fn entries_mut<T>(lines: &mut [Line<T>]) -> impl Iterator<Item = &mut T> {
    lines.iter_mut().filter_map(|line| match line {
        Line::Entry(entry) => Some(entry),
        Line::Kept(_) => None,
    })
}

fn drop_entries<T>(lines: &mut Vec<Line<T>>, doomed: impl Fn(&T) -> bool) {
    lines.retain(|line| !matches!(line, Line::Entry(entry) if doomed(entry)));
}

impl Database {
    pub fn parse(master: &str, groups: &str) -> Result<Self, Fault> {
        Ok(Self {
            accounts: read_lines("master.passwd", master, Account::parse)?,
            groups: read_lines("group", groups, Group::parse)?,
        })
    }

    pub fn master_text(&self) -> String {
        write_lines(&self.accounts, true, Account::master_line)
    }

    pub fn public_text(&self) -> String {
        write_lines(&self.accounts, false, Account::public_line)
    }

    pub fn group_text(&self) -> String {
        write_lines(&self.groups, true, Group::line)
    }

    pub fn accounts(&self) -> impl Iterator<Item = &Account> {
        entries(&self.accounts)
    }

    pub fn groups(&self) -> impl Iterator<Item = &Group> {
        entries(&self.groups)
    }

    pub fn account(&self, name: &str) -> Result<&Account, Fault> {
        self.accounts()
            .find(|a| a.name == name)
            .ok_or_else(|| Fault::Missing(name.to_string()))
    }

    pub fn account_mut(&mut self, name: &str) -> Result<&mut Account, Fault> {
        entries_mut(&mut self.accounts)
            .find(|a| a.name == name)
            .ok_or_else(|| Fault::Missing(name.to_string()))
    }

    pub fn group(&self, name: &str) -> Result<&Group, Fault> {
        self.groups()
            .find(|g| g.name == name)
            .ok_or_else(|| Fault::Missing(name.to_string()))
    }

    pub fn group_mut(&mut self, name: &str) -> Result<&mut Group, Fault> {
        entries_mut(&mut self.groups)
            .find(|g| g.name == name)
            .ok_or_else(|| Fault::Missing(name.to_string()))
    }

    pub fn group_named_or_numbered(&self, wanted: &str) -> Result<u32, Fault> {
        match self.group(wanted) {
            Ok(group) => Ok(group.gid),
            Err(missing) => {
                let gid = wanted.parse::<u32>().map_err(|_| missing)?;
                let is_known = self.groups().any(|g| g.gid == gid);
                is_known
                    .then_some(gid)
                    .ok_or_else(|| Fault::Missing(wanted.to_string()))
            }
        }
    }

    pub fn uid_is_free(&self, uid: u32) -> bool {
        self.accounts().all(|a| a.uid != uid)
    }

    pub fn gid_is_free(&self, gid: u32) -> bool {
        self.groups().all(|g| g.gid != gid)
    }

    pub fn next_uid(&self) -> Result<u32, Fault> {
        next_id(self.accounts().map(|a| a.uid))
    }

    pub fn next_gid(&self) -> Result<u32, Fault> {
        next_id(self.groups().map(|g| g.gid))
    }

    pub fn add_account(&mut self, account: Account) -> Result<(), Fault> {
        valid_name(&account.name)?;
        if self.account(&account.name).is_ok() {
            return Err(Fault::Exists(account.name));
        }
        if !self.uid_is_free(account.uid) {
            return Err(Fault::IdTaken(account.uid));
        }
        self.accounts.push(Line::Entry(account));
        Ok(())
    }

    pub fn add_group(&mut self, group: Group) -> Result<(), Fault> {
        valid_name(&group.name)?;
        if self.group(&group.name).is_ok() {
            return Err(Fault::Exists(group.name));
        }
        if !self.gid_is_free(group.gid) {
            return Err(Fault::IdTaken(group.gid));
        }
        self.groups.push(Line::Entry(group));
        Ok(())
    }

    pub fn add_login_group(&mut self, name: &str, uid: u32) -> Result<u32, Fault> {
        let gid = match self.gid_is_free(uid) {
            true => uid,
            false => self.next_gid()?,
        };
        self.add_group(Group {
            name: name.to_string(),
            password: NO_PASSWORD_LOGIN.to_string(),
            gid,
            members: Vec::new(),
        })?;
        Ok(gid)
    }

    pub fn remove_account(&mut self, name: &str) -> Result<Account, Fault> {
        let account = self.account(name)?.clone();
        if account.uid == 0 {
            return Err(Fault::Protected(name.to_string()));
        }
        drop_entries(&mut self.accounts, |a| a.name == name);
        entries_mut(&mut self.groups).for_each(|g| g.members.retain(|member| member != name));
        let is_shared = self.accounts().any(|a| a.gid == account.gid);
        drop_entries(&mut self.groups, |g| {
            g.name == name && g.gid == account.gid && g.members.is_empty() && !is_shared
        });
        Ok(account)
    }

    pub fn remove_group(&mut self, name: &str) -> Result<(), Fault> {
        let gid = self.group(name)?.gid;
        if gid == 0 {
            return Err(Fault::Protected(name.to_string()));
        }
        if let Some(user) = self.accounts().find(|a| a.gid == gid) {
            return Err(Fault::GroupInUse(user.name.clone()));
        }
        drop_entries(&mut self.groups, |g| g.name == name);
        Ok(())
    }

    pub fn rename_account(&mut self, from: &str, to: &str) -> Result<(), Fault> {
        valid_name(to)?;
        if self.account(to).is_ok() {
            return Err(Fault::Exists(to.to_string()));
        }
        self.account_mut(from)?.name = to.to_string();
        entries_mut(&mut self.groups)
            .flat_map(|g| g.members.iter_mut())
            .filter(|member| *member == from)
            .for_each(|member| *member = to.to_string());
        Ok(())
    }

    pub fn rename_group(&mut self, from: &str, to: &str) -> Result<(), Fault> {
        valid_name(to)?;
        if self.group(to).is_ok() {
            return Err(Fault::Exists(to.to_string()));
        }
        self.group_mut(from)?.name = to.to_string();
        Ok(())
    }

    pub fn set_extra_groups(&mut self, user: &str, wanted: &[String]) -> Result<(), Fault> {
        for name in wanted {
            self.group(name)?;
        }
        for group in entries_mut(&mut self.groups) {
            group.members.retain(|member| member != user);
            if wanted.contains(&group.name) {
                group.members.push(user.to_string());
            }
        }
        Ok(())
    }

    pub fn known_members(&self, names: &[String]) -> Result<Vec<String>, Fault> {
        let mut members: Vec<String> = Vec::new();
        for name in names {
            self.account(name)?;
            if !members.contains(name) {
                members.push(name.clone());
            }
        }
        Ok(members)
    }
}

fn next_id(used: impl Iterator<Item = u32>) -> Result<u32, Fault> {
    let highest = used.filter(|id| (FIRST_FREE_ID..=LAST_FREE_ID).contains(id)).max();
    match highest.map_or(FIRST_FREE_ID, |id| id + 1) {
        id if id <= LAST_FREE_ID => Ok(id),
        _ => Err(Fault::NoFreeId),
    }
}

const DAY: i64 = 86_400;

pub fn moment(text: &str, now: i64) -> Result<String, Fault> {
    let bad = Fault::BadField("date");
    let Some(offset) = text.strip_prefix('+') else {
        return match text.parse::<i64>() {
            Ok(seconds) if seconds >= 0 => Ok(seconds.to_string()),
            _ => Err(bad),
        };
    };
    let digits = offset.trim_end_matches(|c: char| c.is_ascii_alphabetic());
    let unit = match &offset[digits.len()..] {
        "m" => 60,
        "h" => 3600,
        "" | "d" => DAY,
        "w" => 7 * DAY,
        "y" => 365 * DAY,
        _ => return Err(bad),
    };
    let count: u32 = digits.parse().map_err(|_| Fault::BadField("date"))?;
    i64::from(count)
        .checked_mul(unit)
        .and_then(|seconds| seconds.checked_add(now))
        .map(|seconds| seconds.to_string())
        .ok_or(bad)
}
