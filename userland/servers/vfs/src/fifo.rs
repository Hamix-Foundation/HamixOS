use alloc::vec::Vec;

use hxproto::vfs::Error;

use crate::handles::Access;
use crate::namespace::Vnode;
use crate::pipe::{End, Pipes, Side};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Fifo {
    pub node: Vnode,
    pub read: Option<End>,
    pub write: Option<End>,
}

impl Fifo {
    pub fn reader(&self) -> Result<End, Error> {
        self.read.ok_or(Error::NoAccess)
    }

    pub fn writer(&self) -> Result<End, Error> {
        self.write.ok_or(Error::NoAccess)
    }

    pub fn ends(&self) -> impl Iterator<Item = End> + use<> {
        self.read.into_iter().chain(self.write)
    }
}

pub struct Fifos {
    open: Vec<(Vnode, usize)>,
}

impl Fifos {
    pub const fn new() -> Self {
        Self { open: Vec::new() }
    }

    pub fn open(&mut self, pipes: &mut Pipes, node: Vnode, access: Access, early: bool) -> Result<Fifo, Error> {
        let known = self.open.iter().find(|(v, _)| *v == node).map(|&(_, pipe)| pipe);
        let met = (access.read && access.write)
            || known.is_some_and(|pipe| match access.read {
                true => pipes.has(pipe, Side::Write),
                false => pipes.has(pipe, Side::Read),
            });
        if !met && !early {
            return Err(Error::WouldBlock);
        }
        let pipe = known.unwrap_or_else(|| {
            let pipe = pipes.create_unopened();
            self.open.push((node, pipe));
            pipe
        });
        let read = access.read.then(|| pipes.join(pipe, Side::Read)).transpose()?;
        let write = access.write.then(|| pipes.join(pipe, Side::Write)).transpose()?;
        Ok(Fifo { node, read, write })
    }

    pub fn close(&mut self, pipes: &mut Pipes, fifo: &Fifo) {
        fifo.ends().for_each(|end| pipes.close(end));
        self.open.retain(|&(v, pipe)| v != fifo.node || pipes.is_live(pipe));
    }
}
