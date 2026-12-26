use hxproto::vfs::{Error, FsStat};

use crate::fs::{Attributes, Entry, FileSystem, NodeId};
use crate::remote::Remote;

const VERSIONS: &[u8] = b"system";

pub struct Base(Remote);

impl Base {
    pub fn open(version: &[u8], directory: &[u8]) -> Option<Self> {
        Remote::connect_at(&[VERSIONS, version, directory]).map(Self)
    }
}

impl FileSystem for Base {
    fn root(&self) -> NodeId {
        self.0.root()
    }

    fn attributes(&self, node: NodeId) -> Result<Attributes, Error> {
        self.0.attributes(node)
    }

    fn lookup(&self, dir: NodeId, name: &[u8]) -> Result<NodeId, Error> {
        self.0.lookup(dir, name)
    }

    fn parent(&self, dir: NodeId) -> Result<NodeId, Error> {
        self.0.parent(dir)
    }

    fn entry(&self, dir: NodeId, cookie: u64) -> Result<Option<Entry>, Error> {
        self.0.entry(dir, cookie)
    }

    fn read(&self, node: NodeId, offset: u64, buf: &mut [u8]) -> Result<usize, Error> {
        self.0.read(node, offset, buf)
    }

    fn usage(&self) -> FsStat {
        self.0.usage()
    }

    fn kind_name(&self) -> &'static str {
        "hxbase"
    }

    fn pin(&mut self, node: NodeId) {
        self.0.pin(node);
    }

    fn unpin(&mut self, node: NodeId) {
        self.0.unpin(node);
    }
}
