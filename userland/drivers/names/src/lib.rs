#![no_std]

extern crate alloc;

use alloc::string::String;

pub const PATH: &str = "usr/share/hwdata/pci.ids";

const COMPANY_ENDINGS: [&str; 5] = [" Corporation", " Corp.", " Inc.", " Limited", " Ltd."];

fn numbered(line: &str) -> Option<(u16, &str)> {
    let (id, name) = line.split_once("  ")?;
    (id.len() == 4).then_some(())?;
    Some((u16::from_str_radix(id, 16).ok()?, name.trim()))
}

fn bracketed(name: &str) -> Option<&str> {
    let (_, rest) = name.split_once('[')?;
    let (inside, _) = rest.split_once(']')?;
    (!inside.is_empty()).then_some(inside)
}

fn brand(vendor: &str) -> &str {
    if let Some(short) = bracketed(vendor) {
        return short.split('/').next().unwrap_or(short);
    }
    let name = vendor.split(',').next().unwrap_or(vendor);
    COMPANY_ENDINGS
        .iter()
        .find_map(|ending| name.strip_suffix(ending))
        .unwrap_or(name)
}

pub fn find(ids: &str, (vendor, device): (u16, u16)) -> Option<String> {
    let mut lines = ids.lines();
    let maker = lines
        .by_ref()
        .filter(|line| !line.starts_with(['\t', '#']))
        .find_map(|line| numbered(line).filter(|&(id, _)| id == vendor))
        .map(|(_, name)| brand(name))?;
    let model = lines
        .take_while(|line| line.starts_with(['\t', '#']))
        .filter_map(|line| line.strip_prefix('\t'))
        .find_map(|line| numbered(line).filter(|&(id, _)| id == device))
        .map(|(_, name)| bracketed(name).unwrap_or(name))?;
    Some(alloc::format!("{maker} {model}"))
}
