use alloc::borrow::Cow;
use alloc::boxed::Box;
use alloc::string::String;
use alloc::vec::Vec;
use core::sync::atomic::{AtomicPtr, AtomicUsize, Ordering};

use hxproto::vfs::{self, IO_BYTES};
use hxrt::ipc::Endpoint;

use crate::desktop::{self, Entry};
use crate::fonts::{Face, Fonts};
use crate::icons;
use crate::icons::Icon;
use crate::parcel;
use crate::places::Places;

const VFS: &str = "/svc/vfs";
const SYSTEM_CONFIG: &str = "/etc/nook.conf";
const USER_CONFIG_DIRECTORY: &str = ".config";
const USER_CONFIG: &str = "nook.conf";
const ICON_PLACES: &str = "nook-icons";
pub const THEMES: &str = "/usr/share/nook/themes";
const SANS: &str = "/usr/share/fonts/noto/NotoSans-Regular.ttf";
const SANS_BOLD: &str = "/usr/share/fonts/noto/NotoSans-Bold.ttf";
const MONO: &str = "/usr/share/fonts/noto/NotoSansMono-Regular.ttf";
const FILE_MODE: u16 = 0o644;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum FileError {
    NoService,
    Open,
    Io,
    IntoItself,
}

static VFS_ROOT: AtomicUsize = AtomicUsize::new(0);

pub fn vfs_root() -> Option<vfs::Client> {
    let known = VFS_ROOT.load(Ordering::Acquire);
    if known != 0 {
        return Some(vfs::Client::adopt(Endpoint(known)));
    }
    let root = match hxrt::lookup(vfs::ROOT_HANDLE) {
        Some(given) => vfs::Client::adopt(Endpoint(given)),
        None => vfs::attach(Endpoint(hxrt::lookup(VFS)?)).ok()?,
    };
    VFS_ROOT.store(root.endpoint().0, Ordering::Release);
    Some(root)
}

pub fn read_bytes(path: &str) -> Option<Vec<u8>> {
    read_limited(path, usize::MAX)
}

pub fn read_limited(path: &str, limit: usize) -> Option<Vec<u8>> {
    let file = vfs_root()?.open_path(path, vfs::READ, 0).ok()?;
    let mut bytes = Vec::new();
    let complete = loop {
        match file.read(IO_BYTES as u32) {
            Ok(chunk) if chunk.as_slice().len() > limit - bytes.len() => break false,
            Ok(chunk) if !chunk.as_slice().is_empty() => bytes.extend_from_slice(chunk.as_slice()),
            Ok(_) => break true,
            Err(_) => break false,
        }
    };
    let _ = file.release();
    complete.then_some(bytes)
}

pub fn read_file(path: &str) -> Option<String> {
    String::from_utf8(read_bytes(path)?).ok()
}

pub fn write_file(path: &str, bytes: &[u8]) -> Result<(), FileError> {
    write_as(path, bytes, FILE_MODE)
}

pub fn write_private_file(path: &str, bytes: &[u8]) -> Result<(), FileError> {
    write_as(path, bytes, PRIVATE_MODE)
}

fn write_as(path: &str, bytes: &[u8], mode: u16) -> Result<(), FileError> {
    let flags = vfs::WRITE | vfs::CREATE | vfs::TRUNCATE;
    let file = vfs_root()
        .ok_or(FileError::NoService)?
        .open_path(path, flags, mode)
        .map_err(|_| FileError::Open)?;
    let written = file.write_all(bytes);
    let _ = file.release();
    written.map_err(|_| FileError::Io)
}

const DIRECTORY_MODE: u16 = 0o755;
const PRIVATE_MODE: u16 = 0o600;

pub fn is_directory(path: &str) -> bool {
    vfs_root()
        .zip(vfs::path(path).ok())
        .and_then(|(r, p)| r.stat_at(p).ok())
        .is_some_and(|s| s.kind == vfs::KIND_DIRECTORY)
}

pub fn file_size(path: &str) -> Option<u64> {
    vfs_root()
        .zip(vfs::path(path).ok())
        .and_then(|(r, p)| r.stat_at(p).ok())
        .map(|s| s.size)
}

pub fn copy_tree(from: &str, to: &str) -> Result<(), FileError> {
    if to.starts_with(from) && to[from.len()..].starts_with('/') {
        return Err(FileError::IntoItself);
    }
    if !is_directory(from) {
        let bytes = read_bytes(from).ok_or(FileError::Open)?;
        return write_file(to, &bytes);
    }
    make_dir(to)?;
    for name in list_dir(from) {
        let base = from.trim_end_matches('/');
        let target = to.trim_end_matches('/');
        copy_tree(&alloc::format!("{base}/{name}"), &alloc::format!("{target}/{name}"))?;
    }
    Ok(())
}

pub fn make_dir(path: &str) -> Result<(), FileError> {
    let root = vfs_root().ok_or(FileError::NoService)?;
    let wire = vfs::path(path).map_err(|_| FileError::Open)?;
    root.make_dir(wire, DIRECTORY_MODE).map_err(|_| FileError::Io)
}

pub fn remove_tree(path: &str) -> Result<(), FileError> {
    let root = vfs_root().ok_or(FileError::NoService)?;
    let directory = is_directory(path);
    if directory {
        for name in list_dir(path) {
            remove_tree(&alloc::format!("{}/{name}", path.trim_end_matches('/')))?;
        }
    }
    let wire = vfs::path(path).map_err(|_| FileError::Open)?;
    root.remove(wire, directory).map_err(|_| FileError::Io)
}

pub fn rename_path(from: &str, to: &str) -> Result<(), FileError> {
    let root = vfs_root().ok_or(FileError::NoService)?;
    let from = vfs::path(from).map_err(|_| FileError::Open)?;
    let to = vfs::path(to).map_err(|_| FileError::Open)?;
    root.rename(from, hxproto::Cap::Slot(root.endpoint().0), to)
        .map_err(|_| FileError::Io)
}

pub fn free_name(directory: &str, wanted: &str) -> String {
    let base = directory.trim_end_matches('/');
    let taken = |name: &str| exists(&alloc::format!("{base}/{name}"));
    if !taken(wanted) {
        return String::from(wanted);
    }
    let (stem, extension) = match wanted.rsplit_once('.') {
        Some((stem, extension)) if !stem.is_empty() => (stem, alloc::format!(".{extension}")),
        _ => (wanted, String::new()),
    };
    (2..)
        .map(|n| alloc::format!("{stem} {n}{extension}"))
        .find(|name| !taken(name))
        .unwrap_or_else(|| String::from(wanted))
}

pub fn bring(path: &str, folder: &str) -> Result<String, FileError> {
    if !parcel::can_enter(path, folder) {
        return Err(FileError::IntoItself);
    }
    if !exists(path) {
        return Err(FileError::Open);
    }
    let name = free_name(folder, parcel::name_of(path));
    let target = alloc::format!("{}/{name}", folder.trim_end_matches('/'));
    if rename_path(path, &target).is_err()
        && let Err(e) = copy_tree(path, &target)
    {
        let _ = remove_tree(&target);
        return Err(e);
    }
    Ok(name)
}

pub fn unique_path(directory: &str, stem: &str, extension: &str) -> String {
    let base = directory.trim_end_matches('/');
    let mut candidate = alloc::format!("{base}/{stem}{extension}");
    let mut n = 2;
    while exists(&candidate) {
        candidate = alloc::format!("{base}/{stem} {n}{extension}");
        n += 1;
    }
    candidate
}

pub const APPLICATION_DIRS: [&str; 2] = ["/usr/share/applications", "/usr/local/share/applications"];
const ICON_DIRS: [&str; 3] = [
    "/usr/share/icons/hicolor/scalable/apps",
    "/usr/local/share/icons/hicolor/scalable/apps",
    "/usr/share/pixmaps",
];
const DESKTOP_SUFFIX: &str = ".desktop";
const SVG_SUFFIX: &str = ".svg";
const SEARCH_PATH: [&str; 4] = ["/bin", "/usr/bin", "/usr/local/bin", "/sbin"];

pub fn list_dir(path: &str) -> Vec<String> {
    let Some(dir) = vfs_root().and_then(|r| r.open_path(path, vfs::READ | vfs::DIRECTORY, 0).ok()) else {
        return Vec::new();
    };
    let mut names = Vec::new();
    let mut cookie = 0;
    while let Ok(Some(entry)) = dir.read_dir(cookie) {
        cookie = entry.next;
        if let Ok(name) = core::str::from_utf8(entry.name.as_slice())
            && name != "."
            && name != ".."
        {
            names.push(String::from(name));
        }
    }
    let _ = dir.release();
    names
}

pub fn home_directory() -> Option<String> {
    hxrt::environment()
        .find_map(|v| v.strip_prefix(b"HOME="))
        .and_then(|h| core::str::from_utf8(h).ok())
        .filter(|h| h.starts_with('/'))
        .map(String::from)
}

pub fn exists(path: &str) -> bool {
    vfs_root()
        .zip(vfs::path(path).ok())
        .is_some_and(|(r, p)| r.stat_at(p).is_ok())
}

pub fn applications() -> Vec<Entry> {
    let mut found: Vec<Entry> = Vec::new();
    for dir in APPLICATION_DIRS {
        let mut names = list_dir(dir);
        names.sort();
        for name in names.iter().filter(|n| n.ends_with(DESKTOP_SUFFIX)) {
            if found.iter().any(|e| e.id == *name) {
                continue;
            }
            let path = alloc::format!("{dir}/{name}");
            match read_file(&path).map(|text| desktop::parse(name, &text)) {
                Some(Ok(entry)) => found.push(entry),
                Some(Err(e)) => hxrt::println!("nook: skipping {path}: {e:?}"),
                None => hxrt::println!("nook: cannot read {path}"),
            }
        }
    }
    found.retain(|e| !e.hidden);
    found.sort_by_cached_key(|e| e.name.to_lowercase());
    found
}

pub fn load_icon(name: Option<&str>) -> Icon {
    let Some(name) = name.filter(|n| !n.is_empty()) else {
        return icons::APPLICATION;
    };
    let candidates: Vec<String> = match name.starts_with('/') {
        true => alloc::vec![String::from(name)],
        false => ICON_DIRS
            .iter()
            .map(|d| alloc::format!("{d}/{name}{SVG_SUFFIX}"))
            .collect(),
    };
    candidates
        .iter()
        .find_map(|path| read_file(path))
        .map(|svg| Icon {
            name: Cow::Owned(String::from(name)),
            svg: Cow::Owned(svg),
        })
        .or_else(|| icons::builtin(name))
        .unwrap_or(icons::APPLICATION)
}

pub fn resolve_program(program: &str) -> Option<String> {
    match program.contains('/') {
        true => exists(program).then(|| String::from(program)),
        false => SEARCH_PATH
            .iter()
            .map(|dir| alloc::format!("{dir}/{program}"))
            .find(|path| exists(path)),
    }
}

pub fn setting(text: &str, key: &str) -> Option<String> {
    text.lines()
        .map(|l| l.split('#').next().unwrap_or("").trim())
        .filter_map(|l| l.split_once('='))
        .find(|(k, _)| k.trim() == key)
        .map(|(_, v)| String::from(v.trim()))
        .filter(|v| !v.is_empty() && !v.contains('/'))
}

fn user_config_directory() -> Option<String> {
    let home = hxrt::environment()
        .filter_map(|entry| core::str::from_utf8(entry).ok())
        .find_map(|entry| entry.strip_prefix("HOME="))
        .filter(|home| home.starts_with('/'))?;
    Some(alloc::format!("{}/{USER_CONFIG_DIRECTORY}", home.trim_end_matches('/')))
}

fn user_config() -> String {
    read_user_file(USER_CONFIG)
}

fn read_user_file(name: &str) -> String {
    user_config_directory()
        .and_then(|directory| read_file(&alloc::format!("{directory}/{name}")))
        .unwrap_or_default()
}

fn write_user_file(name: &str, text: &str) -> Result<(), FileError> {
    let directory = user_config_directory().ok_or(FileError::Open)?;
    if !is_directory(&directory) {
        make_dir(&directory)?;
    }
    write_file(&alloc::format!("{directory}/{name}"), text.as_bytes())
}

pub fn icon_places() -> Places {
    Places::parse(&read_user_file(ICON_PLACES))
}

pub fn save_icon_places(places: &Places) -> Result<(), FileError> {
    write_user_file(ICON_PLACES, &places.text())
}

pub fn read_config() -> String {
    let system = read_file(SYSTEM_CONFIG).unwrap_or_default();
    alloc::format!("{}\n{system}", user_config())
}

pub fn config_value(key: &str) -> Option<String> {
    setting(&read_config(), key)
}

pub fn save_setting(key: &str, value: &str) -> Result<(), FileError> {
    save_settings(&[(key, String::from(value))])
}

pub fn save_settings(settings: &[(&str, String)]) -> Result<(), FileError> {
    let current = user_config();
    let mut lines: Vec<String> = current
        .lines()
        .filter(|l| {
            let key = l.split('=').next().map(str::trim);
            settings.iter().all(|&(changed, _)| key != Some(changed))
        })
        .map(String::from)
        .collect();
    lines.extend(settings.iter().map(|(key, value)| alloc::format!("{key} = {value}")));
    let mut text = lines.join("\n");
    text.push('\n');
    write_user_file(USER_CONFIG, &text)
}

struct FontFiles {
    sans: Option<&'static [u8]>,
    bold: Option<&'static [u8]>,
    mono: Option<&'static [u8]>,
}

static FONT_FILES: AtomicPtr<FontFiles> = AtomicPtr::new(core::ptr::null_mut());

fn leaked(path: &str) -> Option<&'static [u8]> {
    Some(Box::leak(read_bytes(path)?.into_boxed_slice()))
}

fn font_files() -> &'static FontFiles {
    let loaded = FONT_FILES.load(Ordering::Acquire);
    if !loaded.is_null() {
        return unsafe { &*loaded };
    }
    let files = Box::leak(Box::new(FontFiles {
        sans: leaked(SANS),
        bold: leaked(SANS_BOLD),
        mono: leaked(MONO),
    }));
    match FONT_FILES.compare_exchange(core::ptr::null_mut(), files, Ordering::AcqRel, Ordering::Acquire) {
        Ok(_) => files,
        Err(winner) => unsafe { &*winner },
    }
}

pub fn load_fonts() -> Option<Fonts> {
    let files = font_files();
    let face = |bytes: Option<&'static [u8]>| bytes.and_then(Face::parse);
    Fonts::new(face(files.sans), face(files.bold), face(files.mono))
}
