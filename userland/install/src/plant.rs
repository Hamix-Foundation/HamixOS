use alloc::collections::BTreeMap;
use alloc::string::String;

use hxfs_volume::{Disk, FsError, Kind, Owner, ROOT, Volume};

const COMMIT_EVERY: u64 = 64 << 20;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PlantError {
    Volume(FsError),
    Path,
}

impl From<FsError> for PlantError {
    fn from(e: FsError) -> Self {
        Self::Volume(e)
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Ownership {
    pub mode: u16,
    pub uid: u32,
    pub gid: u32,
}

impl Ownership {
    const fn owner(self) -> Owner {
        Owner {
            uid: self.uid,
            gid: self.gid,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Place {
    pub node: u64,
    pub is_linked: bool,
}

pub struct Planter<D> {
    volume: Volume<D>,
    links: BTreeMap<(u64, u64), u64>,
    last: (String, u64),
    unsaved: u64,
}

impl<D: Disk> Planter<D> {
    pub const fn new(volume: Volume<D>) -> Self {
        Self {
            volume,
            links: BTreeMap::new(),
            last: (String::new(), ROOT),
            unsaved: 0,
        }
    }

    fn find(&mut self, path: &str) -> Result<u64, FsError> {
        let mut names = path.split('/').filter(|name| !name.is_empty());
        names.try_fold(ROOT, |dir, name| self.volume.lookup(dir, name.as_bytes()))
    }

    fn place<'a>(&mut self, path: &'a str) -> Result<(u64, &'a [u8]), PlantError> {
        let (parent, name) = path.rsplit_once('/').unwrap_or(("", path));
        if name.is_empty() {
            return Err(PlantError::Path);
        }
        if self.last.0 != parent {
            self.last = (String::from(parent), self.find(parent)?);
        }
        Ok((self.last.1, name.as_bytes()))
    }

    pub fn directory(&mut self, path: &str, ownership: Ownership) -> Result<(), PlantError> {
        let (parent, name) = self.place(path)?;
        match self.volume.lookup(parent, name) {
            Ok(node) => self.volume.set_owner(node, ownership.owner(), ownership.mode)?,
            Err(FsError::NotFound) => {
                self.volume
                    .create(parent, name, Kind::Directory, ownership.mode, ownership.owner())?;
            }
            Err(e) => return Err(e.into()),
        }
        Ok(())
    }

    pub fn symlink(&mut self, path: &str, target: &[u8], ownership: Ownership) -> Result<(), PlantError> {
        let (parent, name) = self.place(path)?;
        self.volume.symlink(parent, name, target, ownership.owner())?;
        Ok(())
    }

    pub fn file(
        &mut self,
        path: &str,
        ownership: Ownership,
        identity: Option<(u64, u64)>,
    ) -> Result<Place, PlantError> {
        let (parent, name) = self.place(path)?;
        if let Some(&node) = identity.and_then(|identity| self.links.get(&identity)) {
            self.volume.hard_link(parent, name, node)?;
            return Ok(Place { node, is_linked: true });
        }
        let node = self
            .volume
            .create(parent, name, Kind::File, ownership.mode, ownership.owner())?;
        self.links.extend(identity.map(|identity| (identity, node)));
        Ok(Place { node, is_linked: false })
    }

    pub fn write(&mut self, node: u64, offset: u64, data: &[u8]) -> Result<(), PlantError> {
        let mut done = 0;
        while done < data.len() {
            match self.volume.write(node, offset + done as u64, &data[done..])? {
                0 => return Err(FsError::NoSpace.into()),
                count => done += count,
            }
        }
        self.unsaved += data.len() as u64;
        if self.unsaved >= COMMIT_EVERY {
            self.volume.commit()?;
            self.unsaved = 0;
        }
        Ok(())
    }

    pub fn whole_file(&mut self, path: &str, ownership: Ownership, data: &[u8]) -> Result<(), PlantError> {
        let place = self.file(path, ownership, None)?;
        self.write(place.node, 0, data)
    }

    pub fn finish(mut self) -> Result<D, PlantError> {
        self.volume.commit()?;
        match self.volume.check()?.is_clean() {
            true => Ok(self.volume.into_disk()),
            false => Err(FsError::Corrupt.into()),
        }
    }
}
