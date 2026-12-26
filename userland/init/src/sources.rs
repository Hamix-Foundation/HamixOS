use alloc::format;
use alloc::string::String;
use alloc::vec::Vec;

use hxinit_services::config::{self, Config};
use hxproto::vfs::{self, IO_BYTES, KIND_FILE, READ};
use hxproto::{Bytes, initrd};
use hxrt::ipc::Endpoint;
use hxrt::println;

const MAIN: &str = "etc/hxinit.conf";
const MAIN_ON_ROOT: &str = "/etc/hxinit.conf";
const INITRD: &str = "/svc/initrd";
const DIRECTORY: &str = "/etc/hx/services";
const SUFFIX: &str = ".svc";

fn from_initrd(path: &str) -> Option<Vec<u8>> {
    let files = initrd::Client::connect(Endpoint(hxrt::lookup(INITRD)?)).ok()?;
    let path = Bytes::<{ initrd::PATH_BYTES }>::from_slice(path.as_bytes())?;
    let size = usize::try_from(files.size(path).ok()?).ok()?;
    let mut data = Vec::new();
    while data.len() < size {
        let chunk = files.read(path, data.len() as u64).ok()?;
        if chunk.as_slice().is_empty() {
            return None;
        }
        data.extend_from_slice(chunk.as_slice());
    }
    Some(data)
}

fn from_files(root: &vfs::Client, path: &str) -> Option<Vec<u8>> {
    let file = root.open_path(path, READ, 0).ok()?;
    let mut data = Vec::new();
    let complete = loop {
        match file.read(IO_BYTES as u32) {
            Ok(chunk) if chunk.as_slice().is_empty() => break true,
            Ok(chunk) => data.extend_from_slice(chunk.as_slice()),
            Err(_) => break false,
        }
    };
    let _ = file.release();
    complete.then_some(data)
}

fn additions(root: &vfs::Client) -> Vec<String> {
    let Ok(directory) = root.open_path(DIRECTORY, READ | vfs::DIRECTORY, 0) else {
        return Vec::new();
    };
    let mut found = Vec::new();
    let mut cookie = 0;
    while let Ok(Some(entry)) = directory.read_dir(cookie) {
        cookie = entry.next;
        if let Ok(name) = core::str::from_utf8(entry.name.as_slice())
            && entry.kind == KIND_FILE
            && name.ends_with(SUFFIX)
        {
            found.push(format!("{DIRECTORY}/{name}"));
        }
    }
    let _ = directory.release();
    found.sort();
    found
}

fn parse(path: &str, data: Option<Vec<u8>>) -> Option<Config> {
    let Some(text) = data.and_then(|d| String::from_utf8(d).ok()) else {
        println!("hxinit: cannot read {path}");
        return None;
    };
    config::parse(&text)
        .inspect_err(|e| println!("hxinit: bad config {path}: line {}", e.0))
        .ok()
}

pub fn load(root: Option<&vfs::Client>) -> Option<Config> {
    let own = root.and_then(|root| parse(MAIN_ON_ROOT, from_files(root, MAIN_ON_ROOT)));
    let mut config = own.or_else(|| parse(MAIN, from_initrd(MAIN)))?;
    if let Some(root) = root {
        for path in additions(root) {
            if let Some(more) = parse(&path, from_files(root, &path)) {
                config.services.extend(more.services);
            }
        }
    }
    for (name, defect) in config.drop_defective() {
        println!("hxinit: bad config: service {name}: {defect:?}");
    }
    Some(config)
}
