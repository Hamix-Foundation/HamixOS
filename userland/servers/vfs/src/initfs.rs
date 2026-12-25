use alloc::vec::Vec;

use hxproto::Cap;
use hxproto::initrd::{self, CHUNK_BYTES, MODE_DIRECTORY, MODE_REGULAR, MODE_SYMLINK, MODE_TYPE_MASK};
use hxproto::transport::Bulk;
use hxproto::vfs::{BLOCK_BYTES, Error, FsStat, PERMISSION_BITS};

use crate::clock::{self, Times};
use crate::fs::{Attributes, Entry, FileSystem, Kind, Name, NodeId, Owner, valid_name};

const SYNTHETIC_DIRECTORY_MODE: u16 = 0o555;
const ROOT: usize = 0;

#[derive(Debug, PartialEq, Eq)]
pub enum LoadError {
    Initrd(initrd::Error),
    BadEntry,
    Conflict,
}

struct Node {
    name: Name,
    source: initrd::Entry,
    parent: usize,
    kind: Kind,
    mode: u16,
    children: Vec<usize>,
}

pub struct InitFs {
    files: initrd::Client,
    window: Option<Bulk>,
    nodes: Vec<Node>,
    stored: u64,
    mounted: Times,
}

fn index(node: NodeId) -> usize {
    node.0 as usize
}

impl InitFs {
    pub fn load(files: initrd::Client) -> Result<Self, LoadError> {
        let window = Bulk::receive(|i| {
            files.window_page(i).map(|cap| match cap {
                Cap::Slot(frame) => Some(frame),
                Cap::Badge(_) => None,
            })
        })
        .ok();
        let mut fs = Self {
            files,
            window,
            nodes: Vec::new(),
            stored: 0,
            mounted: Times::all(clock::now()),
        };
        fs.nodes.push(Node {
            name: Name::new(),
            source: initrd::Entry::default(),
            parent: ROOT,
            kind: Kind::Directory,
            mode: SYNTHETIC_DIRECTORY_MODE,
            children: Vec::new(),
        });
        for i in 0.. {
            match fs.files.list(i).map_err(LoadError::Initrd)? {
                Some(entry) => fs.add(entry)?,
                None => break,
            }
        }
        Ok(fs)
    }

    fn add(&mut self, entry: initrd::Entry) -> Result<(), LoadError> {
        let kind = match entry.mode & MODE_TYPE_MASK {
            MODE_DIRECTORY => Kind::Directory,
            MODE_REGULAR => Kind::File,
            MODE_SYMLINK => Kind::Symlink,
            _ => return Ok(()),
        };
        let path = entry.name.as_slice();
        let mut dir = ROOT;
        let mut components = path.split(|&b| b == b'/').filter(|c| !c.is_empty()).peekable();
        while let Some(name) = components.next() {
            valid_name(name).map_err(|_| LoadError::BadEntry)?;
            let last = components.peek().is_none();
            dir = match (self.child(dir, name), last) {
                (Some(existing), false) => existing,
                (Some(existing), true) => {
                    if kind != Kind::Directory || self.nodes[existing].kind != Kind::Directory {
                        return Err(LoadError::Conflict);
                    }
                    self.nodes[existing].mode = entry.mode as u16 & PERMISSION_BITS;
                    self.nodes[existing].source = entry;
                    return Ok(());
                }
                (None, false) => self.insert(dir, name, Kind::Directory, SYNTHETIC_DIRECTORY_MODE, None),
                (None, true) => {
                    self.stored += entry.size;
                    self.insert(dir, name, kind, entry.mode as u16 & PERMISSION_BITS, Some(entry));
                    return Ok(());
                }
            };
            if self.nodes[dir].kind != Kind::Directory {
                return Err(LoadError::Conflict);
            }
        }
        Ok(())
    }

    fn child(&self, dir: usize, name: &[u8]) -> Option<usize> {
        self.nodes[dir]
            .children
            .iter()
            .copied()
            .find(|&c| self.nodes[c].name.as_slice() == name)
    }

    fn insert(&mut self, dir: usize, name: &[u8], kind: Kind, mode: u16, source: Option<initrd::Entry>) -> usize {
        let id = self.nodes.len();
        self.nodes.push(Node {
            name: Name::from_slice(name).unwrap_or_default(),
            source: source.unwrap_or_default(),
            parent: dir,
            kind,
            mode,
            children: Vec::new(),
        });
        self.nodes[dir].children.push(id);
        id
    }

    fn node(&self, node: NodeId) -> Result<&Node, Error> {
        self.nodes.get(index(node)).ok_or(Error::NotFound)
    }

    fn directory(&self, node: NodeId) -> Result<&Node, Error> {
        let n = self.node(node)?;
        match n.kind {
            Kind::Directory => Ok(n),
            Kind::File | Kind::Character | Kind::Socket | Kind::Fifo | Kind::Symlink => Err(Error::NotDirectory),
        }
    }
}

impl InitFs {
    fn read_chunk(&self, name: initrd::Path, at: u64, buf: &mut [u8]) -> Result<usize, Error> {
        let chunk = self.files.read(name, at).map_err(|_| Error::Io)?;
        let data = chunk.as_slice();
        let take = data.len().min(buf.len());
        buf[..take].copy_from_slice(&data[..take]);
        Ok(take)
    }

    fn read_window(&self, window: &Bulk, name: initrd::Path, at: u64, buf: &mut [u8]) -> Result<usize, Error> {
        let got = self.files.read_window(name, at).map_err(|_| Error::Io)? as usize;
        let data = window.bytes().get(..got).ok_or(Error::Io)?;
        let take = data.len().min(buf.len());
        buf[..take].copy_from_slice(&data[..take]);
        Ok(take)
    }
}

impl FileSystem for InitFs {
    fn root(&self) -> NodeId {
        NodeId(ROOT as u64)
    }

    fn attributes(&self, node: NodeId) -> Result<Attributes, Error> {
        let n = self.node(node)?;
        let size = match n.kind {
            Kind::File | Kind::Character | Kind::Symlink => n.source.size,
            Kind::Directory | Kind::Socket | Kind::Fifo => 0,
        };
        Ok(Attributes {
            kind: n.kind,
            mode: n.mode,
            owner: Owner {
                uid: n.source.uid,
                gid: n.source.gid,
            },
            links: match n.kind {
                Kind::File | Kind::Character | Kind::Socket | Kind::Fifo | Kind::Symlink => 1,
                Kind::Directory => {
                    2 + n
                        .children
                        .iter()
                        .filter(|&&c| self.nodes[c].kind == Kind::Directory)
                        .count() as u32
                }
            },
            size,
            stored: size,
            times: self.mounted,
            version: 0,
        })
    }

    fn lookup(&self, dir: NodeId, name: &[u8]) -> Result<NodeId, Error> {
        self.directory(dir)?;
        self.child(index(dir), name)
            .map(|c| NodeId(c as u64))
            .ok_or(Error::NotFound)
    }

    fn parent(&self, dir: NodeId) -> Result<NodeId, Error> {
        self.directory(dir).map(|n| NodeId(n.parent as u64))
    }

    fn entry(&self, dir: NodeId, cookie: u64) -> Result<Option<Entry>, Error> {
        let n = self.directory(dir)?;
        let Ok(position) = usize::try_from(cookie) else {
            return Ok(None);
        };
        Ok(n.children.get(position).map(|&c| Entry {
            name: self.nodes[c].name,
            node: NodeId(c as u64),
            kind: self.nodes[c].kind,
            next: cookie + 1,
        }))
    }

    fn read(&self, node: NodeId, offset: u64, buf: &mut [u8]) -> Result<usize, Error> {
        let n = self.node(node)?;
        if n.kind == Kind::Directory {
            return Err(Error::IsDirectory);
        }
        let mut filled = 0;
        while filled < buf.len() {
            let at = offset.checked_add(filled as u64).ok_or(Error::Invalid)?;
            if at >= n.source.size {
                break;
            }
            let wanted = buf.len() - filled;
            let taken = match &self.window {
                Some(window) if wanted > CHUNK_BYTES => {
                    self.read_window(window, n.source.name, at, &mut buf[filled..])?
                }
                _ => self.read_chunk(n.source.name, at, &mut buf[filled..])?,
            };
            if taken == 0 {
                break;
            }
            filled += taken;
        }
        Ok(filled)
    }

    fn kind_name(&self) -> &'static str {
        "initfs"
    }

    fn usage(&self) -> FsStat {
        FsStat {
            block_size: BLOCK_BYTES as u32,
            blocks: self.stored.div_ceil(BLOCK_BYTES),
            free: 0,
            files: self.nodes.len() as u64,
            free_files: 0,
            read_only: true,
        }
    }
}
