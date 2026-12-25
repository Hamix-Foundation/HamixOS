use alloc::string::String;
use alloc::vec::Vec;

use nook_ui::app::FileMode;

pub const USAGE: &str = "usage: nook-dialog open|save|folder [--title T] [--dir D] [--name N]\n       \
                         nook-dialog menu [--at X,Y] [--index] ITEM... (- separator, !ITEM disabled)";

pub struct UsageError(pub &'static str);

pub enum Kind {
    File(FileMode),
    Menu,
}

pub struct Request {
    pub kind: Kind,
    pub title: Option<String>,
    pub directory: Option<String>,
    pub name: Option<String>,
    pub at: Option<(i32, i32)>,
    pub index: bool,
    pub items: Vec<String>,
}

fn text(word: &[u8]) -> Result<String, UsageError> {
    core::str::from_utf8(word)
        .map(String::from)
        .map_err(|_| UsageError("arguments must be UTF-8"))
}

fn point(word: &str) -> Result<(i32, i32), UsageError> {
    let (x, y) = word.split_once(',').ok_or(UsageError("--at wants X,Y"))?;
    match (x.trim().parse(), y.trim().parse()) {
        (Ok(x), Ok(y)) => Ok((x, y)),
        _ => Err(UsageError("--at wants X,Y")),
    }
}

impl Request {
    pub fn parse<'a>(mut words: impl Iterator<Item = &'a [u8]>) -> Result<Self, UsageError> {
        let kind = match words.next() {
            Some(b"open") => Kind::File(FileMode::Open),
            Some(b"save") => Kind::File(FileMode::Save),
            Some(b"folder") => Kind::File(FileMode::Folder),
            Some(b"menu") => Kind::Menu,
            _ => return Err(UsageError("expected open, save, folder or menu")),
        };
        let mut request = Self {
            kind,
            title: None,
            directory: None,
            name: None,
            at: None,
            index: false,
            items: Vec::new(),
        };
        while let Some(word) = words.next() {
            let mut value = || words.next().ok_or(UsageError("option needs a value")).and_then(text);
            match word {
                b"--title" => request.title = Some(value()?),
                b"--dir" => request.directory = Some(value()?),
                b"--name" => request.name = Some(value()?),
                b"--at" => request.at = Some(point(&value()?)?),
                b"--index" => request.index = true,
                item if matches!(request.kind, Kind::Menu) => request.items.push(text(item)?),
                _ => return Err(UsageError("unknown argument")),
            }
        }
        if matches!(request.kind, Kind::Menu) && request.items.iter().all(|i| i == "-") {
            return Err(UsageError("a menu needs at least one item"));
        }
        Ok(request)
    }
}
