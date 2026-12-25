use std::fmt;
use std::fs::{self, OpenOptions};
use std::io::{self, Write};
use std::path::{Path, PathBuf};

pub const STATE: &str = "/var/lib/pantry";
const INSTALLED: &str = "/var/lib/pantry/installed";
const LOCK: &str = "/var/lib/pantry/lock";

#[derive(Debug)]
pub enum StoreError {
    Io(PathBuf, io::Error),
    Corrupt(PathBuf),
    Locked,
}

impl fmt::Display for StoreError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Io(path, e) => write!(f, "{}: {e}", path.display()),
            Self::Corrupt(path) => write!(f, "{}: damaged record", path.display()),
            Self::Locked => write!(f, "another pantry is running (remove {LOCK} if it is not)"),
        }
    }
}

#[derive(Clone, Debug)]
pub struct Installed {
    pub name: String,
    pub version: String,
    pub repository: String,
    pub explicit: bool,
    pub depends: Vec<String>,
    pub files: Vec<String>,
    pub directories: Vec<String>,
}

impl Installed {
    fn render(&self) -> String {
        let mut text = format!(
            "version {}\nrepository {}\nexplicit {}\ndepends {}\n",
            self.version,
            self.repository,
            if self.explicit { "yes" } else { "no" },
            self.depends.join(" ")
        );
        for file in &self.files {
            text.push_str(&format!("file {file}\n"));
        }
        for directory in &self.directories {
            text.push_str(&format!("directory {directory}\n"));
        }
        text
    }

    fn parse(name: &str, text: &str) -> Option<Self> {
        let mut record = Self {
            name: name.to_string(),
            version: String::new(),
            repository: String::new(),
            explicit: false,
            depends: Vec::new(),
            files: Vec::new(),
            directories: Vec::new(),
        };
        for line in text.lines() {
            let (key, value) = line.split_once(' ').unwrap_or((line, ""));
            match key {
                "version" => record.version = value.to_string(),
                "repository" => record.repository = value.to_string(),
                "explicit" => record.explicit = value == "yes",
                "depends" => record.depends = value.split_ascii_whitespace().map(str::to_string).collect(),
                "file" => record.files.push(hxpantry::install_path(value)?.to_string()),
                "directory" => record.directories.push(hxpantry::install_path(value)?.to_string()),
                _ => return None,
            }
        }
        hxpantry::valid_version(&record.version).then_some(record)
    }
}

fn io_error(path: &Path) -> impl FnOnce(io::Error) -> StoreError + '_ {
    move |e| StoreError::Io(path.to_path_buf(), e)
}

pub fn installed() -> Result<Vec<Installed>, StoreError> {
    let dir = Path::new(INSTALLED);
    let listing = match fs::read_dir(dir) {
        Ok(listing) => listing,
        Err(e) if e.kind() == io::ErrorKind::NotFound => return Ok(Vec::new()),
        Err(e) => return Err(StoreError::Io(dir.to_path_buf(), e)),
    };
    let mut records = Vec::new();
    for entry in listing {
        let path = entry.map_err(io_error(dir))?.path();
        let Some(name) = path
            .file_name()
            .and_then(|n| n.to_str())
            .filter(|n| hxpantry::valid_name(n))
        else {
            continue;
        };
        let text = fs::read_to_string(&path).map_err(io_error(&path))?;
        records.push(Installed::parse(name, &text).ok_or(StoreError::Corrupt(path.clone()))?);
    }
    records.sort_by(|a, b| a.name.cmp(&b.name));
    Ok(records)
}

pub fn save(record: &Installed) -> Result<(), StoreError> {
    let dir = Path::new(INSTALLED);
    fs::create_dir_all(dir).map_err(io_error(dir))?;
    let path = dir.join(&record.name);
    let temporary = dir.join(format!(".{}.new", record.name));
    fs::write(&temporary, record.render())
        .and_then(|()| fs::rename(&temporary, &path))
        .map_err(io_error(&path))
}

pub fn forget(name: &str) -> Result<(), StoreError> {
    let path = Path::new(INSTALLED).join(name);
    fs::remove_file(&path).map_err(io_error(&path))
}

pub struct Lock;

impl Lock {
    pub fn take() -> Result<Self, StoreError> {
        let state = Path::new(STATE);
        fs::create_dir_all(state).map_err(io_error(state))?;
        let mut file = match OpenOptions::new().write(true).create_new(true).open(LOCK) {
            Ok(file) => file,
            Err(e) if e.kind() == io::ErrorKind::AlreadyExists => return Err(StoreError::Locked),
            Err(e) => return Err(StoreError::Io(PathBuf::from(LOCK), e)),
        };
        let _ = writeln!(file, "{}", std::process::id());
        Ok(Self)
    }
}

impl Drop for Lock {
    fn drop(&mut self) {
        let _ = fs::remove_file(LOCK);
    }
}
