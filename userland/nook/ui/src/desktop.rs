use alloc::string::String;
use alloc::vec::Vec;

const GROUP: &str = "[Desktop Entry]";
const APPLICATION: &str = "Application";
const DESKTOP_NAME: &str = "Nook";

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum EntryError {
    NoGroup,
    NotApplication,
    NoName,
    NoExec,
    BadExec,
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Entry {
    pub id: String,
    pub name: String,
    pub generic_name: Option<String>,
    pub comment: Option<String>,
    pub exec: Vec<String>,
    pub icon: Option<String>,
    pub categories: Vec<String>,
    pub keywords: Vec<String>,
    pub terminal: bool,
    pub hidden: bool,
}

fn unescape(value: &str) -> String {
    let mut out = String::with_capacity(value.len());
    let mut chars = value.chars();
    while let Some(c) = chars.next() {
        match (c, c == '\\') {
            (_, true) => match chars.next() {
                Some('s') => out.push(' '),
                Some('n') => out.push('\n'),
                Some('t') => out.push('\t'),
                Some('r') => out.push('\r'),
                Some(other) => out.push(other),
                None => out.push('\\'),
            },
            _ => out.push(c),
        }
    }
    out
}

fn list(value: &str) -> Vec<String> {
    value
        .split(';')
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(String::from)
        .collect()
}

fn boolean(value: &str) -> bool {
    value.trim() == "true"
}

pub fn split_exec(command: &str) -> Result<Vec<String>, EntryError> {
    let mut words = Vec::new();
    let mut chars = command.chars().peekable();
    loop {
        while chars.next_if(|c| *c == ' ' || *c == '\t').is_some() {}
        let Some(&first) = chars.peek() else {
            break;
        };
        let mut word = String::new();
        let mut field_code = false;
        if first == '"' {
            chars.next();
            loop {
                match chars.next() {
                    Some('"') => break,
                    Some('\\') => match chars.next() {
                        Some(c @ ('"' | '`' | '$' | '\\')) => word.push(c),
                        _ => return Err(EntryError::BadExec),
                    },
                    Some(c) => word.push(c),
                    None => return Err(EntryError::BadExec),
                }
            }
        } else {
            while let Some(c) = chars.next_if(|c| *c != ' ' && *c != '\t') {
                match c {
                    '%' => match chars.next() {
                        Some('%') => word.push('%'),
                        Some('f' | 'F' | 'u' | 'U' | 'i' | 'c' | 'k' | 'd' | 'D' | 'n' | 'N' | 'v' | 'm') => {
                            field_code = true
                        }
                        _ => return Err(EntryError::BadExec),
                    },
                    '"' | '\'' | '`' | '$' | '\\' => return Err(EntryError::BadExec),
                    other => word.push(other),
                }
            }
        }
        if !(field_code && word.is_empty()) {
            words.push(word);
        }
    }
    match words.is_empty() {
        true => Err(EntryError::NoExec),
        false => Ok(words),
    }
}

fn shown_here(only: Option<&str>, not: Option<&str>) -> bool {
    let has = |l: Option<&str>| l.is_some_and(|l| list(l).iter().any(|d| d == DESKTOP_NAME));
    match only {
        Some(_) => has(only),
        None => !has(not),
    }
}

pub fn parse(id: &str, text: &str) -> Result<Entry, EntryError> {
    let mut entry = Entry {
        id: String::from(id),
        ..Entry::default()
    };
    let mut in_group = false;
    let mut seen_group = false;
    let mut kind = None;
    let mut exec = None;
    let (mut only, mut not) = (None, None);
    for line in text.lines().map(str::trim) {
        if line.is_empty() || line.starts_with('#') {
            continue;
        }
        if line.starts_with('[') {
            in_group = line == GROUP;
            seen_group |= in_group;
            continue;
        }
        let Some((key, value)) = line.split_once('=').filter(|_| in_group) else {
            continue;
        };
        let (key, value) = (key.trim(), value.trim());
        match key {
            "Type" => kind = Some(value),
            "Name" => entry.name = unescape(value),
            "GenericName" => entry.generic_name = Some(unescape(value)),
            "Comment" => entry.comment = Some(unescape(value)),
            "Exec" => exec = Some(unescape(value)),
            "Icon" => entry.icon = Some(unescape(value)).filter(|i| !i.is_empty()),
            "Categories" => entry.categories = list(value),
            "Keywords" => entry.keywords = list(value),
            "Terminal" => entry.terminal = boolean(value),
            "NoDisplay" | "Hidden" => entry.hidden |= boolean(value),
            "OnlyShowIn" => only = Some(value),
            "NotShowIn" => not = Some(value),
            _ => {}
        }
    }
    if !seen_group {
        return Err(EntryError::NoGroup);
    }
    if kind != Some(APPLICATION) {
        return Err(EntryError::NotApplication);
    }
    if entry.name.is_empty() {
        return Err(EntryError::NoName);
    }
    entry.exec = split_exec(&exec.ok_or(EntryError::NoExec)?)?;
    entry.hidden |= !shown_here(only, not);
    Ok(entry)
}

impl Entry {
    pub fn is_named(&self, query: &str) -> bool {
        contains_ignoring_case(&self.name, query.trim())
    }

    pub fn matches(&self, query: &str) -> bool {
        let query = query.trim();
        if query.is_empty() {
            return true;
        }
        let has = |text: &str| contains_ignoring_case(text, query);
        has(&self.name)
            || self.generic_name.as_deref().is_some_and(has)
            || self.comment.as_deref().is_some_and(has)
            || self.keywords.iter().any(|k| has(k))
            || has(&self.exec[0])
    }
}

fn contains_ignoring_case(text: &str, query: &str) -> bool {
    let lower = |s: &str| s.chars().flat_map(char::to_lowercase).collect::<String>();
    lower(text).contains(&lower(query))
}
