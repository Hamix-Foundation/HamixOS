use core::cell::OnceCell;

use hxproto::cred::Credentials;
use hxproto::proc::Error;
use hxproto::transport::{BULK_BYTES, Bulk};
use hxproto::vfs::{self, EXECUTE, IO_BYTES, Route, SET_GROUP_ID, SET_USER_ID, Status};
use hxproto::{Cap, initrd};

use hxrt::sys::abi::CPtr;
use hxspawn::{LoadError, Source};

use crate::images::Key;

pub struct Files<'a> {
    pub root: &'a vfs::Client,
    pub service: &'a vfs::Client,
}

struct Executable {
    file: vfs::Client,
    window: OnceCell<Option<Bulk>>,
}

impl Executable {
    fn window(&self) -> Option<&Bulk> {
        self.window.get_or_init(|| window_of(&self.file)).as_ref()
    }
}

enum Reader<'a> {
    File(Executable),
    Initrd(&'a initrd::Client, initrd::Path),
}

pub struct Image<'a> {
    reader: Reader<'a>,
    status: Option<Status>,
    size: usize,
}

fn open_error(e: vfs::Error) -> Error {
    match e {
        vfs::Error::NotFound | vfs::Error::NotDirectory | vfs::Error::NameTooLong => Error::NotFound,
        vfs::Error::PermissionDenied => Error::NoAccess,
        vfs::Error::NoMemory | vfs::Error::TooManyHandles => Error::NoMemory,
        _ => Error::BadImage,
    }
}

fn length(size: u64) -> Result<usize, Error> {
    usize::try_from(size).map_err(|_| Error::NoMemory)
}

fn window_of(file: &vfs::Client) -> Option<Bulk> {
    Bulk::receive(|i| {
        file.window_page(i).map(|cap| match cap {
            Cap::Slot(frame) => Some(frame),
            Cap::Badge(_) => None,
        })
    })
    .ok()
}

fn executable(files: &Files, path: &[u8]) -> Result<(Status, vfs::Client), vfs::Error> {
    let route = Route::find(files.root, path)?;
    let checked = vfs::handle(route.directory(files.root).open(route.path, EXECUTE, 0)?)?;
    let opened = opened_image(files, checked.endpoint().0);
    let _ = checked.release();
    opened
}

fn opened_image(files: &Files, file: CPtr) -> Result<(Status, vfs::Client), vfs::Error> {
    let status = files.service.image_status(Cap::Slot(file))?;
    let image = files.service.open_image(Cap::Slot(file))?;
    Ok((status, vfs::handle(image)?))
}

fn fill(out: &mut [u8], data: &[u8]) -> Result<usize, Error> {
    let count = data.len().min(out.len());
    if count == 0 {
        return Err(Error::BadImage);
    }
    out[..count].copy_from_slice(&data[..count]);
    Ok(count)
}

impl<'a> Image<'a> {
    pub fn open(files: Option<Files>, initrd: &'a initrd::Client, path: &[u8]) -> Result<Self, Error> {
        let Some(files) = files else {
            let path = initrd::Path::from_slice(path).ok_or(Error::NotFound)?;
            let size = initrd.size(path).map_err(|_| Error::NotFound)?;
            return Ok(Self {
                reader: Reader::Initrd(initrd, path),
                status: None,
                size: length(size)?,
            });
        };
        Self::opened(executable(&files, path))
    }

    pub fn of(files: &Files, file: CPtr) -> Result<Self, Error> {
        Self::opened(opened_image(files, file))
    }

    fn opened(opened: Result<(Status, vfs::Client), vfs::Error>) -> Result<Self, Error> {
        let (status, file) = opened.map_err(open_error)?;
        match length(status.size) {
            Ok(size) => Ok(Self {
                reader: Reader::File(Executable {
                    window: OnceCell::new(),
                    file,
                }),
                status: Some(status),
                size,
            }),
            Err(e) => {
                let _ = file.release();
                Err(e)
            }
        }
    }

    pub fn read_head(&self, out: &mut [u8]) -> Result<usize, Error> {
        let wanted = out.len().min(self.size);
        let mut read = 0;
        while read < wanted {
            read += self.read_part(read, &mut out[read..wanted])?;
        }
        Ok(read)
    }

    fn read_part(&self, offset: usize, out: &mut [u8]) -> Result<usize, Error> {
        match &self.reader {
            Reader::File(source) => {
                let window = (out.len() > IO_BYTES).then(|| source.window()).flatten();
                let Some(window) = window else {
                    let chunk = source
                        .file
                        .read_at(offset as u64, IO_BYTES as u32)
                        .map_err(open_error)?;
                    return fill(out, chunk.as_slice());
                };
                let wanted = out.len().min(BULK_BYTES) as u32;
                let got = source.file.read_window_at(offset as u64, wanted).map_err(open_error)? as usize;
                let data = window.bytes().get(..got).ok_or(Error::BadImage)?;
                fill(out, data)
            }
            Reader::Initrd(initrd, path) => {
                let chunk = initrd.read(*path, offset as u64).map_err(|_| Error::NotFound)?;
                fill(out, chunk.as_slice())
            }
        }
    }

    pub fn key(&self) -> Option<Key> {
        self.status.map(|s| Key {
            device: s.device,
            inode: s.inode,
            version: s.version,
            size: s.size,
        })
    }

    pub fn credentials(&self, inherited: Credentials) -> Credentials {
        let mut c = inherited;
        if let Some(status) = self.status {
            if status.mode & SET_USER_ID != 0 {
                c.euid = status.uid;
            }
            if status.mode & SET_GROUP_ID != 0 {
                c.egid = status.gid;
            }
        }
        c.suid = c.euid;
        c.sgid = c.egid;
        c
    }

    pub fn close(self) {
        if let Reader::File(Executable { file, window }) = self.reader {
            drop(window);
            let _ = file.release();
        }
    }
}

impl Source for Image<'_> {
    fn size(&self) -> usize {
        self.size
    }

    fn read_at(&self, offset: usize, out: &mut [u8]) -> Result<(), LoadError> {
        let mut done = 0;
        while done < out.len() {
            done += self
                .read_part(offset + done, &mut out[done..])
                .map_err(|_| LoadError::Read)?;
        }
        Ok(())
    }
}
