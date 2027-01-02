use std::fs::{self, File};
use std::io::Read;
use std::os::unix::ffi::OsStrExt;
use std::os::unix::fs::MetadataExt;
use std::path::{Path, PathBuf};

use hxfs_volume::Disk;
use hxinstall_plan::{Ownership, PAYLOAD, Planter};

use crate::fault::{Fault, at};

const PIECE: usize = 1 << 20;
const MODE_MASK: u32 = 0o7777;

struct Source {
    from: &'static str,
    is_versioned: bool,
}

const SOURCES: [Source; 5] = [
    Source {
        from: "bin",
        is_versioned: true,
    },
    Source {
        from: "usr",
        is_versioned: true,
    },
    Source {
        from: "usr/local",
        is_versioned: false,
    },
    Source {
        from: "lib",
        is_versioned: false,
    },
    Source {
        from: "var/lib/pantry",
        is_versioned: false,
    },
];

struct Found {
    source: PathBuf,
    target: String,
    metadata: fs::Metadata,
}

pub struct Tree {
    found: Vec<Found>,
    pub bytes: u64,
}

fn ownership(metadata: &fs::Metadata) -> Ownership {
    Ownership {
        mode: (metadata.mode() & MODE_MASK) as u16,
        uid: metadata.uid(),
        gid: metadata.gid(),
    }
}

struct Left<'a>(&'a [PathBuf]);

impl Left<'_> {
    fn has(&self, path: &Path) -> bool {
        path == Path::new(PAYLOAD) || path == Path::new("/usr/local") || self.0.iter().any(|left| left == path)
    }
}

impl Tree {
    pub fn of_running_system(version: &str, live_only: &[PathBuf]) -> Result<Self, Fault> {
        let mut tree = Self {
            found: Vec::new(),
            bytes: 0,
        };
        for source in SOURCES {
            let root = Path::new("/").join(source.from);
            if !root.exists() {
                continue;
            }
            let prefix = match source.is_versioned {
                true => format!("system/{version}/"),
                false => String::new(),
            };
            tree.walk(&root, &format!("{prefix}{}", source.from), &Left(live_only))?;
        }
        Ok(tree)
    }

    fn walk(&mut self, source: &Path, target: &str, left: &Left) -> Result<(), Fault> {
        let metadata = fs::symlink_metadata(source).map_err(at(source))?;
        let is_directory = metadata.is_dir();
        if metadata.is_file() {
            self.bytes += metadata.len();
        }
        if is_directory || metadata.is_file() || metadata.is_symlink() {
            self.found.push(Found {
                source: source.to_path_buf(),
                target: target.to_string(),
                metadata,
            });
        }
        if !is_directory {
            return Ok(());
        }
        let mut names = Vec::new();
        for entry in fs::read_dir(source).map_err(at(source))? {
            names.push(entry.map_err(at(source))?.file_name());
        }
        names.sort();
        for name in names {
            let path = source.join(&name);
            if left.has(&path) {
                continue;
            }
            let name = name.to_str().ok_or(Fault::Incomplete("readable file names"))?;
            self.walk(&path, &format!("{target}/{name}"), left)?;
        }
        Ok(())
    }

    pub fn plant(&self, planter: &mut Planter<impl Disk>, mut moved: impl FnMut(u64)) -> Result<(), Fault> {
        let mut piece = vec![0; PIECE];
        let mut done = 0;
        for found in &self.found {
            let (metadata, owned) = (&found.metadata, ownership(&found.metadata));
            if metadata.is_dir() {
                planter.directory(&found.target, owned)?;
                continue;
            }
            if metadata.is_symlink() {
                let target = fs::read_link(&found.source).map_err(at(&found.source))?;
                planter.symlink(&found.target, target.as_os_str().as_bytes(), owned)?;
                continue;
            }
            let identity = (metadata.nlink() > 1).then(|| (metadata.dev(), metadata.ino()));
            let place = planter.file(&found.target, owned, identity)?;
            done += metadata.len();
            if place.is_linked {
                continue;
            }
            let mut file = File::open(&found.source).map_err(at(&found.source))?;
            let mut offset = 0;
            loop {
                match file.read(&mut piece).map_err(at(&found.source))? {
                    0 => break,
                    count => {
                        planter.write(place.node, offset, &piece[..count])?;
                        offset += count as u64;
                    }
                }
            }
            moved(done);
        }
        Ok(())
    }
}
