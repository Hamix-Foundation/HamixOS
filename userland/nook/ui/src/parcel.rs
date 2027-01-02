use alloc::string::String;
use alloc::vec::Vec;

const SEPARATOR: u8 = 0;

pub fn pack<'a>(paths: impl IntoIterator<Item = &'a str>) -> Vec<u8> {
    let mut packed = Vec::new();
    for path in paths {
        if !packed.is_empty() {
            packed.push(SEPARATOR);
        }
        packed.extend_from_slice(path.as_bytes());
    }
    packed
}

fn is_plain(path: &str) -> bool {
    let is_step = |part: &str| !part.is_empty() && part != "." && part != "..";
    path.strip_prefix('/').is_some_and(|rest| rest.split('/').all(is_step))
}

pub fn unpack(packed: &[u8]) -> Vec<String> {
    packed
        .split(|&byte| byte == SEPARATOR)
        .filter_map(|path| core::str::from_utf8(path).ok())
        .filter(|path| is_plain(path))
        .map(String::from)
        .collect()
}

pub fn name_of(path: &str) -> &str {
    path.rsplit_once('/').map_or(path, |(_, name)| name)
}

pub fn can_enter(path: &str, folder: &str) -> bool {
    let holder = path.rsplit_once('/').map_or("", |(holder, _)| holder);
    let folder = folder.trim_end_matches('/');
    let is_within = folder
        .strip_prefix(path)
        .is_some_and(|rest| rest.is_empty() || rest.starts_with('/'));
    holder != folder && !is_within
}
