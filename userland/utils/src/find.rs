use std::fs::{self, Metadata};
use std::io::Write;
use std::os::unix::fs::{FileTypeExt, MetadataExt};
use std::path::Path;
use std::process::Command;

use crate::util::Tool;

pub enum Expression {
    Name(String),
    Kind(char),
    User(u32),
    Empty,
    Print,
    Exec(Vec<String>),
    MaxDepth(usize),
    Not(Box<Expression>),
    And(Box<Expression>, Box<Expression>),
    Or(Box<Expression>, Box<Expression>),
    True,
}

struct Parser<'a> {
    args: &'a [String],
    at: usize,
}

impl Parser<'_> {
    fn peek(&self) -> Option<&str> {
        self.args.get(self.at).map(String::as_str)
    }

    fn value(&mut self, test: &str) -> Result<String, String> {
        let v = self
            .args
            .get(self.at)
            .cloned()
            .ok_or(format!("{test}: requires additional arguments"))?;
        self.at += 1;
        Ok(v)
    }

    fn or(&mut self) -> Result<Expression, String> {
        let mut left = self.and()?;
        while self.peek() == Some("-o") {
            self.at += 1;
            left = Expression::Or(Box::new(left), Box::new(self.and()?));
        }
        Ok(left)
    }

    fn and(&mut self) -> Result<Expression, String> {
        let mut left = self.not()?;
        while let Some(next) = self.peek() {
            if next == "-o" || next == ")" {
                break;
            }
            if next == "-a" {
                self.at += 1;
            }
            left = Expression::And(Box::new(left), Box::new(self.not()?));
        }
        Ok(left)
    }

    fn not(&mut self) -> Result<Expression, String> {
        if self.peek() == Some("!") {
            self.at += 1;
            return Ok(Expression::Not(Box::new(self.not()?)));
        }
        self.primary()
    }

    fn primary(&mut self) -> Result<Expression, String> {
        let test = self.value("expression")?;
        Ok(match test.as_str() {
            "(" => {
                let inner = self.or()?;
                match self.value("(")?.as_str() {
                    ")" => inner,
                    other => return Err(format!("{other}: ')' expected")),
                }
            }
            "-name" => Expression::Name(self.value(&test)?),
            "-type" => {
                let kind = self.value(&test)?;
                match kind.as_str() {
                    "f" | "d" | "c" | "b" | "p" | "l" | "s" => Expression::Kind(kind.chars().next().unwrap_or('f')),
                    other => return Err(format!("-type: {other}: unknown type")),
                }
            }
            "-user" => {
                let name = self.value(&test)?;
                let uid = hxposix::user::parse_id(&name, |n| hxposix::user::by_name(n).map(|u| u.uid))
                    .ok_or(format!("-user: {name}: no such user"))?;
                Expression::User(uid)
            }
            "-empty" => Expression::Empty,
            "-print" => Expression::Print,
            "-maxdepth" => {
                let n = self.value(&test)?;
                Expression::MaxDepth(n.parse().map_err(|_| format!("-maxdepth: {n}: bad number"))?)
            }
            "-exec" => {
                let mut command = Vec::new();
                loop {
                    let word = self.value(&test)?;
                    if word == ";" {
                        break;
                    }
                    command.push(word);
                }
                if command.is_empty() {
                    return Err("-exec: no command".into());
                }
                Expression::Exec(command)
            }
            other => return Err(format!("{other}: unknown primary or operator")),
        })
    }
}

impl Expression {
    pub fn parse(args: &[String]) -> Result<Self, String> {
        if args.is_empty() {
            return Ok(Expression::True);
        }
        let mut parser = Parser { args, at: 0 };
        let e = parser.or()?;
        match parser.peek() {
            None => Ok(e),
            Some(extra) => Err(format!("{extra}: unexpected")),
        }
    }

    fn prints(&self) -> bool {
        match self {
            Expression::Print | Expression::Exec(_) => true,
            Expression::Not(e) => e.prints(),
            Expression::And(a, b) | Expression::Or(a, b) => a.prints() || b.prints(),
            _ => false,
        }
    }

    fn depth_limit(&self) -> Option<usize> {
        match self {
            Expression::MaxDepth(n) => Some(*n),
            Expression::And(a, b) | Expression::Or(a, b) => a.depth_limit().or(b.depth_limit()),
            _ => None,
        }
    }

    fn eval(&self, tool: &mut Tool, out: &mut dyn Write, path: &Path, meta: &Metadata) -> bool {
        let shown = path.to_string_lossy();
        match self {
            Expression::True | Expression::MaxDepth(_) => true,
            Expression::Name(pattern) => {
                let name = path
                    .file_name()
                    .map_or_else(|| shown.to_string(), |n| n.to_string_lossy().into_owned());
                hxposix::pattern::matches(pattern, &name)
            }
            Expression::Kind(k) => {
                let t = meta.file_type();
                match k {
                    'f' => t.is_file(),
                    'd' => t.is_dir(),
                    'c' => t.is_char_device(),
                    'b' => t.is_block_device(),
                    'p' => t.is_fifo(),
                    'l' => t.is_symlink(),
                    _ => t.is_socket(),
                }
            }
            Expression::User(uid) => meta.uid() == *uid,
            Expression::Empty => match meta.is_dir() {
                true => fs::read_dir(path).is_ok_and(|mut d| d.next().is_none()),
                false => meta.len() == 0,
            },
            Expression::Print => writeln!(out, "{shown}").is_ok(),
            Expression::Exec(command) => {
                let _ = out.flush();
                let argv: Vec<String> = command.iter().map(|w| w.replace("{}", &shown)).collect();
                match Command::new(&argv[0]).args(&argv[1..]).status() {
                    Ok(status) => status.success(),
                    Err(e) => {
                        tool.warn(format!("{}: {}", argv[0], crate::util::describe(&e)));
                        false
                    }
                }
            }
            Expression::Not(e) => !e.eval(tool, out, path, meta),
            Expression::And(a, b) => a.eval(tool, out, path, meta) && b.eval(tool, out, path, meta),
            Expression::Or(a, b) => a.eval(tool, out, path, meta) || b.eval(tool, out, path, meta),
        }
    }
}

pub fn visit(tool: &mut Tool, out: &mut dyn Write, path: &Path, e: &Expression, depth: usize) {
    let meta = match fs::symlink_metadata(path) {
        Ok(m) => m,
        Err(err) => return tool.fail(&path.to_string_lossy(), &err),
    };
    if e.eval(tool, out, path, &meta) && !e.prints() {
        let _ = writeln!(out, "{}", path.to_string_lossy());
    }
    if !meta.is_dir() || e.depth_limit().is_some_and(|limit| depth >= limit) {
        return;
    }
    match fs::read_dir(path) {
        Ok(entries) => {
            let mut children: Vec<_> = entries.flatten().map(|d| d.path()).collect();
            children.sort();
            for child in children {
                visit(tool, out, &child, e, depth + 1);
            }
        }
        Err(err) => tool.fail(&path.to_string_lossy(), &err),
    }
}
