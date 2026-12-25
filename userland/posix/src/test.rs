use std::fs;
use std::os::unix::fs::{FileTypeExt, MetadataExt};

use crate::fd::{Fd, R_OK, W_OK, X_OK, access};

const SETUID: u32 = 0o4000;
const SETGID: u32 = 0o2000;
const STICKY: u32 = 0o1000;

pub trait Surroundings {
    fn locate(&self, path: &str) -> String;
    fn is_terminal(&self, fd: Fd) -> bool;
}

pub struct OwnProcess;

impl Surroundings for OwnProcess {
    fn locate(&self, path: &str) -> String {
        path.to_string()
    }

    fn is_terminal(&self, fd: Fd) -> bool {
        crate::terminal::is_terminal(fd)
    }
}

fn file_test(around: &dyn Surroundings, op: &str, operand: &str) -> Option<bool> {
    let path = &around.locate(operand);
    let meta = || fs::metadata(path).ok();
    Some(match op {
        "-e" => meta().is_some(),
        "-f" => meta().is_some_and(|m| m.is_file()),
        "-d" => meta().is_some_and(|m| m.is_dir()),
        "-c" => meta().is_some_and(|m| m.file_type().is_char_device()),
        "-b" => meta().is_some_and(|m| m.file_type().is_block_device()),
        "-p" => meta().is_some_and(|m| m.file_type().is_fifo()),
        "-S" => meta().is_some_and(|m| m.file_type().is_socket()),
        "-h" | "-L" => fs::symlink_metadata(path).is_ok_and(|m| m.file_type().is_symlink()),
        "-s" => meta().is_some_and(|m| m.len() > 0),
        "-u" => meta().is_some_and(|m| m.mode() & SETUID != 0),
        "-g" => meta().is_some_and(|m| m.mode() & SETGID != 0),
        "-k" => meta().is_some_and(|m| m.mode() & STICKY != 0),
        "-r" => access(path, R_OK).is_ok(),
        "-w" => access(path, W_OK).is_ok(),
        "-x" => access(path, X_OK).is_ok(),
        "-t" => operand.parse().is_ok_and(|fd| around.is_terminal(fd)),
        "-n" => !operand.is_empty(),
        "-z" => operand.is_empty(),
        _ => return None,
    })
}

fn integer(text: &str) -> Result<i64, String> {
    text.trim().parse().map_err(|_| format!("{text}: bad number"))
}

fn binary(around: &dyn Surroundings, left: &str, op: &str, right: &str) -> Result<Option<bool>, String> {
    let metadata = |operand: &str| fs::metadata(around.locate(operand));
    let time = |operand: &str| metadata(operand).ok().map(|m| (m.mtime(), m.mtime_nsec()));
    Ok(Some(match op {
        "=" | "==" => left == right,
        "!=" => left != right,
        "<" => left < right,
        ">" => left > right,
        "-eq" => integer(left)? == integer(right)?,
        "-ne" => integer(left)? != integer(right)?,
        "-lt" => integer(left)? < integer(right)?,
        "-le" => integer(left)? <= integer(right)?,
        "-gt" => integer(left)? > integer(right)?,
        "-ge" => integer(left)? >= integer(right)?,
        "-nt" => time(left).is_some_and(|l| time(right).is_none_or(|r| l > r)),
        "-ot" => time(right).is_some_and(|r| time(left).is_none_or(|l| l < r)),
        "-ef" => match (metadata(left), metadata(right)) {
            (Ok(l), Ok(r)) => l.dev() == r.dev() && l.ino() == r.ino(),
            _ => false,
        },
        _ => return Ok(None),
    }))
}

struct Parser<'a> {
    around: &'a dyn Surroundings,
    args: &'a [String],
    at: usize,
}

impl Parser<'_> {
    fn peek(&self) -> Option<&str> {
        self.args.get(self.at).map(String::as_str)
    }

    fn take(&mut self) -> Result<&str, String> {
        let arg = self.args.get(self.at).ok_or("argument expected")?;
        self.at += 1;
        Ok(arg)
    }

    fn or(&mut self) -> Result<bool, String> {
        let mut value = self.and()?;
        while self.peek() == Some("-o") {
            self.at += 1;
            value |= self.and()?;
        }
        Ok(value)
    }

    fn and(&mut self) -> Result<bool, String> {
        let mut value = self.not()?;
        while self.peek() == Some("-a") {
            self.at += 1;
            value &= self.not()?;
        }
        Ok(value)
    }

    fn not(&mut self) -> Result<bool, String> {
        if self.peek() == Some("!") && self.args.len() - self.at > 1 {
            self.at += 1;
            return Ok(!self.not()?);
        }
        self.primary()
    }

    fn primary(&mut self) -> Result<bool, String> {
        let rest = self.args.len() - self.at;
        if self.peek() == Some("(") && rest >= 3 {
            self.at += 1;
            let value = self.or()?;
            return match self.take()? {
                ")" => Ok(value),
                other => Err(format!("{other}: ')' expected")),
            };
        }
        if rest >= 3
            && let Some(v) = binary(
                self.around,
                &self.args[self.at],
                &self.args[self.at + 1],
                &self.args[self.at + 2],
            )?
        {
            self.at += 3;
            return Ok(v);
        }
        let first = self.take()?.to_string();
        if rest >= 2
            && first.starts_with('-')
            && let Some(v) = file_test(self.around, &first, &self.args[self.at])
        {
            self.at += 1;
            return Ok(v);
        }
        Ok(!first.is_empty())
    }
}

fn evaluate(around: &dyn Surroundings, args: &[String]) -> Result<bool, String> {
    let mut parser = Parser { around, args, at: 0 };
    let value = match args.len() {
        0 => false,
        1 => !args[0].is_empty(),
        2 if args[0] == "!" => args[1].is_empty(),
        3 if args[0] == "!" => !evaluate(around, &args[1..])?,
        4 if args[0] == "!" => !evaluate(around, &args[1..])?,
        _ => {
            let v = parser.or()?;
            if parser.at != args.len() {
                return Err(format!("{}: unexpected operator", args[parser.at]));
            }
            v
        }
    };
    Ok(value)
}

pub fn run(around: &dyn Surroundings, name: &str, args: &[String]) -> Result<bool, String> {
    let args = match name {
        "[" => match args.split_last() {
            Some((last, rest)) if last == "]" => rest,
            _ => return Err("missing ]".into()),
        },
        _ => args,
    };
    evaluate(around, args)
}
