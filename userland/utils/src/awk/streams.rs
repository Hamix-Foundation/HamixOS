use std::collections::HashMap;
use std::fs::{File, OpenOptions};
use std::io::{self, BufWriter, IsTerminal, Read, Write};
use std::process::{Child, Command, Stdio};
use std::rc::Rc;

use super::pattern::Pattern;
use super::tree::Sink;
use super::value::Text;

const CHUNK_BYTES: usize = 16 * 1024;
const SHELL: &str = "/bin/sh";

pub enum Separator {
    Byte(u8),
    BlankLines,
    Pattern(Rc<Pattern>),
}

pub struct Reader {
    source: Box<dyn Read>,
    child: Option<Child>,
    buffer: Vec<u8>,
    at: usize,
    ended: bool,
}

struct Found {
    end: usize,
    next: usize,
}

fn blank_lines(text: &[u8]) -> Option<Found> {
    let end = text.windows(2).position(|w| w == b"\n\n")?;
    let next = end + text[end..].iter().take_while(|&&b| b == b'\n').count();
    Some(Found { end, next })
}

impl Reader {
    fn new(source: Box<dyn Read>, child: Option<Child>) -> Self {
        Self {
            source,
            child,
            buffer: Vec::new(),
            at: 0,
            ended: false,
        }
    }

    pub fn file(path: &str) -> io::Result<Self> {
        match path {
            "-" | "/dev/stdin" => Ok(Self::new(Box::new(io::stdin()), None)),
            path => Ok(Self::new(Box::new(File::open(path)?), None)),
        }
    }

    fn command(command: &str) -> io::Result<Self> {
        let mut child = shell(command).stdout(Stdio::piped()).spawn()?;
        let output = child.stdout.take().ok_or(io::ErrorKind::BrokenPipe)?;
        Ok(Self::new(Box::new(output), Some(child)))
    }

    fn fill(&mut self) -> io::Result<()> {
        self.buffer.drain(..self.at);
        self.at = 0;
        let held = self.buffer.len();
        self.buffer.resize(held + CHUNK_BYTES, 0);
        let got = loop {
            match self.source.read(&mut self.buffer[held..]) {
                Err(e) if e.kind() == io::ErrorKind::Interrupted => {}
                done => break done,
            }
        };
        self.buffer.truncate(held + got.as_ref().copied().unwrap_or(0));
        self.ended = got? == 0;
        Ok(())
    }

    fn find(&self, separator: &Separator, searched: usize) -> Option<Found> {
        let rest = &self.buffer[self.at..];
        match separator {
            Separator::Byte(byte) => {
                let end = searched + rest[searched..].iter().position(|b| b == byte)?;
                Some(Found { end, next: end + 1 })
            }
            Separator::BlankLines => blank_lines(rest).filter(|f| f.next < rest.len() || self.ended),
            Separator::Pattern(pattern) => pattern
                .find(rest, false)
                .filter(|m| m.end > m.start && (m.end < rest.len() || self.ended))
                .map(|m| Found {
                    end: m.start,
                    next: m.end,
                }),
        }
    }

    fn skip_leading_newlines(&mut self) -> io::Result<()> {
        loop {
            let rest = &self.buffer[self.at..];
            let blank = rest.iter().take_while(|&&b| b == b'\n').count();
            self.at += blank;
            if self.at < self.buffer.len() || self.ended {
                return Ok(());
            }
            self.fill()?;
        }
    }

    pub fn record(&mut self, separator: &Separator) -> io::Result<Option<Vec<u8>>> {
        if matches!(separator, Separator::BlankLines) {
            self.skip_leading_newlines()?;
        }
        let mut searched = 0;
        loop {
            if let Some(found) = self.find(separator, searched) {
                let record = self.buffer[self.at..self.at + found.end].to_vec();
                self.at += found.next;
                return Ok(Some(record));
            }
            if self.ended {
                break;
            }
            searched = self.buffer.len() - self.at;
            self.fill()?;
        }
        let mut last = self.buffer.split_off(self.at);
        self.buffer.clear();
        self.at = 0;
        if !matches!(separator, Separator::Byte(_)) && last.ends_with(b"\n") {
            last.pop();
        }
        Ok((!last.is_empty()).then_some(last))
    }

    fn close(self) -> f64 {
        drop(self.source);
        self.child.map_or(0.0, waited)
    }
}

fn waited(mut child: Child) -> f64 {
    let code = child.wait().ok().and_then(|status| status.code());
    code.map_or(-1.0, f64::from)
}

fn shell(command: &str) -> Command {
    let mut shell = Command::new(SHELL);
    shell.arg("-c").arg(command);
    shell
}

struct Writer {
    target: BufWriter<Box<dyn Write>>,
    child: Option<Child>,
}

impl Writer {
    fn open(sink: Sink, name: &str) -> io::Result<Self> {
        let (target, child): (Box<dyn Write>, _) = match (sink, name) {
            (Sink::File | Sink::Append, "/dev/stderr") => (Box::new(io::stderr()), None),
            (Sink::File, path) => (Box::new(File::create(path)?), None),
            (Sink::Append, path) => {
                let file = OpenOptions::new().append(true).create(true).open(path)?;
                (Box::new(file), None)
            }
            (Sink::Command, command) => {
                let mut child = shell(command).stdin(Stdio::piped()).spawn()?;
                let input = child.stdin.take().ok_or(io::ErrorKind::BrokenPipe)?;
                (Box::new(input), Some(child))
            }
        };
        Ok(Self {
            target: BufWriter::new(target),
            child,
        })
    }

    fn close(self) -> f64 {
        let written = self.target.into_inner().map(drop).is_ok();
        let status = self.child.map_or(0.0, waited);
        if written { status } else { -1.0 }
    }
}

pub struct Streams {
    stdout: BufWriter<io::Stdout>,
    interactive: bool,
    readers: HashMap<Text, Reader>,
    writers: HashMap<Text, Writer>,
}

pub fn path_of(name: &[u8]) -> io::Result<&str> {
    std::str::from_utf8(name).map_err(|_| io::ErrorKind::InvalidInput.into())
}

impl Streams {
    pub fn new() -> Self {
        Self {
            stdout: BufWriter::with_capacity(CHUNK_BYTES, io::stdout()),
            interactive: io::stdout().is_terminal(),
            readers: HashMap::new(),
            writers: HashMap::new(),
        }
    }

    pub fn print(&mut self, data: &[u8]) -> io::Result<()> {
        self.stdout.write_all(data)?;
        match self.interactive {
            true => self.stdout.flush(),
            false => Ok(()),
        }
    }

    pub fn write(&mut self, sink: Sink, name: &Text, data: &[u8]) -> io::Result<()> {
        if sink != Sink::Command && matches!(&name[..], b"-" | b"/dev/stdout") {
            return self.print(data);
        }
        if !self.writers.contains_key(name) {
            self.flush()?;
            let writer = Writer::open(sink, path_of(name)?)?;
            self.writers.insert(name.clone(), writer);
        }
        let Some(writer) = self.writers.get_mut(name) else {
            return Err(io::ErrorKind::NotFound.into());
        };
        writer.target.write_all(data)?;
        match &name[..] {
            b"/dev/stderr" => writer.target.flush(),
            _ => Ok(()),
        }
    }

    pub fn reader(&mut self, name: &Text, command: bool) -> io::Result<&mut Reader> {
        if !self.readers.contains_key(name) {
            self.flush()?;
            let reader = match command {
                true => Reader::command(path_of(name)?)?,
                false => Reader::file(path_of(name)?)?,
            };
            self.readers.insert(name.clone(), reader);
        }
        self.readers.get_mut(name).ok_or_else(|| io::ErrorKind::NotFound.into())
    }

    pub fn flush(&mut self) -> io::Result<()> {
        self.stdout.flush()?;
        self.writers.values_mut().try_for_each(|w| w.target.flush())
    }

    pub fn flush_one(&mut self, name: &Text) -> bool {
        match self.writers.get_mut(name) {
            Some(writer) => writer.target.flush().is_ok(),
            None => false,
        }
    }

    pub fn close(&mut self, name: &Text) -> f64 {
        let read = self.readers.remove(name).map(Reader::close);
        let written = self.writers.remove(name).map(Writer::close);
        written.or(read).unwrap_or(-1.0)
    }

    pub fn close_all(&mut self) -> io::Result<()> {
        let flushed = self.stdout.flush();
        self.writers.drain().for_each(|(_, writer)| {
            writer.close();
        });
        self.readers.drain().for_each(|(_, reader)| {
            reader.close();
        });
        flushed
    }

    pub fn system(&mut self, command: &[u8]) -> io::Result<f64> {
        self.flush()?;
        shell(path_of(command)?).spawn().map(waited)
    }
}
