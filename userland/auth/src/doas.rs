use std::fmt;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Action {
    Permit,
    Deny,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Identity {
    User(String),
    Group(String),
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Rule {
    pub action: Action,
    pub nopass: bool,
    pub persist: bool,
    pub nolog: bool,
    pub keepenv: bool,
    pub setenv: Vec<String>,
    pub identity: Identity,
    pub target: Option<String>,
    pub command: Option<String>,
    pub args: Option<Vec<String>>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Problem {
    UnknownAction,
    UnknownOption,
    MissingIdentity,
    MissingTarget,
    MissingCommand,
    UnclosedQuote,
    UnclosedSetenv,
    BadSetenv,
    Trailing,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ConfigError {
    pub line: usize,
    pub problem: Problem,
}

impl fmt::Display for ConfigError {
    fn fmt(&self, f: &mut fmt::Formatter) -> fmt::Result {
        let text = match self.problem {
            Problem::UnknownAction => "expected permit or deny",
            Problem::UnknownOption => "unknown option",
            Problem::MissingIdentity => "missing identity",
            Problem::MissingTarget => "missing user after as",
            Problem::MissingCommand => "missing command after cmd",
            Problem::UnclosedQuote => "unterminated quote",
            Problem::UnclosedSetenv => "unterminated setenv list",
            Problem::BadSetenv => "bad setenv entry",
            Problem::Trailing => "unexpected words at the end of the rule",
        };
        write!(f, "syntax error at line {}: {text}", self.line)
    }
}

pub struct Caller<'a> {
    pub name: &'a str,
    pub uid: u32,
    pub groups: &'a [(String, u32)],
}

pub struct Request<'a> {
    pub target: &'a str,
    pub target_uid: u32,
    pub command: &'a str,
    pub args: &'a [String],
}

fn tokens(line: &str) -> Result<Vec<String>, Problem> {
    let mut out = Vec::new();
    let mut chars = line.chars().peekable();
    while let Some(&c) = chars.peek() {
        match c {
            '#' => break,
            c if c.is_whitespace() => {
                chars.next();
            }
            '{' | '}' => {
                out.push(c.to_string());
                chars.next();
            }
            '"' => {
                chars.next();
                let mut word = String::new();
                loop {
                    match chars.next() {
                        Some('"') => break,
                        Some('\\') => word.extend(chars.next()),
                        Some(c) => word.push(c),
                        None => return Err(Problem::UnclosedQuote),
                    }
                }
                out.push(word);
            }
            _ => {
                let mut word = String::new();
                while let Some(&c) = chars.peek() {
                    if c.is_whitespace() || matches!(c, '{' | '}' | '#' | '"') {
                        break;
                    }
                    if c == '\\' {
                        chars.next();
                        word.extend(chars.next());
                        continue;
                    }
                    word.push(c);
                    chars.next();
                }
                out.push(word);
            }
        }
    }
    Ok(out)
}

fn logical_lines(text: &str) -> Vec<(usize, String)> {
    let mut out = Vec::new();
    let mut pending = String::new();
    let mut start = 0;
    for (i, line) in text.lines().enumerate() {
        if pending.is_empty() {
            start = i + 1;
        }
        match line.strip_suffix('\\') {
            Some(continued) => {
                pending.push_str(continued);
                pending.push(' ');
            }
            None => {
                pending.push_str(line);
                out.push((start, std::mem::take(&mut pending)));
            }
        }
    }
    if !pending.is_empty() {
        out.push((start, pending));
    }
    out
}

fn valid_setenv(entry: &str) -> bool {
    let name = entry.strip_prefix('-').unwrap_or(entry);
    let name = name.split('=').next().unwrap_or_default();
    !name.is_empty() && name.chars().all(|c| c.is_ascii_alphanumeric() || c == '_')
}

fn parse_rule(words: Vec<String>) -> Result<Rule, Problem> {
    let mut words = words.into_iter().peekable();
    let action = match words.next().as_deref() {
        Some("permit") => Action::Permit,
        Some("deny") => Action::Deny,
        _ => return Err(Problem::UnknownAction),
    };
    let mut rule = Rule {
        action,
        nopass: false,
        persist: false,
        nolog: false,
        keepenv: false,
        setenv: Vec::new(),
        identity: Identity::User(String::new()),
        target: None,
        command: None,
        args: None,
    };
    let identity = loop {
        let word = words.next().ok_or(Problem::MissingIdentity)?;
        match word.as_str() {
            "nopass" if action == Action::Permit => rule.nopass = true,
            "nolog" if action == Action::Permit => rule.nolog = true,
            "keepenv" if action == Action::Permit => rule.keepenv = true,
            "persist" if action == Action::Permit => rule.persist = true,
            "setenv" if action == Action::Permit => {
                if words.next().as_deref() != Some("{") {
                    return Err(Problem::BadSetenv);
                }
                loop {
                    match words.next() {
                        Some(w) if w == "}" => break,
                        Some(w) if valid_setenv(&w) => rule.setenv.push(w),
                        Some(_) => return Err(Problem::BadSetenv),
                        None => return Err(Problem::UnclosedSetenv),
                    }
                }
            }
            "nopass" | "nolog" | "keepenv" | "persist" | "setenv" => return Err(Problem::UnknownOption),
            _ => break word,
        }
    };
    rule.identity = match identity.strip_prefix(':') {
        Some("") => return Err(Problem::MissingIdentity),
        Some(group) => Identity::Group(group.to_string()),
        None => Identity::User(identity),
    };
    if words.peek().map(String::as_str) == Some("as") {
        words.next();
        rule.target = Some(words.next().ok_or(Problem::MissingTarget)?);
    }
    if words.peek().map(String::as_str) == Some("cmd") {
        words.next();
        rule.command = Some(words.next().ok_or(Problem::MissingCommand)?);
        if words.peek().map(String::as_str) == Some("args") {
            words.next();
            rule.args = Some(words.by_ref().collect());
        }
    }
    match words.next() {
        Some(_) => Err(Problem::Trailing),
        None => Ok(rule),
    }
}

pub fn parse(text: &str) -> Result<Vec<Rule>, ConfigError> {
    let mut rules = Vec::new();
    for (line, content) in logical_lines(text) {
        let words = tokens(&content).map_err(|problem| ConfigError { line, problem })?;
        if words.is_empty() {
            continue;
        }
        rules.push(parse_rule(words).map_err(|problem| ConfigError { line, problem })?);
    }
    Ok(rules)
}

fn names(name: &str, id: u32, wanted: &str) -> bool {
    wanted == name || wanted.parse::<u32>().is_ok_and(|n| n == id)
}

fn identity_matches(identity: &Identity, caller: &Caller) -> bool {
    match identity {
        Identity::User(user) => names(caller.name, caller.uid, user),
        Identity::Group(group) => caller.groups.iter().any(|(name, gid)| names(name, *gid, group)),
    }
}

fn rule_matches(rule: &Rule, caller: &Caller, request: &Request) -> bool {
    identity_matches(&rule.identity, caller)
        && rule
            .target
            .as_deref()
            .is_none_or(|t| names(request.target, request.target_uid, t))
        && rule.command.as_deref().is_none_or(|c| c == request.command)
        && rule.args.as_deref().is_none_or(|a| a == request.args)
}

pub fn decide<'a>(rules: &'a [Rule], caller: &Caller, request: &Request) -> Option<&'a Rule> {
    rules
        .iter()
        .rev()
        .find(|r| rule_matches(r, caller, request))
        .filter(|r| r.action == Action::Permit)
}
