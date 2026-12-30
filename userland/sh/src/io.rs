use std::collections::BTreeMap;
use std::sync::Arc;

use hxposix::fd::{self, Fd};
use hxposix::process::Spawn;

const INHERITED_LIMIT: Fd = 10;

#[derive(Debug)]
struct Raw {
    fd: Fd,
    owned: bool,
}

impl Drop for Raw {
    fn drop(&mut self) {
        if self.owned {
            fd::close(self.fd);
        }
    }
}

#[derive(Clone, Debug)]
pub struct Handle(Arc<Raw>);

impl Handle {
    pub fn owned(fd: Fd) -> Self {
        Self(Arc::new(Raw { fd, owned: true }))
    }

    fn borrowed(fd: Fd) -> Self {
        Self(Arc::new(Raw { fd, owned: false }))
    }

    pub fn raw(&self) -> Fd {
        self.0.fd
    }
}

#[derive(Clone, Debug, Default)]
pub struct FdTable {
    slots: BTreeMap<Fd, Handle>,
}

impl FdTable {
    pub fn inherited() -> Self {
        let slots = (0..INHERITED_LIMIT)
            .filter(|&n| fd::is_open(n))
            .map(|n| (n, Handle::borrowed(n)))
            .collect();
        Self { slots }
    }

    pub fn get(&self, n: Fd) -> Option<Fd> {
        self.slots.get(&n).map(Handle::raw)
    }

    pub fn handle(&self, n: Fd) -> Option<Handle> {
        self.slots.get(&n).cloned()
    }

    pub fn set(&mut self, n: Fd, handle: Handle) {
        self.slots.insert(n, handle);
    }

    pub fn close(&mut self, n: Fd) {
        self.slots.remove(&n);
    }

    pub fn write(&self, n: Fd, data: &[u8]) -> hxposix::Result<()> {
        match self.get(n) {
            Some(raw) => fd::write_all(raw, data),
            None => Err(hxposix::EBADF),
        }
    }

    pub fn say(&self, n: Fd, text: &str) {
        let _ = self.write(n, text.as_bytes());
    }

    pub fn read_line(&self, n: Fd) -> hxposix::Result<Option<Vec<u8>>> {
        match self.get(n) {
            Some(raw) => fd::read_line(raw),
            None => Err(hxposix::EBADF),
        }
    }

    pub fn prepare(&self, spawn: &mut Spawn) -> hxposix::Result<()> {
        let pairs: Vec<(Fd, Fd)> = self.slots.iter().map(|(&n, h)| (n, h.raw())).collect();
        let conflicts = pairs
            .iter()
            .any(|&(n, raw)| n != raw && pairs.iter().any(|&(other, _)| other == raw && other != n));
        match conflicts {
            false => {
                for &(n, raw) in pairs.iter().filter(|(n, raw)| n != raw) {
                    spawn.duplicate(raw, n)?;
                }
            }
            true => {
                let base = pairs.iter().map(|&(n, raw)| n.max(raw)).max().unwrap_or(0) + 1;
                for (k, &(_, raw)) in (0..).zip(&pairs) {
                    spawn.duplicate(raw, base + k)?;
                }
                for (k, &(n, _)) in (0..).zip(&pairs) {
                    spawn.duplicate(base + k, n)?;
                    spawn.close(base + k)?;
                }
            }
        }
        for n in 0..INHERITED_LIMIT {
            if !self.slots.contains_key(&n) && fd::is_open(n) {
                spawn.close(n)?;
            }
        }
        Ok(())
    }

    pub fn install(&self) -> hxposix::Result<()> {
        let pairs: Vec<(Fd, Fd)> = self.slots.iter().map(|(&n, h)| (n, h.raw())).collect();
        let base = pairs
            .iter()
            .map(|&(n, raw)| n.max(raw))
            .fold(INHERITED_LIMIT, |base, taken| base.max(taken + 1));
        let mut temporary = Vec::new();
        for &(_, raw) in &pairs {
            temporary.push(fd::duplicate(raw, base)?);
        }
        for n in 0..INHERITED_LIMIT {
            if !self.slots.contains_key(&n) {
                fd::close(n);
            }
        }
        for (&(n, _), &t) in pairs.iter().zip(&temporary) {
            fd::duplicate_onto(t, n)?;
            fd::close(t);
        }
        Ok(())
    }
}
