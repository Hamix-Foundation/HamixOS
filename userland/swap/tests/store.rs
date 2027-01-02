use std::cell::RefCell;
use std::rc::Rc;

use hxcipher::seal::{Forged, Key};
use hxswap_store::compress::{Compressor, decompress};
use hxswap_store::partition::{self, Area, CreateError};
use hxswap_store::store::{BLOCK, Disk, DiskError, Name, SEGMENT, Store, StoreError};

type Segment = Box<[u8; SEGMENT]>;

struct Random(u64);

impl Random {
    fn next(&mut self) -> u64 {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 7;
        self.0 ^= self.0 << 17;
        self.0
    }

    fn below(&mut self, limit: u64) -> u64 {
        self.next() % limit
    }
}

#[derive(Clone)]
struct Memory(Rc<RefCell<Vec<u8>>>);

impl Memory {
    fn new(blocks: usize) -> Self {
        Self(Rc::new(RefCell::new(vec![0; blocks * BLOCK])))
    }

    fn contains(&self, wanted: &[u8]) -> bool {
        self.0.borrow().windows(wanted.len()).any(|part| part == wanted)
    }
}

impl Disk for Memory {
    fn blocks(&self) -> u64 {
        (self.0.borrow().len() / BLOCK) as u64
    }

    fn read(&mut self, first: u64, out: &mut [u8]) -> Result<(), DiskError> {
        let at = first as usize * BLOCK;
        let bytes = self.0.borrow();
        out.copy_from_slice(bytes.get(at..at + out.len()).ok_or(DiskError::OutOfRange)?);
        Ok(())
    }

    fn write(&mut self, first: u64, data: &[u8]) -> Result<(), DiskError> {
        assert_eq!(data.len() % BLOCK, 0);
        let at = first as usize * BLOCK;
        let mut bytes = self.0.borrow_mut();
        let place = bytes.get_mut(at..at + data.len()).ok_or(DiskError::OutOfRange)?;
        place.copy_from_slice(data);
        Ok(())
    }

    fn flush(&mut self) -> Result<(), DiskError> {
        Ok(())
    }
}

fn noise(random: &mut Random) -> Segment {
    let mut data = Box::new([0; SEGMENT]);
    data.as_chunks_mut::<8>()
        .0
        .iter_mut()
        .for_each(|c| *c = random.next().to_le_bytes());
    data
}

fn mixed(random: &mut Random) -> Segment {
    let mut data = noise(random);
    let mut at = 0;
    while at < SEGMENT {
        let length = (1 + random.below(3000) as usize).min(SEGMENT - at);
        match random.below(4) {
            0 => {}
            1 => data[at..at + length].fill(random.next() as u8),
            _ if at > 0 => {
                let distance = 1 + random.below(at as u64) as usize;
                (at..at + length).for_each(|i| data[i] = data[i - distance]);
            }
            _ => data[at..at + length].fill(0),
        }
        at += length;
    }
    data
}

fn name(owner: u64, segment: u64) -> Name {
    Name { owner, segment }
}

fn hex(text: &str) -> Vec<u8> {
    (0..text.len())
        .step_by(2)
        .map(|i| u8::from_str_radix(&text[i..i + 2], 16).unwrap())
        .collect()
}

#[test]
fn sealing_matches_rfc_8439() {
    let key: [u8; 32] = core::array::from_fn(|i| 0x80 + i as u8);
    let nonce = [7, 0x4342_4140, 0x4746_4544];
    let context = hex("50515253c0c1c2c3c4c5c6c7");
    let text = b"Ladies and Gentlemen of the class of '99: If I could offer you only one tip for the future, \
                 sunscreen would be it.";
    let mut data = text.to_vec();
    let key = Key::new(&key);
    let tag = key.seal(nonce, &context, &mut data);
    assert_eq!(data[..16], hex("d31a8d34648e60db7b86afbc53ef7ec2"));
    assert_eq!(tag[..], hex("1ae10b594f09e26a7e902ecbd0600691"));
    let mut forged = data.clone();
    forged[3] ^= 1;
    assert_eq!(key.open(nonce, &context, &mut forged, &tag), Err(Forged));
    assert_eq!(
        key.open([8, nonce[1], nonce[2]], &context, &mut data, &tag),
        Err(Forged)
    );
    assert_eq!(key.open(nonce, &context, &mut data, &tag), Ok(()));
    assert_eq!(data, text);
}

#[test]
fn compression_returns_the_same_bytes() {
    let mut random = Random(5);
    let (mut packer, mut packed) = (Compressor::default(), vec![0; SEGMENT * 2]);
    for round in 0..400 {
        let data = if round % 8 == 0 {
            noise(&mut random)
        } else {
            mixed(&mut random)
        };
        let length = packer.compress(&data, &mut packed).unwrap();
        let mut out = Box::new([0; SEGMENT]);
        assert_eq!(decompress(&packed[..length], &mut out), Some(()));
        assert!(out == data, "round {round}");
    }
    let length = packer.compress(&Box::new([7; SEGMENT]), &mut packed).unwrap();
    assert!(length < 400, "{length}");
}

#[test]
fn damaged_packets_never_panic() {
    let mut random = Random(9);
    let (mut packer, mut packed) = (Compressor::default(), vec![0; SEGMENT * 2]);
    let mut out = Box::new([0; SEGMENT]);
    for _ in 0..2000 {
        let length = packer.compress(&mixed(&mut random), &mut packed).unwrap();
        for _ in 0..1 + random.below(6) {
            packed[random.below(length as u64) as usize] = random.next() as u8;
        }
        let _ = decompress(&packed[..random.below(length as u64 + 1) as usize], &mut out);
    }
}

#[test]
fn everything_comes_back_from_memory_and_disk() {
    let mut random = Random(11);
    let disk = Memory::new(1200);
    let mut store = Store::new(&[3; 32], 6 * SEGMENT);
    assert!(store.attach(disk.clone()));
    let mut kept: Vec<Option<Segment>> = (0..64).map(|_| None).collect();
    let mut refused = 0;
    for _ in 0..4000 {
        let at = random.below(64) as usize;
        let who = name(at as u64 % 5, at as u64);
        match kept[at].take() {
            Some(data) => {
                let mut out = Box::new([0; SEGMENT]);
                assert_eq!(store.take(who, &mut out), Ok(()));
                assert!(out == data);
                assert_eq!(store.take(who, &mut out), Err(StoreError::Absent));
            }
            None => {
                let data = match random.below(5) {
                    0 => noise(&mut random),
                    1 => Box::new([random.next() as u8; SEGMENT]),
                    _ => mixed(&mut random),
                };
                match store.put(who, &data) {
                    Ok(()) => kept[at] = Some(data),
                    Err(e) => {
                        assert_eq!(e, StoreError::Full);
                        refused += 1;
                    }
                }
            }
        }
        let usage = store.usage();
        assert!(usage.memory_bytes <= usage.memory_limit && usage.disk_blocks <= usage.disk_limit);
    }
    assert!(store.usage().disk_blocks > 0);
    assert!(refused < 100, "{refused}");
    (0..5).for_each(|owner| store.forget(owner));
    let usage = store.usage();
    assert_eq!((usage.segments, usage.memory_bytes, usage.disk_blocks), (0, 0, 0));
}

#[test]
fn the_disk_sees_only_sealed_bytes_and_cannot_lie() {
    let mut random = Random(13);
    let disk = Memory::new(400);
    let mut store = Store::new(&[4; 32], 0);
    store.attach(disk.clone());
    let mut data = noise(&mut random);
    let secret = b"the password is correct horse battery staple";
    data[1000..1000 + secret.len()].copy_from_slice(secret);
    store.put(name(1, 1), &data).unwrap();
    assert!(!disk.contains(&secret[..16]) && !disk.contains(&data[..16]));
    let old = disk.0.borrow().clone();
    let mut out = Box::new([0; SEGMENT]);
    disk.0.borrow_mut()[BLOCK + 77] ^= 1;
    assert_eq!(store.take(name(1, 1), &mut out), Err(StoreError::Lost));
    assert!(out.iter().all(|&byte| byte == 0));
    store.forget(1);
    store.put(name(1, 1), &data).unwrap();
    disk.0.borrow_mut().copy_from_slice(&old);
    assert_eq!(store.take(name(1, 1), &mut out), Err(StoreError::Lost));
    assert_eq!(store.take(name(2, 1), &mut out), Err(StoreError::Absent));
}

#[test]
fn a_store_without_a_disk_only_compresses() {
    let mut random = Random(17);
    let mut store: Store<Memory> = Store::new(&[5; 32], 2 * SEGMENT);
    assert_eq!(store.put(name(1, 1), &noise(&mut random)), Err(StoreError::Full));
    let mut count = 0;
    while store.put(name(1, count), &mixed(&mut random)).is_ok() {
        count += 1;
    }
    assert!(count > 2, "{count}");
}

fn table(disk: &Memory, entries: &[(u8, u32, u32)]) {
    let mut bytes = disk.0.borrow_mut();
    for (slot, &(kind, start, sectors)) in entries.iter().enumerate() {
        let at = 446 + slot * 16;
        bytes[at + 4] = kind;
        bytes[at + 8..at + 12].copy_from_slice(&start.to_le_bytes());
        bytes[at + 12..at + 16].copy_from_slice(&sectors.to_le_bytes());
    }
    bytes[510..512].copy_from_slice(&[0x55, 0xaa]);
}

#[test]
fn swap_is_added_after_the_system_volume() {
    let mut disk = Memory::new(4096);
    table(&disk, &[(0xef, 2048, 2048), (0x7f, 4096, 8008)]);
    assert_eq!(partition::find(&mut disk), Ok(None));
    assert_eq!(partition::create(&mut disk, 5000), Err(CreateError::NoRoom));
    let area = partition::create(&mut disk, 1000).unwrap();
    assert_eq!(
        area,
        Area {
            first: 1536,
            blocks: 1000
        }
    );
    assert_eq!(partition::find(&mut disk), Ok(Some(area)));
    assert_eq!(partition::create(&mut disk, 100), Err(CreateError::Exists));
}

#[test]
fn foreign_disks_are_left_alone() {
    let mut disk = Memory::new(4096);
    assert_eq!(partition::create(&mut disk, 1000), Err(CreateError::NotOurDisk));
    table(&disk, &[(0x83, 2048, 2048), (0x82, 4096, 4096)]);
    let before = disk.0.borrow().clone();
    assert_eq!(partition::create(&mut disk, 1000), Err(CreateError::NotOurDisk));
    assert_eq!(partition::find(&mut disk), Ok(None));
    assert!(*disk.0.borrow() == before);
}

#[test]
fn equal_bytes_are_not_stored_without_limit() {
    let mut store: Store<Memory> = Store::new(&[1; 32], 1 << 20);
    let zeros = Box::new([0; SEGMENT]);
    let stored = (0..5000)
        .take_while(|&segment| store.put(name(1, segment), &zeros).is_ok())
        .count();
    assert_eq!(stored, 1024);
}

#[test]
fn a_huge_range_is_discarded_at_once() {
    let mut store: Store<Memory> = Store::new(&[1; 32], 1 << 20);
    let zeros = Box::new([0; SEGMENT]);
    for (owner, segment) in [(1, 3), (1, 1 << 50), (1, u64::MAX), (2, 3)] {
        store.put(name(owner, segment), &zeros).unwrap();
    }
    store.discard(1, 4..u64::MAX);
    assert_eq!(store.usage().segments, 3);
    store.discard(1, 9..9);
    store.forget(1);
    assert_eq!(store.usage().segments, 1);
}

#[test]
fn a_full_store_still_trades_one_segment_for_another() {
    let mut random = Random(0x7ade);
    let mut store: Store<Memory> = Store::new(&[3; 32], 2 * SEGMENT);
    let kept = [noise(&mut random), noise(&mut random)];
    assert!(store.attach(Memory::new(1 + SEGMENT / BLOCK)));
    store.put(name(1, 0), &kept[0]).unwrap();
    assert_eq!(store.put(name(1, 1), &kept[1]), Err(StoreError::Full));

    let mut data = kept[1].clone();
    store.trade(name(1, 0), name(1, 1), &mut data).unwrap();
    assert!(data == kept[0]);

    let mut missing = data.clone();
    assert_eq!(
        store.trade(name(1, 0), name(1, 2), &mut missing),
        Err(StoreError::Absent)
    );
    assert!(missing == data);

    store.take(name(1, 1), &mut data).unwrap();
    assert!(data == kept[1]);
}
