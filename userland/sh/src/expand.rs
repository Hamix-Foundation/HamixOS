use std::sync::Arc;
use std::thread;

use hxposix::fd;
use hxposix::pattern;

use crate::arith::{self, Variables};
use crate::io::Handle;
use crate::shell::{Control, Shell};
use crate::syntax::{Command, Param, ParamOp, Part, Word};

const DEFAULT_IFS: &str = " \t\n";

#[derive(Default)]
struct Field {
    chars: Vec<(char, bool)>,
    quoted: bool,
}

impl Field {
    fn text(&self) -> String {
        self.chars.iter().map(|&(c, _)| c).collect()
    }

    fn pattern(&self) -> String {
        let mut out = String::new();
        for &(c, quoted) in &self.chars {
            if quoted && pattern::is_special(c) {
                out.push('\\');
            }
            out.push(c);
        }
        out
    }

    fn has_wildcards(&self) -> bool {
        self.chars
            .iter()
            .any(|&(c, quoted)| !quoted && matches!(c, '*' | '?' | '['))
    }
}

struct Builder {
    fields: Vec<Field>,
    current: Field,
    split: bool,
    ifs: String,
}

impl Builder {
    fn new(split: bool, ifs: String) -> Self {
        Self {
            fields: Vec::new(),
            current: Field::default(),
            split,
            ifs,
        }
    }

    fn literal(&mut self, text: &str, quoted: bool) {
        if quoted {
            self.current.quoted = true;
        }
        self.current.chars.extend(text.chars().map(|c| (c, quoted)));
    }

    fn finish(&mut self, keep_empty: bool) {
        let field = std::mem::take(&mut self.current);
        if keep_empty || field.quoted || !field.chars.is_empty() {
            self.fields.push(field);
        }
    }

    fn expansion(&mut self, text: &str, quoted: bool) {
        if quoted || !self.split {
            return self.literal(text, quoted);
        }
        let mut after_space = false;
        for c in text.chars() {
            if !self.ifs.contains(c) {
                self.current.chars.push((c, false));
                after_space = false;
                continue;
            }
            if c.is_whitespace() {
                if !self.current.chars.is_empty() || self.current.quoted {
                    self.finish(false);
                    after_space = true;
                }
            } else {
                if !after_space {
                    self.finish(true);
                }
                after_space = false;
            }
        }
    }

    fn done(mut self) -> Vec<Field> {
        self.finish(false);
        self.fields
    }
}

fn remove(value: &str, pattern: &str, op: ParamOp) -> String {
    let chars: Vec<char> = value.chars().collect();
    let piece = |from: usize, to: usize| -> String { chars[from..to].iter().collect() };
    let n = chars.len();
    let found = match op {
        ParamOp::SmallestPrefix => (0..=n)
            .find(|&i| pattern::matches(pattern, &piece(0, i)))
            .map(|i| piece(i, n)),
        ParamOp::LargestPrefix => (0..=n)
            .rev()
            .find(|&i| pattern::matches(pattern, &piece(0, i)))
            .map(|i| piece(i, n)),
        ParamOp::SmallestSuffix => (0..=n)
            .rev()
            .find(|&i| pattern::matches(pattern, &piece(i, n)))
            .map(|i| piece(0, i)),
        ParamOp::LargestSuffix => (0..=n)
            .find(|&i| pattern::matches(pattern, &piece(i, n)))
            .map(|i| piece(0, i)),
        _ => None,
    };
    found.unwrap_or_else(|| value.to_string())
}

impl Variables for Shell {
    fn get(&self, name: &str) -> Option<String> {
        self.var(name).map(str::to_string)
    }

    fn set(&mut self, name: &str, value: String) -> Result<(), String> {
        self.set_var(name, value)
    }
}

impl Shell {
    fn ifs(&self) -> String {
        self.var("IFS").unwrap_or(DEFAULT_IFS).to_string()
    }

    pub fn param(&self, name: &str) -> Option<String> {
        Some(match name {
            "@" | "*" => self.positional.join(" "),
            "#" => self.positional.len().to_string(),
            "?" => self.status.to_string(),
            "-" => self.options.letters(),
            "$" => self.pid.to_string(),
            "!" => self.last_background?.to_string(),
            "0" => self.name.clone(),
            digits if digits.bytes().all(|b| b.is_ascii_digit()) => {
                let index: usize = digits.parse().ok()?;
                self.positional.get(index.checked_sub(1)?)?.clone()
            }
            name => self.var(name)?.to_string(),
        })
    }

    fn unset_error(&mut self, name: &str, message: &str) -> Control {
        self.error(&format!("{name}: {message}"));
        self.status = if self.options.interactive { 1 } else { 2 };
        Control::Error
    }

    fn expand_param(&mut self, p: &Param, quoted: bool, b: &mut Builder) -> Result<(), Control> {
        if p.name == "@" && p.op == ParamOp::Plain && quoted {
            for (i, value) in self.positional.clone().iter().enumerate() {
                if i > 0 {
                    b.finish(true);
                }
                b.literal(value, true);
            }
            return Ok(());
        }
        let value = match p.name.as_str() {
            "*" if quoted => {
                let separator = self.ifs().chars().next().map(String::from).unwrap_or_default();
                Some(self.positional.join(&separator))
            }
            name => self.param(name),
        };
        let use_word = match (&value, p.colon) {
            (None, _) => true,
            (Some(v), true) => v.is_empty(),
            (Some(_), false) => false,
        };
        let special = matches!(p.name.as_str(), "@" | "*");
        match p.op {
            ParamOp::Plain | ParamOp::Length if value.is_none() && self.options.nounset && !special => {
                Err(self.unset_error(&p.name, "parameter not set"))
            }
            ParamOp::Plain => {
                b.expansion(&value.unwrap_or_default(), quoted);
                Ok(())
            }
            ParamOp::Length => {
                let length = match p.name.as_str() {
                    "@" | "*" => self.positional.len(),
                    _ => value.unwrap_or_default().chars().count(),
                };
                b.expansion(&length.to_string(), quoted);
                Ok(())
            }
            ParamOp::Default if use_word => self.expand_parts(&p.word, quoted, b),
            ParamOp::Alternative if !use_word => self.expand_parts(&p.word, quoted, b),
            ParamOp::Alternative => Ok(()),
            ParamOp::Assign if use_word => {
                let assigned = self.expand_single(&p.word)?;
                if let Err(message) = self.set_var(&p.name, assigned.clone()) {
                    return Err(self.unset_error(&p.name, &message));
                }
                b.expansion(&assigned, quoted);
                Ok(())
            }
            ParamOp::Error if use_word => {
                let message = self.expand_single(&p.word)?;
                let message = match message.is_empty() {
                    true => "parameter null or not set".to_string(),
                    false => message,
                };
                Err(self.unset_error(&p.name, &message))
            }
            ParamOp::Default | ParamOp::Assign | ParamOp::Error => {
                b.expansion(&value.unwrap_or_default(), quoted);
                Ok(())
            }
            op => {
                if value.is_none() && self.options.nounset {
                    return Err(self.unset_error(&p.name, "parameter not set"));
                }
                let pattern = self.expand_pattern(&p.word)?;
                b.expansion(&remove(&value.unwrap_or_default(), &pattern, op), quoted);
                Ok(())
            }
        }
    }

    pub fn substitute(&mut self, program: &Arc<Command>) -> Result<String, Control> {
        let (r, w) = fd::pipe().map_err(|e| {
            self.error(&format!("pipe: {e}"));
            Control::Error
        })?;
        let reader = Handle::owned(r);
        let mut sub = self.subshell();
        sub.fds.set(1, Handle::owned(w));
        let program = program.clone();
        let worker = thread::spawn(move || sub.run_subshell(&program));
        let mut output = Vec::new();
        let mut buf = [0u8; 4096];
        while let Ok(n) = fd::read(reader.raw(), &mut buf) {
            if n == 0 {
                break;
            }
            output.extend_from_slice(&buf[..n]);
        }
        drop(reader);
        let status = worker.join().unwrap_or(1);
        self.status = status;
        self.substitution_status = Some(status);
        while output.last() == Some(&b'\n') {
            output.pop();
        }
        Ok(String::from_utf8_lossy(&output).into_owned())
    }

    fn tilde(&self, user: &str) -> String {
        let home = match user {
            "" => self.var("HOME").map(str::to_string),
            name => hxposix::user::by_name(name).map(|u| u.home),
        };
        home.unwrap_or_else(|| format!("~{user}"))
    }

    fn expand_parts(&mut self, parts: &[Part], quoted: bool, b: &mut Builder) -> Result<(), Control> {
        for part in parts {
            match part {
                Part::Literal(text) => b.literal(text, quoted),
                Part::Quoted(text) => b.literal(text, true),
                Part::Double(inner) => {
                    if inner.is_empty() {
                        b.literal("", true);
                    }
                    self.expand_parts(inner, true, b)?;
                }
                Part::Param(p) => self.expand_param(p, quoted, b)?,
                Part::Command(program) => {
                    let output = self.substitute(program)?;
                    b.expansion(&output, quoted);
                }
                Part::Arith(word) => {
                    let text = self.expand_single(word)?;
                    match arith::evaluate(&text, self) {
                        Ok(value) => b.expansion(&value.to_string(), quoted),
                        Err(message) => {
                            self.error(&format!("arithmetic: {message}"));
                            self.status = 2;
                            return Err(Control::Error);
                        }
                    }
                }
                Part::Tilde(user) => {
                    let home = self.tilde(user);
                    b.literal(&home, true);
                }
            }
        }
        Ok(())
    }

    fn fields(&mut self, words: &[Word], split: bool) -> Result<Vec<Field>, Control> {
        let mut out = Vec::new();
        for word in words {
            let mut b = Builder::new(split, self.ifs());
            self.expand_parts(word, false, &mut b)?;
            out.extend(b.done());
        }
        Ok(out)
    }

    pub fn expand_fields(&mut self, words: &[Word]) -> Result<Vec<String>, Control> {
        let fields = self.fields(words, true)?;
        let mut out = Vec::new();
        for field in fields {
            if !self.options.noglob && field.has_wildcards() {
                let matched = self.glob(&field.pattern());
                if !matched.is_empty() {
                    out.extend(matched);
                    continue;
                }
            }
            out.push(field.text());
        }
        Ok(out)
    }

    pub fn expand_single(&mut self, word: &Word) -> Result<String, Control> {
        let mut b = Builder::new(false, self.ifs());
        self.expand_parts(word, false, &mut b)?;
        let fields: Vec<String> = b.done().iter().map(Field::text).collect();
        Ok(fields.join(" "))
    }

    pub fn expand_pattern(&mut self, word: &Word) -> Result<String, Control> {
        let mut b = Builder::new(false, self.ifs());
        self.expand_parts(word, false, &mut b)?;
        let fields: Vec<String> = b.done().iter().map(Field::pattern).collect();
        Ok(fields.join(" "))
    }

    pub fn expand_prompt(&mut self, text: &str) -> String {
        let mut parser = crate::parser::Parser::new(text);
        match parser.prompt_word() {
            Ok(word) => {
                let saved = self.status;
                let expanded = self.expand_single(&word).unwrap_or_else(|_| text.to_string());
                self.status = saved;
                expanded
            }
            Err(_) => text.to_string(),
        }
    }

    fn glob(&self, pattern: &str) -> Vec<String> {
        let absolute = pattern.starts_with('/');
        let components: Vec<&str> = pattern.split('/').filter(|c| !c.is_empty()).collect();
        let directory_only = pattern.ends_with('/');
        let mut found = vec![if absolute { "/".to_string() } else { String::new() }];
        for (i, component) in components.iter().enumerate() {
            let last = i + 1 == components.len();
            let mut next = Vec::new();
            for base in &found {
                let join = |name: &str| match base.as_str() {
                    "" => name.to_string(),
                    "/" => format!("/{name}"),
                    b => format!("{b}/{name}"),
                };
                if !pattern::has_wildcards(component) {
                    next.push(join(&pattern::unescape(component)));
                    continue;
                }
                let dir = match base.as_str() {
                    "" => self.pwd.clone(),
                    b => self.resolve(b),
                };
                let Ok(entries) = std::fs::read_dir(&dir) else { continue };
                for entry in entries.flatten() {
                    let name = entry.file_name().to_string_lossy().into_owned();
                    if pattern::matches_name(component, &name) {
                        let wanted_dir = !last || directory_only;
                        if !wanted_dir || entry.file_type().is_ok_and(|t| t.is_dir()) {
                            next.push(join(&name));
                        }
                    }
                }
            }
            found = next;
        }
        let mut found: Vec<String> = found
            .into_iter()
            .filter(|p| std::fs::symlink_metadata(self.resolve(p)).is_ok())
            .map(|p| if directory_only { format!("{p}/") } else { p })
            .collect();
        found.sort();
        found
    }
}
