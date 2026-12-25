use alloc::boxed::Box;
use alloc::vec::Vec;

use hxproto::Bytes;
use hxproto::vfs::{Error, MountOptions, Mounted, NAME_BYTES, PATH_BYTES};

use crate::access::{self, LOOKUP};
use crate::fs::{Attributes, FileSystem, Kind, Name, NodeId};
use crate::view::{Place, Viewer};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Vnode {
    pub mount: usize,
    pub node: NodeId,
}

struct Mount {
    fs: Box<dyn FileSystem>,
    covers: Option<Vnode>,
    options: MountOptions,
    point: Vec<u8>,
}

pub struct Namespace {
    mounts: Vec<Mount>,
}

pub struct Parent<'a> {
    pub dir: Vnode,
    pub name: &'a [u8],
    pub trailing_slash: bool,
}

struct Found {
    node: Vnode,
    entry: Option<(Vnode, Name)>,
}

pub const SYMLINK_LIMIT: u32 = 32;
const EXPANDED_PATH_BYTES: usize = 1024;

fn next_component(path: &[u8]) -> Option<(&[u8], &[u8])> {
    let start = path.iter().position(|&b| b != b'/')?;
    let rest = &path[start..];
    let end = rest.iter().position(|&b| b == b'/').unwrap_or(rest.len());
    Some((&rest[..end], &rest[end..]))
}

fn without_trailing_slashes(path: &[u8]) -> &[u8] {
    let end = path.iter().rposition(|&b| b != b'/').map_or(0, |i| i + 1);
    &path[..end]
}

impl Namespace {
    pub fn new(root: Box<dyn FileSystem>) -> Self {
        Self {
            mounts: alloc::vec![Mount {
                fs: root,
                covers: None,
                options: MountOptions::default(),
                point: b"/".to_vec(),
            }],
        }
    }

    pub fn root(&self) -> Vnode {
        Vnode {
            mount: 0,
            node: self.mounts[0].fs.root(),
        }
    }

    pub fn fs(&self, v: Vnode) -> &dyn FileSystem {
        self.mounts[v.mount].fs.as_ref()
    }

    pub fn fs_mut(&mut self, v: Vnode) -> &mut dyn FileSystem {
        self.mounts[v.mount].fs.as_mut()
    }

    pub fn device(&self, v: Vnode) -> u64 {
        v.mount as u64 + 1
    }

    pub fn attributes(&self, v: Vnode) -> Result<Attributes, Error> {
        self.fs(v).attributes(v.node)
    }

    pub fn kind(&self, v: Vnode) -> Result<Kind, Error> {
        self.fs(v).attributes(v.node).map(|a| a.kind)
    }

    pub fn options(&self, v: Vnode) -> MountOptions {
        self.mounts[v.mount].options
    }

    pub fn mount(&mut self, at: &[u8], fs: Box<dyn FileSystem>, options: MountOptions) -> Result<usize, Error> {
        let point = self.walk(&Viewer::SYSTEM, self.root(), at)?;
        if self.kind(point)? != Kind::Directory {
            return Err(Error::NotDirectory);
        }
        if self.is_mount_root(point) || self.mounts.iter().any(|m| m.covers == Some(point)) {
            return Err(Error::Busy);
        }
        self.mounts.push(Mount {
            fs,
            covers: Some(point),
            options,
            point: at.to_vec(),
        });
        Ok(self.mounts.len() - 1)
    }

    pub fn mounted(&self, index: usize) -> Option<Mounted> {
        let mount = self.mounts.get(index)?;
        Some(Mounted {
            kind: Bytes::from_slice(mount.fs.kind_name().as_bytes())?,
            point: Bytes::from_slice(&mount.point)?,
            options: mount.options,
            usage: mount.fs.usage(),
        })
    }

    pub fn sync_all(&mut self) -> Result<(), Error> {
        self.mounts
            .iter_mut()
            .map(|m| m.fs.sync(m.fs.root()))
            .fold(Ok(()), Result::and)
    }

    pub fn is_mount_root(&self, v: Vnode) -> bool {
        v.node == self.mounts[v.mount].fs.root()
    }

    fn enter(&self, mut v: Vnode) -> Vnode {
        while let Some(i) = self.mounts.iter().position(|m| m.covers == Some(v)) {
            v = Vnode {
                mount: i,
                node: self.mounts[i].fs.root(),
            };
        }
        v
    }

    pub fn parent(&self, mut v: Vnode) -> Result<Vnode, Error> {
        loop {
            if !self.is_mount_root(v) {
                let node = self.fs(v).parent(v.node)?;
                return Ok(Vnode { mount: v.mount, node });
            }
            match self.mounts[v.mount].covers {
                Some(covered) => v = covered,
                None => return Ok(v),
            }
        }
    }

    fn step(&self, dir: Vnode, name: &[u8]) -> Result<Vnode, Error> {
        if name.len() > NAME_BYTES {
            return Err(Error::NameTooLong);
        }
        match name {
            b"." => Ok(dir),
            b".." => self.parent(dir),
            _ => {
                let node = self.fs(dir).lookup(dir.node, name)?;
                Ok(self.enter(Vnode { mount: dir.mount, node }))
            }
        }
    }

    fn root_of(&self, by: &Viewer) -> Vnode {
        by.root().unwrap_or_else(|| self.root())
    }

    fn climb(&self, from: Vnode) -> impl Iterator<Item = Vnode> {
        core::iter::successors(Some(from), |&v| self.parent(v).ok().filter(|&above| above != v))
    }

    fn above(&self, by: &Viewer, v: Vnode) -> Result<Vnode, Error> {
        match by.root() {
            Some(root) if v == root => Ok(v),
            Some(root) if !self.climb(v).any(|above| above == root) => Err(Error::PermissionDenied),
            _ => self.parent(v),
        }
    }

    fn permitted(&self, by: &Viewer, directory: Option<Vnode>, entry: Option<(Vnode, Name)>) -> Option<u8> {
        let as_entry = || entry.and_then(|(dir, name)| by.permits(&Place::Entry(dir, name)));
        let around = directory.or(entry.map(|(dir, _)| dir));
        let nearest = |from| self.climb(from).find_map(|v| by.permits(&Place::Directory(v)));
        directory
            .and_then(|v| by.permits(&Place::Directory(v)))
            .or_else(as_entry)
            .or_else(|| entry.map(|(dir, _)| dir).or(around).and_then(nearest))
    }

    fn check_view(
        &self,
        by: &Viewer,
        directory: Option<Vnode>,
        entry: Option<(Vnode, Name)>,
        need: u8,
    ) -> Result<(), Error> {
        if !by.is_veiled() {
            return Ok(());
        }
        match self.permitted(by, directory, entry) {
            None => Err(Error::NotFound),
            Some(permits) if permits & need == need => Ok(()),
            Some(_) => Err(Error::PermissionDenied),
        }
    }

    fn directory_at(&self, parent: &Parent) -> Option<Vnode> {
        self.child(parent)
            .ok()
            .filter(|&v| self.kind(v).is_ok_and(|kind| kind == Kind::Directory))
    }

    fn entry_of(parent: &Parent) -> Option<(Vnode, Name)> {
        let is_name = !matches!(parent.name, b"." | b"..");
        is_name
            .then(|| Name::from_slice(parent.name))
            .flatten()
            .map(|name| (parent.dir, name))
    }

    pub fn check_change(&self, by: &Viewer, parent: &Parent, need: u8) -> Result<(), Error> {
        match by.is_veiled() {
            true => self.check_view(by, self.directory_at(parent), Self::entry_of(parent), need),
            false => Ok(()),
        }
    }

    pub fn check_move(&self, by: &Viewer, from: &Parent, to: &Parent) -> Result<(), Error> {
        if !by.is_veiled() {
            return Ok(());
        }
        let permits = |parent: &Parent| self.permitted(by, self.directory_at(parent), Self::entry_of(parent));
        let (from, to) = (permits(from), permits(to));
        match (from, to) {
            (Some(from), Some(to)) if to & !from == 0 => Ok(()),
            (Some(_), Some(_)) => Err(Error::PermissionDenied),
            _ => Err(Error::NotFound),
        }
    }

    pub fn place_of(&self, by: &Viewer, base: Vnode, path: &[u8]) -> Result<Place, Error> {
        match self.resolve(by, base, path, true) {
            Ok(Found { node, .. }) if self.kind(node)? == Kind::Directory => Ok(Place::Directory(node)),
            Ok(Found {
                entry: Some((dir, name)),
                ..
            }) => Ok(Place::Entry(dir, name)),
            Ok(_) | Err(Error::NotFound) => {
                let parent = self.parent_in(by, base, path)?;
                Self::entry_of(&parent)
                    .map(|(dir, name)| Place::Entry(dir, name))
                    .ok_or(Error::NotFound)
            }
            Err(e) => Err(e),
        }
    }

    fn start(&self, by: &Viewer, base: Vnode, path: &[u8]) -> Result<Vnode, Error> {
        if path.is_empty() {
            return Err(Error::NotFound);
        }
        if path.contains(&0) {
            return Err(Error::Invalid);
        }
        Ok(if path[0] == b'/' { self.root_of(by) } else { base })
    }

    fn enter_directory(&self, by: &Viewer, v: Vnode) -> Result<(), Error> {
        let a = self.attributes(v)?;
        if a.kind != Kind::Directory {
            return Err(Error::NotDirectory);
        }
        access::check(by, &a, LOOKUP)
    }

    pub fn link_target(&self, v: Vnode) -> Result<Vec<u8>, Error> {
        if self.kind(v)? != Kind::Symlink {
            return Err(Error::Invalid);
        }
        let mut target = alloc::vec![0; PATH_BYTES];
        let length = self.fs(v).read(v.node, 0, &mut target)?;
        target.truncate(length);
        Ok(target)
    }

    pub fn followed_target(&self, by: &Viewer, directory: Vnode, link: Vnode) -> Result<Vec<u8>, Error> {
        access::may_follow(by, &self.attributes(directory)?, &self.attributes(link)?)?;
        self.link_target(link)
    }

    fn resolve(&self, by: &Viewer, base: Vnode, path: &[u8], follow_last: bool) -> Result<Found, Error> {
        let mut v = self.start(by, base, path)?;
        let mut entry = None;
        let mut expanded: Option<Vec<u8>> = None;
        let mut links = 0;
        'expand: loop {
            let mut rest = expanded.as_deref().unwrap_or(path);
            while let Some((name, after)) = next_component(rest) {
                self.enter_directory(by, v)
                    .map_err(|e| self.check_view(by, Some(v), None, 0).err().unwrap_or(e))?;
                let child = match name {
                    b".." => self.above(by, v)?,
                    _ => self.step(v, name)?,
                };
                let follow = follow_last || !after.is_empty();
                if follow && self.kind(child)? == Kind::Symlink {
                    links += 1;
                    if links > SYMLINK_LIMIT {
                        return Err(Error::Loop);
                    }
                    let mut next = self.followed_target(by, v, child)?;
                    match next.first() {
                        None => return Err(Error::NotFound),
                        Some(b'/') => {
                            v = self.root_of(by);
                            entry = None;
                        }
                        Some(_) => {}
                    }
                    next.extend_from_slice(after);
                    if next.len() > EXPANDED_PATH_BYTES {
                        return Err(Error::NameTooLong);
                    }
                    expanded = Some(next);
                    continue 'expand;
                }
                entry = match name {
                    b".." => None,
                    b"." => entry,
                    _ => Name::from_slice(name).map(|name| (v, name)),
                };
                v = child;
                rest = after;
            }
            break;
        }
        if path.ends_with(b"/") && self.kind(v)? != Kind::Directory {
            return Err(Error::NotDirectory);
        }
        Ok(Found { node: v, entry })
    }

    fn seen(&self, by: &Viewer, found: &Found) -> Result<Vnode, Error> {
        if by.is_veiled() {
            let directory = Some(found.node).filter(|&v| self.kind(v).is_ok_and(|kind| kind == Kind::Directory));
            self.check_view(by, directory, found.entry, by.need())?;
        }
        Ok(found.node)
    }

    pub fn walk(&self, by: &Viewer, base: Vnode, path: &[u8]) -> Result<Vnode, Error> {
        self.resolve(by, base, path, true)
            .and_then(|found| self.seen(by, &found))
    }

    pub fn walk_link(&self, by: &Viewer, base: Vnode, path: &[u8]) -> Result<Vnode, Error> {
        self.resolve(by, base, path, false)
            .and_then(|found| self.seen(by, &found))
    }

    pub fn walk_parent<'a>(&self, by: &Viewer, base: Vnode, path: &'a [u8]) -> Result<Parent<'a>, Error> {
        let parent = self.parent_in(by, base, path)?;
        self.check_change(by, &parent, by.need())?;
        Ok(parent)
    }

    fn parent_in<'a>(&self, by: &Viewer, base: Vnode, path: &'a [u8]) -> Result<Parent<'a>, Error> {
        let start = self.start(by, base, path)?;
        let trimmed = without_trailing_slashes(path);
        let (directory, last) = match trimmed.iter().rposition(|&b| b == b'/') {
            Some(i) => (&trimmed[..=i], &trimmed[i + 1..]),
            None => (&trimmed[..0], trimmed),
        };
        let dir = match directory.is_empty() {
            true => start,
            false => self.resolve(by, base, directory, true)?.node,
        };
        if self.kind(dir)? != Kind::Directory {
            return Err(Error::NotDirectory);
        }
        let name: &[u8] = match last.is_empty() {
            true => b".",
            false => {
                self.enter_directory(by, dir)?;
                last
            }
        };
        if name.len() > NAME_BYTES {
            return Err(Error::NameTooLong);
        }
        Ok(Parent {
            dir,
            name,
            trailing_slash: path.ends_with(b"/"),
        })
    }

    pub fn child(&self, parent: &Parent) -> Result<Vnode, Error> {
        self.step(parent.dir, parent.name)
    }

    pub fn is_mount_point(&self, dir: Vnode, name: &[u8]) -> bool {
        self.fs(dir).lookup(dir.node, name).is_ok_and(|node| {
            self.mounts
                .iter()
                .any(|m| m.covers == Some(Vnode { mount: dir.mount, node }))
        })
    }
}
