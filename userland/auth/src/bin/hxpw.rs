use std::os::unix::fs::{DirBuilderExt, MetadataExt};
use std::path::Path;

use hxauth::accounts::{self, AccountError};
use hxauth::database::{self, Account, Database, Fault, Group, LOCK_MARK, NEVER, NO_PASSWORD_LOGIN};
use hxposix::sessions::{self, Journal, Session};
use hxposix::system::{Severity, log_authentication};
use hxposix::{process, user};

const DEFAULT_SHELL: &str = "/bin/sh";
const HOMES: &str = "/home";
const HOME_MODE: u32 = 0o750;
const USAGE: &str = "usage: pw useradd|usermod name [-u uid] [-g group] [-G groups] [-c comment] [-d home] [-m]
                             [-s shell] [-e expire] [-p change] [-l new-name]
       pw userdel name [-r]
       pw usershow name | -a
       pw lock|unlock name
       pw groupadd|groupmod name [-g gid] [-M members] [-m add] [-d remove] [-l new-name]
       pw groupdel name
       pw groupshow name | -a
       pw usernext | groupnext";
const HOUR: i64 = 3600;
const MINUTE: i64 = 60;

struct Arguments {
    name: Option<String>,
    options: Vec<(char, String)>,
}

fn stop(message: &str) -> ! {
    hxauth::fail("pw", message)
}

fn usage() -> ! {
    eprintln!("{USAGE}");
    process::exit_now(64)
}

impl Arguments {
    fn parse(args: &[String], valued: &str, flags: &str) -> Self {
        let mut parsed = Self {
            name: None,
            options: Vec::new(),
        };
        let mut rest = args.iter();
        while let Some(arg) = rest.next() {
            let mut letters = arg.strip_prefix('-').unwrap_or_default().chars();
            match (letters.next(), letters.next()) {
                (Some(option), None) if valued.contains(option) => match rest.next() {
                    Some(value) => parsed.options.push((option, value.clone())),
                    None => usage(),
                },
                (Some(option), None) if flags.contains(option) => parsed.options.push((option, String::new())),
                (None, _) if !arg.is_empty() && arg != "-" && parsed.name.is_none() => parsed.name = Some(arg.clone()),
                _ => usage(),
            }
        }
        parsed
    }

    fn value(&self, option: char) -> Option<&str> {
        self.options
            .iter()
            .rev()
            .find(|(name, _)| *name == option)
            .map(|(_, value)| value.as_str())
    }

    fn has(&self, option: char) -> bool {
        self.value(option).is_some()
    }

    fn list(&self, option: char) -> Option<Vec<String>> {
        self.value(option).map(|value| {
            value
                .split(',')
                .filter(|part| !part.is_empty())
                .map(str::to_string)
                .collect()
        })
    }

    fn number(&self, option: char) -> Result<Option<u32>, Fault> {
        self.value(option)
            .map(|value| value.parse().map_err(|_| Fault::BadField("ID")))
            .transpose()
    }

    fn named(&self) -> &str {
        match &self.name {
            Some(name) => name,
            None => usage(),
        }
    }
}

fn apply(account: &mut Account, args: &Arguments) -> Result<(), Fault> {
    if let Some(comment) = args.value('c') {
        database::valid_text("comment", comment)?;
        account.gecos = comment.to_string();
    }
    if let Some(home) = args.value('d') {
        database::valid_path("home directory", home)?;
        account.home = home.to_string();
    }
    if let Some(shell) = args.value('s') {
        database::valid_path("shell", shell)?;
        account.shell = shell.to_string();
    }
    if let Some(expire) = args.value('e') {
        account.expire = database::moment(expire, accounts::now())?;
    }
    if let Some(change) = args.value('p') {
        account.change = database::moment(change, accounts::now())?;
    }
    Ok(())
}

fn login_group(database: &mut Database, name: &str, uid: u32, wanted: Option<&str>) -> Result<u32, Fault> {
    if let Some(wanted) = wanted {
        return database.group_named_or_numbered(wanted);
    }
    let gid = match database.gid_is_free(uid) {
        true => uid,
        false => database.next_gid()?,
    };
    database.add_group(Group {
        name: name.to_string(),
        password: NO_PASSWORD_LOGIN.to_string(),
        gid,
        members: Vec::new(),
    })?;
    Ok(gid)
}

fn add_user(database: &mut Database, args: &Arguments) -> Result<Account, Fault> {
    let name = args.named();
    database::valid_name(name)?;
    if database.account(name).is_ok() {
        return Err(Fault::Exists(name.to_string()));
    }
    let uid = args.number('u')?.map_or_else(|| database.next_uid(), Ok)?;
    let mut account = Account {
        name: name.to_string(),
        password: NO_PASSWORD_LOGIN.to_string(),
        uid,
        gid: 0,
        class: String::new(),
        change: NEVER.to_string(),
        expire: NEVER.to_string(),
        gecos: String::new(),
        home: format!("{HOMES}/{name}"),
        shell: DEFAULT_SHELL.to_string(),
    };
    apply(&mut account, args)?;
    account.gid = login_group(database, name, uid, args.value('g'))?;
    database.add_account(account.clone())?;
    if let Some(groups) = args.list('G') {
        database.set_extra_groups(name, &groups)?;
    }
    Ok(account)
}

fn modify_user(database: &mut Database, args: &Arguments) -> Result<Account, Fault> {
    let mut name = args.named().to_string();
    let current = database.account(&name)?.clone();
    if let Some(uid) = args.number('u')?
        && uid != current.uid
    {
        if current.uid == 0 {
            return Err(Fault::Protected(name));
        }
        if !database.uid_is_free(uid) {
            return Err(Fault::IdTaken(uid));
        }
        database.account_mut(&name)?.uid = uid;
    }
    if let Some(group) = args.value('g') {
        let gid = database.group_named_or_numbered(group)?;
        database.account_mut(&name)?.gid = gid;
    }
    apply(database.account_mut(&name)?, args)?;
    if let Some(groups) = args.list('G') {
        database.set_extra_groups(&name, &groups)?;
    }
    if let Some(renamed) = args.value('l') {
        if current.uid == 0 {
            return Err(Fault::Protected(name));
        }
        database.rename_account(&name, renamed)?;
        name = renamed.to_string();
    }
    database.account(&name).cloned()
}

fn set_lock(database: &mut Database, name: &str, is_locked: bool) -> Result<(), Fault> {
    let account = database.account_mut(name)?;
    match (account.is_locked(), is_locked) {
        (false, true) => account.password.insert_str(0, LOCK_MARK),
        (true, false) => account.password = account.password[LOCK_MARK.len()..].to_string(),
        _ => {}
    }
    Ok(())
}

fn add_group(database: &mut Database, args: &Arguments) -> Result<(), Fault> {
    let members = database.known_members(&args.list('M').unwrap_or_default())?;
    let gid = args.number('g')?.map_or_else(|| database.next_gid(), Ok)?;
    database.add_group(Group {
        name: args.named().to_string(),
        password: NO_PASSWORD_LOGIN.to_string(),
        gid,
        members,
    })
}

fn modify_group(database: &mut Database, args: &Arguments) -> Result<(), Fault> {
    let name = args.named();
    let current = database.group(name)?.clone();
    if let Some(gid) = args.number('g')?
        && gid != current.gid
    {
        if current.gid == 0 {
            return Err(Fault::Protected(name.to_string()));
        }
        if !database.gid_is_free(gid) {
            return Err(Fault::IdTaken(gid));
        }
        if let Some(user) = database.accounts().find(|a| a.gid == current.gid) {
            return Err(Fault::GroupInUse(user.name.clone()));
        }
        database.group_mut(name)?.gid = gid;
    }
    let mut members = args.list('M').unwrap_or(current.members);
    members.extend(args.list('m').unwrap_or_default());
    let removed = args.list('d').unwrap_or_default();
    members.retain(|member| !removed.contains(member));
    database.group_mut(name)?.members = database.known_members(&members)?;
    match args.value('l') {
        Some(_) if current.gid == 0 => Err(Fault::Protected(name.to_string())),
        Some(renamed) => database.rename_group(name, renamed),
        None => Ok(()),
    }
}

fn make_home(account: &Account) -> std::io::Result<()> {
    std::fs::DirBuilder::new().mode(HOME_MODE).create(&account.home)?;
    std::os::unix::fs::lchown(&account.home, Some(account.uid), Some(account.gid))
}

fn remove_home(account: &Account) -> std::io::Result<()> {
    let home = Path::new(&account.home);
    let found = std::fs::symlink_metadata(home)?;
    let is_own = found.is_dir() && found.uid() == account.uid;
    let is_deep = home.components().count() > 2;
    match is_own && is_deep {
        true => std::fs::remove_dir_all(home),
        false => Err(std::io::Error::other("not a home directory of this user, left alone")),
    }
}

fn settle<T>(outcome: Result<T, AccountError>) -> T {
    match outcome {
        Ok(value) => value,
        Err(e) => stop(&e.to_string()),
    }
}

fn change<T>(done: &str, edit: impl FnOnce(&mut Database) -> Result<T, Fault>) -> T {
    let value = settle(accounts::change(edit));
    log_authentication(Severity::Notice, &format!("pw: {done}"));
    value
}

fn create_home_if_asked(args: &Arguments, account: &Account) {
    if args.has('m')
        && let Err(e) = make_home(account)
    {
        stop(&format!("cannot create {}: {e}", account.home));
    }
}

fn show<'a, T: 'a>(
    args: &Arguments,
    all: impl Iterator<Item = &'a T>,
    name: impl Fn(&T) -> &str,
    line: impl Fn(&T) -> String,
) {
    let mut is_found = false;
    for entry in all.filter(|entry| args.has('a') || name(entry) == args.named()) {
        println!("{}", line(entry));
        is_found = true;
    }
    if !is_found {
        stop("no such user or group");
    }
}

fn pw(args: &[String]) {
    let Some((command, rest)) = args.split_first() else {
        usage();
    };
    if user::euid() != 0 {
        stop("must be run by root");
    }
    const USER_VALUES: &str = "ugGcdsepl";
    const GROUP_VALUES: &str = "gMmdl";
    let named = || Arguments::parse(rest, "", "").named().to_string();
    match command.as_str() {
        "useradd" => {
            let args = Arguments::parse(rest, USER_VALUES, "m");
            let account = change(&format!("added the user {}", args.named()), |d| add_user(d, &args));
            create_home_if_asked(&args, &account);
        }
        "usermod" => {
            let args = Arguments::parse(rest, USER_VALUES, "m");
            let account = change(&format!("changed the user {}", args.named()), |d| modify_user(d, &args));
            create_home_if_asked(&args, &account);
        }
        "userdel" => {
            let args = Arguments::parse(rest, "", "r");
            let name = args.named();
            let account = change(&format!("removed the user {name}"), |d| d.remove_account(name));
            if args.has('r')
                && let Err(e) = remove_home(&account)
            {
                stop(&format!("{}: {e}", account.home));
            }
        }
        "lock" | "unlock" => {
            let name = named();
            change(&format!("{command} {name}"), |d| set_lock(d, &name, command == "lock"));
        }
        "groupadd" => {
            let args = Arguments::parse(rest, GROUP_VALUES, "");
            change(&format!("added the group {}", args.named()), |d| add_group(d, &args));
        }
        "groupmod" => {
            let args = Arguments::parse(rest, GROUP_VALUES, "");
            change(&format!("changed the group {}", args.named()), |d| {
                modify_group(d, &args)
            });
        }
        "groupdel" => {
            let name = named();
            change(&format!("removed the group {name}"), |d| d.remove_group(&name));
        }
        "usershow" => {
            let args = Arguments::parse(rest, "", "a");
            show(
                &args,
                settle(accounts::read()).accounts(),
                |a| &a.name,
                |a| {
                    let password = if a.password.is_empty() { "" } else { NO_PASSWORD_LOGIN };
                    let shown = Account {
                        password: password.to_string(),
                        ..a.clone()
                    };
                    shown.master_line()
                },
            );
        }
        "groupshow" => {
            let args = Arguments::parse(rest, "", "a");
            show(&args, settle(accounts::read()).groups(), |g| &g.name, Group::line);
        }
        "usernext" | "groupnext" => {
            let database = settle(accounts::read());
            let next = match command.as_str() {
                "usernext" => database.next_uid(),
                _ => database.next_gid(),
            };
            println!("{}", settle(next.map_err(AccountError::Refused)));
        }
        _ => usage(),
    }
}

fn journal(program: &str, journal: Journal) -> Vec<Session> {
    match sessions::read(journal) {
        Ok(found) => found,
        Err(hxposix::ENOENT) => Vec::new(),
        Err(e) => hxauth::fail(program, &e.describe()),
    }
}

fn who() {
    for session in journal("who", Journal::Active).iter().filter(|s| s.is_open) {
        let since = sessions::local_time(session.seconds, c"%b %e %H:%M");
        println!("{:<16} {:<12} {since}", session.user, session.line);
    }
}

fn last_logins() {
    for session in journal("lastlogin", Journal::LastLogins) {
        let when = sessions::local_time(session.seconds, c"%a %b %e %H:%M:%S %Y");
        println!("{:<16} {:<12} {when}", session.user, session.line);
    }
}

fn duration(seconds: i64) -> String {
    let seconds = seconds.max(0);
    format!("({:02}:{:02})", seconds / HOUR, seconds % HOUR / MINUTE)
}

fn last(wanted: &[String]) {
    let history = journal("last", Journal::History);
    for (at, login) in history.iter().enumerate().rev().filter(|(_, s)| s.is_open) {
        if !wanted.is_empty() && !wanted.contains(&login.user) {
            continue;
        }
        let started = sessions::local_time(login.seconds, c"%a %b %e %H:%M");
        let next = history[at + 1..].iter().find(|s| s.line == login.line);
        let ending = match next {
            Some(end) => {
                let ended = sessions::local_time(end.seconds, c"%H:%M");
                format!("- {ended} {}", duration(end.seconds - login.seconds))
            }
            None => "  still logged in".to_string(),
        };
        println!("{:<16} {:<12} {started} {ending}", login.user, login.line);
    }
}

fn main() {
    let args: Vec<String> = process::arguments();
    match args.first().map_or("pw", |a| hxauth::program_name(a)) {
        "who" => who(),
        "last" => last(&args[1..]),
        "lastlogin" => last_logins(),
        _ => pw(&args[1..]),
    }
}
