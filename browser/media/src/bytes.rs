use std::collections::{BTreeMap, VecDeque};
use std::sync::{Arc, Condvar, Mutex, MutexGuard, PoisonError};

use crate::libav::Bytes;

const CHUNK: u64 = 512 << 10;
const MAX_CHUNKS: usize = 48;
const MAX_HEAD: usize = 1 << 20;
const EBML: [u8; 4] = [0x1a, 0x45, 0xdf, 0xa3];
const CLUSTER: [u8; 4] = [0x1f, 0x43, 0xb6, 0x75];

pub fn lock<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(PoisonError::into_inner)
}

enum Piece {
    Bytes(Arc<[u8]>),
    Restart,
}

#[derive(Default)]
struct Flow {
    pieces: VecDeque<Piece>,
    at: usize,
    head: Option<Arc<[u8]>>,
    is_closed: bool,
    is_dry: bool,
    is_started: bool,
}

#[derive(Default)]
pub struct Pipe {
    flow: Mutex<Flow>,
    changed: Condvar,
}

fn boxes(bytes: &[u8]) -> impl Iterator<Item = (&[u8], usize)> {
    let mut at = 0;
    std::iter::from_fn(move || {
        let header = bytes.get(at..at + 8)?;
        let size = u32::from_be_bytes([header[0], header[1], header[2], header[3]]) as usize;
        let from = at;
        at = at.checked_add(size.max(8))?;
        Some((&header[4..8], from))
    })
}

fn head_length(bytes: &[u8]) -> Option<usize> {
    if bytes.starts_with(&EBML) {
        let limit = bytes.len().min(MAX_HEAD);
        return Some(
            bytes[..limit]
                .windows(CLUSTER.len())
                .position(|w| w == CLUSTER)
                .unwrap_or(bytes.len()),
        );
    }
    let is_head = boxes(bytes)
        .next()
        .is_some_and(|(name, _)| matches!(name, b"ftyp" | b"moov"));
    is_head.then(|| {
        let is_media = |name: &[u8]| matches!(name, b"moof" | b"sidx" | b"styp" | b"mdat" | b"emsg");
        boxes(bytes)
            .find(|(name, _)| is_media(name))
            .map_or(bytes.len(), |(_, from)| from)
    })
}

impl Pipe {
    pub fn feed(&self, bytes: Vec<u8>) {
        let mut flow = lock(&self.flow);
        if let Some(length) = head_length(&bytes) {
            if flow.is_started {
                flow.pieces.push_back(Piece::Restart);
            }
            flow.head = Some(bytes[..length].into());
        }
        flow.is_started = true;
        flow.is_dry = false;
        flow.pieces.push_back(Piece::Bytes(bytes.into()));
        self.changed.notify_all();
    }

    pub fn restart(&self) {
        let mut flow = lock(&self.flow);
        flow.pieces.clear();
        flow.at = 0;
        if flow.is_started {
            flow.pieces.push_back(Piece::Restart);
            if let Some(head) = flow.head.clone() {
                flow.pieces.push_back(Piece::Bytes(head));
            }
        }
        self.changed.notify_all();
    }

    pub fn close(&self) {
        lock(&self.flow).is_closed = true;
        self.changed.notify_all();
    }

    pub fn is_closed(&self) -> bool {
        lock(&self.flow).is_closed
    }

    pub fn skip_to_restart(&self) {
        let mut flow = lock(&self.flow);
        while !flow.is_closed {
            match flow.pieces.pop_front() {
                Some(Piece::Restart) => break,
                Some(Piece::Bytes(_)) => {}
                None => flow = self.changed.wait(flow).unwrap_or_else(PoisonError::into_inner),
            }
        }
        flow.at = 0;
    }
}

pub struct PipeReader<F: FnMut() + Send> {
    pub pipe: Arc<Pipe>,
    pub dry: F,
    pub position: u64,
}

impl<F: FnMut() + Send> Bytes for PipeReader<F> {
    fn read(&mut self, into: &mut [u8]) -> usize {
        let mut flow = lock(&self.pipe.flow);
        loop {
            if flow.is_closed {
                return 0;
            }
            let from = flow.at;
            match flow.pieces.front() {
                Some(Piece::Restart) => return 0,
                Some(Piece::Bytes(bytes)) if from >= bytes.len() => {
                    flow.pieces.pop_front();
                    flow.at = 0;
                }
                Some(Piece::Bytes(bytes)) => {
                    let count = into.len().min(bytes.len() - from);
                    into[..count].copy_from_slice(&bytes[from..from + count]);
                    flow.at += count;
                    self.position += count as u64;
                    return count;
                }
                None if !flow.is_dry => {
                    flow.is_dry = true;
                    drop(flow);
                    (self.dry)();
                    flow = lock(&self.pipe.flow);
                }
                None => flow = self.pipe.changed.wait(flow).unwrap_or_else(PoisonError::into_inner),
            }
        }
    }

    fn length(&self) -> Option<u64> {
        None
    }

    fn position(&self) -> u64 {
        self.position
    }

    fn move_to(&mut self, _: u64) {}
}

#[derive(Default)]
struct Store {
    chunks: BTreeMap<u64, Vec<u8>>,
    whole: Option<Vec<u8>>,
    total: Option<u64>,
    wanted: Option<u64>,
    is_closed: bool,
}

#[derive(Default)]
pub struct Cache {
    store: Mutex<Store>,
    changed: Condvar,
}

impl Cache {
    pub fn fill(&self, offset: u64, total: u64, bytes: Vec<u8>) {
        let mut store = lock(&self.store);
        store.total = Some(total);
        store.wanted = None;
        if offset == 0 && bytes.len() as u64 == total {
            store.whole = Some(bytes);
        } else if offset.is_multiple_of(CHUNK) {
            for (i, part) in bytes.chunks(CHUNK as usize).enumerate() {
                let from = offset + i as u64 * CHUNK;
                if part.len() as u64 == CHUNK.min(total.saturating_sub(from)) {
                    store.chunks.insert(from, part.to_vec());
                }
            }
            while store.chunks.len() > MAX_CHUNKS {
                let ends = [store.chunks.first_key_value(), store.chunks.last_key_value()];
                let far = ends
                    .into_iter()
                    .flatten()
                    .map(|(k, _)| *k)
                    .max_by_key(|k| k.abs_diff(offset));
                far.map(|k| store.chunks.remove(&k));
            }
        }
        self.changed.notify_all();
    }

    pub fn close(&self) {
        lock(&self.store).is_closed = true;
        self.changed.notify_all();
    }
}

pub struct CacheReader<F: FnMut(u64) + Send> {
    pub cache: Arc<Cache>,
    pub want: F,
    pub position: u64,
}

impl<F: FnMut(u64) + Send> CacheReader<F> {
    pub fn wait_for_start(&mut self) {
        self.read(&mut [0]);
        self.position = 0;
    }
}

impl<F: FnMut(u64) + Send> Bytes for CacheReader<F> {
    fn read(&mut self, into: &mut [u8]) -> usize {
        let base = self.position / CHUNK * CHUNK;
        let mut store = lock(&self.cache.store);
        loop {
            if store.is_closed || store.total.is_some_and(|t| self.position >= t) {
                return 0;
            }
            let found = match &store.whole {
                Some(whole) => whole.get(self.position as usize..),
                None => store
                    .chunks
                    .get(&base)
                    .and_then(|c| c.get((self.position - base) as usize..)),
            };
            if let Some(bytes) = found.filter(|b| !b.is_empty()) {
                let count = into.len().min(bytes.len());
                into[..count].copy_from_slice(&bytes[..count]);
                self.position += count as u64;
                return count;
            }
            if store.wanted != Some(base) {
                store.wanted = Some(base);
                (self.want)(base);
            }
            store = self.cache.changed.wait(store).unwrap_or_else(PoisonError::into_inner);
        }
    }

    fn length(&self) -> Option<u64> {
        lock(&self.cache.store).total
    }

    fn position(&self) -> u64 {
        self.position
    }

    fn move_to(&mut self, to: u64) {
        self.position = to;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn heads_end_where_media_begins() {
        let mut file = b"\0\0\0\x08ftyp\0\0\0\x08moov".to_vec();
        assert_eq!(head_length(&file), Some(16));
        file.extend(b"\0\0\0\x08moof");
        assert_eq!(head_length(&file), Some(16));
        assert_eq!(head_length(b"\0\0\0\x08moof"), None);
        let page = [&EBML[..], &[1, 2], &CLUSTER[..], &[3]].concat();
        assert_eq!(head_length(&page), Some(6));
    }

    #[test]
    fn a_new_head_ends_the_stream_and_starts_another() {
        let pipe = Arc::new(Pipe::default());
        pipe.feed(b"\0\0\0\x08ftyp".to_vec());
        pipe.feed(b"abc".to_vec());
        pipe.feed(b"\0\0\0\x08ftypdef".to_vec());
        let mut reader = PipeReader {
            pipe: pipe.clone(),
            dry: || {},
            position: 0,
        };
        let mut room = [0; 64];
        assert_eq!(
            (reader.read(&mut room), reader.read(&mut room), reader.read(&mut room)),
            (8, 3, 0)
        );
        pipe.skip_to_restart();
        assert_eq!(reader.read(&mut room), 11);
        pipe.restart();
        pipe.skip_to_restart();
        assert_eq!(reader.read(&mut room), 11);
        pipe.close();
        assert_eq!(reader.read(&mut room), 0);
    }

    #[test]
    fn files_are_read_in_pieces() {
        let cache = Arc::new(Cache::default());
        let total = CHUNK + 2;
        let filler = cache.clone();
        let want = move |offset: u64| {
            let filler = filler.clone();
            std::thread::spawn(move || {
                let count = CHUNK.min(total - offset) as usize;
                filler.fill(offset, total, vec![(offset / CHUNK) as u8; count]);
            });
        };
        let mut reader = CacheReader {
            cache,
            want,
            position: CHUNK,
        };
        let mut room = [9; 8];
        assert_eq!((reader.read(&mut room), room[0]), (2, 1));
        assert_eq!(reader.read(&mut room), 0);
        reader.move_to(0);
        assert_eq!((reader.read(&mut room), room[0]), (8, 0));
    }
}
