use alloc::collections::BTreeMap;

use hxproto::initrd::{CHUNK_BYTES, Entry, Error, PATH_BYTES, Server, Service};
use hxproto::transport::{BULK_BYTES, Bulk, Listener};
use hxproto::{Bytes, Caller, Cap};
use hxrt::ipc::Endpoint;
use hxrt::sys::abi::Error as KernelError;
use hxrt::{println, thread};
use microhx_boot::cpio::Archive;

const WINDOWS: usize = 4;

struct Files {
    archive: Archive<'static>,
    windows: BTreeMap<usize, Bulk>,
}

fn slice_from(data: &[u8], offset: u64, limit: usize) -> Result<&[u8], Error> {
    let start = usize::try_from(offset)
        .ok()
        .filter(|&o| o <= data.len())
        .ok_or(Error::BadOffset)?;
    Ok(&data[start..data.len().min(start + limit)])
}

impl Files {
    fn window(&mut self, client: usize) -> Result<&mut Bulk, Error> {
        if !self.windows.contains_key(&client) {
            if self.windows.len() == WINDOWS {
                return Err(Error::NoWindow);
            }
            let bulk = Bulk::create().map_err(|_| Error::NoWindow)?;
            self.windows.insert(client, bulk);
        }
        self.windows.get_mut(&client).ok_or(Error::NoWindow)
    }

    fn file(&self, path: &Bytes<PATH_BYTES>) -> Result<&'static [u8], Error> {
        let path = core::str::from_utf8(path.as_slice()).map_err(|_| Error::NotFound)?;
        match self.archive.find(path) {
            Ok(Some(entry)) if entry.is_regular() || entry.is_symlink() => Ok(entry.data),
            _ => Err(Error::NotFound),
        }
    }
}

impl Server for Files {
    fn size(&mut self, _: &Caller, path: Bytes<PATH_BYTES>) -> Result<u64, Error> {
        self.file(&path).map(|data| data.len() as u64)
    }

    fn read(&mut self, _: &Caller, path: Bytes<PATH_BYTES>, offset: u64) -> Result<Bytes<CHUNK_BYTES>, Error> {
        Bytes::from_slice(slice_from(self.file(&path)?, offset, CHUNK_BYTES)?).ok_or(Error::BadOffset)
    }

    fn window_page(&mut self, caller: &Caller, index: u8) -> Result<Cap, Error> {
        self.window(caller.badge)?
            .page(index)
            .map(Cap::Slot)
            .ok_or(Error::BadOffset)
    }

    fn read_window(&mut self, caller: &Caller, path: Bytes<PATH_BYTES>, offset: u64) -> Result<u32, Error> {
        let data = slice_from(self.file(&path)?, offset, BULK_BYTES)?;
        let window = self.window(caller.badge)?;
        window.bytes_mut()[..data.len()].copy_from_slice(data);
        Ok(data.len() as u32)
    }

    fn list(&mut self, _: &Caller, index: u64) -> Result<Option<Entry>, Error> {
        let index = usize::try_from(index).map_err(|_| Error::BadOffset)?;
        Ok(self
            .archive
            .entries()
            .map_while(Result::ok)
            .filter_map(|e| self.archive.resolve(e).ok())
            .filter_map(|e| {
                Bytes::from_slice(e.name.trim_start_matches("./").as_bytes()).map(|name| Entry {
                    name,
                    size: e.data.len() as u64,
                    mode: e.mode,
                    uid: e.uid,
                    gid: e.gid,
                })
            })
            .filter(|e| !e.name.as_slice().is_empty() && e.name.as_slice() != b".")
            .nth(index))
    }
}

pub fn serve(endpoint: Endpoint, archive: Archive<'static>) -> Result<(), KernelError> {
    let handle = thread::spawn(move || match Listener::new(endpoint) {
        Ok(mut listener) => listener.serve(
            &mut Service(Files {
                archive,
                windows: BTreeMap::new(),
            }),
            |_| false,
        ),
        Err(e) => println!("hxroot: initrd listener: {e:?}"),
    })?;
    drop(handle);
    Ok(())
}
