use std::cell::RefCell;
use std::collections::BTreeMap;
use std::collections::HashMap;
use std::fs::File;
use std::io::{self, BufRead, BufReader, BufWriter, Read, Stdout, Write};

pub type Status = i32;

pub struct Tool<'a> {
    pub name: &'a str,
    pub status: Status,
}

impl Tool<'_> {
    pub fn warn(&mut self, text: impl AsRef<str>) {
        eprintln!("{}: {}", self.name, text.as_ref());
        self.status = 1;
    }

    pub fn fail(&mut self, path: &str, e: &io::Error) {
        self.warn(format!("{path}: {}", describe(e)));
    }

    pub fn usage(&mut self, text: &str) -> Status {
        eprintln!("usage: {} {text}", self.name);
        2
    }
}

pub fn describe(e: &io::Error) -> String {
    match e.raw_os_error() {
        Some(code) => hxposix::Errno(code).describe(),
        None => e.to_string(),
    }
}

pub struct Flags {
    set: BTreeMap<char, Vec<String>>,
    pub operands: Vec<String>,
}

impl Flags {
    pub fn parse(args: &[String], spec: &str) -> Result<Self, String> {
        let mut set: BTreeMap<char, Vec<String>> = BTreeMap::new();
        let mut operands = Vec::new();
        let mut i = 0;
        while let Some(arg) = args.get(i) {
            i += 1;
            if arg == "--" {
                operands.extend(args[i..].iter().cloned());
                break;
            }
            if !arg.starts_with('-') || arg == "-" || arg.len() < 2 {
                operands.push(arg.clone());
                operands.extend(args[i..].iter().cloned());
                break;
            }
            let letters: Vec<char> = arg[1..].chars().collect();
            let mut k = 0;
            while k < letters.len() {
                let c = letters[k];
                let at = spec.find(c).ok_or_else(|| format!("illegal option -- {c}"))?;
                if spec[at + c.len_utf8()..].starts_with(':') {
                    let rest: String = letters[k + 1..].iter().collect();
                    let value = match rest.is_empty() {
                        false => rest,
                        true => {
                            let v = args
                                .get(i)
                                .cloned()
                                .ok_or_else(|| format!("option requires an argument -- {c}"))?;
                            i += 1;
                            v
                        }
                    };
                    set.entry(c).or_default().push(value);
                    break;
                }
                set.entry(c).or_default();
                k += 1;
            }
        }
        Ok(Self { set, operands })
    }

    pub fn has(&self, c: char) -> bool {
        self.set.contains_key(&c)
    }

    pub fn value(&self, c: char) -> Option<&str> {
        self.set.get(&c).and_then(|v| v.last()).map(String::as_str)
    }

    pub fn values(&self, c: char) -> &[String] {
        self.set.get(&c).map_or(&[], Vec::as_slice)
    }
}

pub struct Output {
    writer: BufWriter<Stdout>,
    failure: Option<io::Error>,
}

impl Output {
    fn remember<T>(&mut self, outcome: io::Result<T>) -> io::Result<T> {
        if let Err(e) = &outcome
            && e.kind() != io::ErrorKind::Interrupted
        {
            self.failure.get_or_insert_with(|| match e.raw_os_error() {
                Some(code) => io::Error::from_raw_os_error(code),
                None => e.kind().into(),
            });
        }
        outcome
    }
}

impl Write for Output {
    fn write(&mut self, data: &[u8]) -> io::Result<usize> {
        let outcome = self.writer.write(data);
        self.remember(outcome)
    }

    fn flush(&mut self) -> io::Result<()> {
        match self.failure.take() {
            Some(e) => Err(e),
            None => self.writer.flush(),
        }
    }
}

pub fn output() -> Output {
    Output {
        writer: BufWriter::with_capacity(16 * 1024, io::stdout()),
        failure: None,
    }
}

pub fn open_input(path: &str) -> io::Result<Box<dyn BufRead>> {
    match path {
        "-" => Ok(Box::new(BufReader::new(io::stdin()))),
        p => Ok(Box::new(BufReader::new(File::open(p)?))),
    }
}

pub fn read_all(path: &str) -> io::Result<Vec<u8>> {
    let mut data = Vec::new();
    open_input(path)?.read_to_end(&mut data)?;
    Ok(data)
}

pub fn inputs(operands: &[String]) -> Vec<String> {
    match operands.is_empty() {
        true => vec!["-".to_string()],
        false => operands.to_vec(),
    }
}

pub fn lines(data: &[u8]) -> Vec<&[u8]> {
    let mut out: Vec<&[u8]> = data.split(|&b| b == b'\n').collect();
    if data.ends_with(b"\n") || data.is_empty() {
        out.pop();
    }
    out
}

pub fn finish(out: &mut impl Write, tool: &mut Tool) -> Status {
    if let Err(e) = out.flush()
        && e.kind() != io::ErrorKind::BrokenPipe
    {
        tool.warn(format!("write error: {}", describe(&e)));
    }
    tool.status
}

pub fn civil(seconds: i64) -> (i64, u32, u32, u32, u32, u32) {
    let days = seconds.div_euclid(86_400);
    let rest = seconds.rem_euclid(86_400) as u32;
    let z = days + 719_468;
    let era = z.div_euclid(146_097);
    let doe = z.rem_euclid(146_097);
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let day = (doy - (153 * mp + 2) / 5 + 1) as u32;
    let month = if mp < 10 { mp + 3 } else { mp - 9 } as u32;
    let year = yoe + era * 400 + i64::from(month <= 2);
    (year, month, day, rest / 3600, rest / 60 % 60, rest % 60)
}

pub const MONTHS: [&str; 12] = [
    "Jan", "Feb", "Mar", "Apr", "May", "Jun", "Jul", "Aug", "Sep", "Oct", "Nov", "Dec",
];
pub const WEEKDAYS: [&str; 7] = ["Thu", "Fri", "Sat", "Sun", "Mon", "Tue", "Wed"];

thread_local! {
    static USER_NAMES: RefCell<HashMap<u32, String>> = RefCell::new(HashMap::new());
    static GROUP_NAMES: RefCell<HashMap<u32, String>> = RefCell::new(HashMap::new());
}

fn remembered(
    names: &'static std::thread::LocalKey<RefCell<HashMap<u32, String>>>,
    id: u32,
    find: impl FnOnce() -> Option<String>,
) -> String {
    names.with(|n| {
        n.borrow_mut()
            .entry(id)
            .or_insert_with(|| find().unwrap_or_else(|| id.to_string()))
            .clone()
    })
}

pub fn user_name(uid: u32) -> String {
    remembered(&USER_NAMES, uid, || hxposix::user::by_uid(uid).map(|u| u.name))
}

pub fn group_name(gid: u32) -> String {
    remembered(&GROUP_NAMES, gid, || hxposix::user::group_by_gid(gid).map(|g| g.name))
}
