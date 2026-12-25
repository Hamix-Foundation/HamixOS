use alloc::sync::Arc;
use alloc::vec::Vec;

const LINE_BYTES: usize = 4096;

pub struct Command {
    pub path: Vec<u8>,
    pub line: Vec<u8>,
}

impl Command {
    pub fn new(path: &[u8], argv: &[Vec<u8>]) -> Arc<Self> {
        let mut line = Vec::new();
        for argument in argv {
            line.extend_from_slice(argument);
            line.push(0);
            if line.len() >= LINE_BYTES {
                break;
            }
        }
        line.truncate(LINE_BYTES);
        let path = [b"/".as_slice(), path.trim_prefix(b"/".as_slice())].concat();
        Arc::new(Self { path, line })
    }

    pub fn renamed(&self, line: &[u8]) -> Arc<Self> {
        Arc::new(Self {
            path: self.path.clone(),
            line: line.to_vec(),
        })
    }

    pub fn part(&self, offset: usize, most: usize) -> &[u8] {
        let rest = self.line.get(offset..).unwrap_or_default();
        &rest[..rest.len().min(most)]
    }
}
