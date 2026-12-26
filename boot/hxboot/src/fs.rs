use crate::config::VolumeSpec;
use crate::efi::*;
use crate::uefi::{self, Error, check};

const PATH_MAX: usize = 256;
const READ_CHUNK: usize = 1 << 20;
const FILE_MAX: u64 = 1 << 30;

pub struct Volume {
    device: Handle,
    root: *mut File,
}

pub struct Loaded {
    pub base: u64,
    pub len: usize,
}

impl Loaded {
    pub fn bytes(&self) -> &'static [u8] {
        unsafe { core::slice::from_raw_parts(self.base as *const u8, self.len) }
    }
}

impl Volume {
    pub fn boot_volume() -> Result<Self, Error> {
        let loaded: *mut LoadedImage = uefi::protocol(uefi::image(), &LOADED_IMAGE)?;
        Self::open(unsafe { (*loaded).device_handle })
    }

    pub fn open(device: Handle) -> Result<Self, Error> {
        let fs: *mut SimpleFileSystem = uefi::protocol(device, &SIMPLE_FILE_SYSTEM)?;
        let mut root: *mut File = core::ptr::null_mut();
        check(unsafe { ((*fs).open_volume)(fs, &mut root) }, "OpenVolume")?;
        if root.is_null() {
            return Err(Error::Missing("the volume"));
        }
        Ok(Self { device, root })
    }

    pub fn device(&self) -> Handle {
        self.device
    }

    fn open_file(&self, path: &str) -> Option<*mut File> {
        let (wide, _) = wide_path(path).ok()?;
        let mut file: *mut File = core::ptr::null_mut();
        let status = unsafe { ((*self.root).open)(self.root, &mut file, wide.as_ptr(), FILE_MODE_READ, 0) };
        (status == SUCCESS && !file.is_null()).then_some(file)
    }

    pub fn exists(&self, path: &str) -> bool {
        match self.open_file(path) {
            Some(f) => {
                unsafe { ((*f).close)(f) };
                true
            }
            None => false,
        }
    }

    pub fn list(&self, dir: &str, mut f: impl FnMut(&str, bool)) {
        let Some(file) = self.open_file(dir) else { return };
        let mut buf = [0u64; 128];
        let mut name = [0u8; NAME_MAX];
        loop {
            let mut size = core::mem::size_of_val(&buf);
            let status = unsafe { ((*file).read)(file, &mut size, buf.as_mut_ptr() as *mut u8) };
            if status != SUCCESS || size < NAME_OFFSET + 2 {
                break;
            }
            let info = unsafe { &*(buf.as_ptr() as *const FileInfo) };
            let units = unsafe {
                core::slice::from_raw_parts(
                    (buf.as_ptr() as *const u8).add(NAME_OFFSET) as *const u16,
                    (size - NAME_OFFSET) / 2,
                )
            };
            let mut n = 0;
            let mut ascii = true;
            for &u in units.iter().take_while(|&&u| u != 0) {
                if !(0x20..0x7f).contains(&u) || n == NAME_MAX {
                    ascii = false;
                    break;
                }
                name[n] = u as u8;
                n += 1;
            }
            if !ascii || n == 0 {
                continue;
            }
            let text = core::str::from_utf8(&name[..n]).unwrap_or("");
            if text != "." && text != ".." {
                f(text, info.attribute & FILE_DIRECTORY != 0);
            }
        }
        unsafe { ((*file).close)(file) };
    }

    pub fn read(&self, path: &str) -> Result<Loaded, Error> {
        self.read_with(path, None, |_, _| {})
    }

    pub fn read_with(
        &self,
        path: &str,
        limit: Option<usize>,
        progress: impl FnMut(usize, usize),
    ) -> Result<Loaded, Error> {
        let Some(file) = self.open_file(path) else {
            crate::println!("hxboot: cannot open {path}");
            return Err(Error::Missing("the file"));
        };
        let result = read_open(file, limit, progress);
        unsafe { ((*file).close)(file) };
        result
    }
}

const NAME_OFFSET: usize = 80;
const NAME_MAX: usize = 128;
const MAX_VOLUMES: usize = 32;
const NODE_MEDIA: u8 = 0x04;
const NODE_HARD_DRIVE: u8 = 0x01;
const NODE_END: u8 = 0x7f;
const PATH_LIMIT: usize = 4096;

#[derive(Clone, Copy)]
pub struct Found {
    pub handle: Handle,
    pub spec: VolumeSpec,
    signature: [u8; 16],
    signature_type: u8,
}

impl Found {
    fn partuuid_matches(&self, want: &str) -> bool {
        let mut text = [0u8; 36];
        let n = match self.signature_type {
            2 => {
                let g = &self.signature;
                let order = [3, 2, 1, 0, 5, 4, 7, 6, 8, 9, 10, 11, 12, 13, 14, 15];
                let mut n = 0;
                for (i, &k) in order.iter().enumerate() {
                    if matches!(i, 4 | 6 | 8 | 10) {
                        text[n] = b'-';
                        n += 1;
                    }
                    text[n..n + 2].copy_from_slice(&hex(g[k]));
                    n += 2;
                }
                n
            }
            1 => {
                let mut n = 0;
                for k in (0..4).rev() {
                    text[n..n + 2].copy_from_slice(&hex(self.signature[k]));
                    n += 2;
                }
                text[n] = b'-';
                text[n + 1..n + 3].copy_from_slice(&hex(self.spec.partition as u8));
                n + 3
            }
            _ => return false,
        };
        text[..n].eq_ignore_ascii_case(want.as_bytes())
    }
}

fn hex(b: u8) -> [u8; 2] {
    const DIGITS: &[u8; 16] = b"0123456789abcdef";
    [DIGITS[(b >> 4) as usize], DIGITS[(b & 15) as usize]]
}

struct Node {
    kind: u8,
    sub: u8,
    off: usize,
    len: usize,
}

fn nodes(path: *const u8, mut f: impl FnMut(&Node, &[u8]) -> bool) {
    let mut off = 0;
    while off + 4 <= PATH_LIMIT {
        let head = unsafe { core::slice::from_raw_parts(path.add(off), 4) };
        let len = u16::from_le_bytes([head[2], head[3]]) as usize;
        if head[0] == NODE_END || len < 4 || off + len > PATH_LIMIT {
            return;
        }
        let node = Node {
            kind: head[0],
            sub: head[1],
            off,
            len,
        };
        let body = unsafe { core::slice::from_raw_parts(path.add(off), len) };
        if !f(&node, body) {
            return;
        }
        off += len;
    }
}

pub struct Volumes {
    list: [Option<Found>; MAX_VOLUMES],
    count: usize,
}

impl Volumes {
    pub fn scan() -> Self {
        let mut out = Self {
            list: [None; MAX_VOLUMES],
            count: 0,
        };
        let mut n = 0usize;
        let mut handles: *mut Handle = core::ptr::null_mut();
        let status = unsafe {
            (uefi::boot().locate_handle_buffer)(
                BY_PROTOCOL,
                &SIMPLE_FILE_SYSTEM,
                core::ptr::null_mut(),
                &mut n,
                &mut handles,
            )
        };
        if status != SUCCESS || handles.is_null() {
            return out;
        }
        let mut disks: [(*const u8, usize); MAX_VOLUMES] = [(core::ptr::null(), 0); MAX_VOLUMES];
        let mut disk_count = 0;
        for i in 0..n.min(MAX_VOLUMES) {
            let handle = unsafe { *handles.add(i) };
            let Ok(path) = uefi::protocol::<u8>(handle, &DEVICE_PATH) else {
                continue;
            };
            let mut prefix = None;
            let mut partition = 0;
            let mut signature = [0u8; 16];
            let mut signature_type = 0;
            let mut end = 0;
            nodes(path, |node, body| {
                end = node.off + node.len;
                if node.kind == NODE_MEDIA && node.sub == NODE_HARD_DRIVE && node.len >= 42 {
                    prefix = Some(node.off);
                    partition = u32::from_le_bytes(body[4..8].try_into().unwrap()) as usize;
                    signature.copy_from_slice(&body[24..40]);
                    signature_type = body[41];
                    return false;
                }
                true
            });
            let key_len = prefix.unwrap_or(end);
            let key = unsafe { core::slice::from_raw_parts(path, key_len) };
            let disk = match disks[..disk_count]
                .iter()
                .position(|&(p, l)| l == key_len && unsafe { core::slice::from_raw_parts(p, l) } == key)
            {
                Some(d) => d,
                None => {
                    disks[disk_count] = (path, key_len);
                    disk_count += 1;
                    disk_count - 1
                }
            };
            out.list[out.count] = Some(Found {
                handle,
                spec: VolumeSpec {
                    disk,
                    partition: if prefix.is_some() { partition.min(255) } else { 0 },
                },
                signature,
                signature_type,
            });
            out.count += 1;
        }
        unsafe { (uefi::boot().free_pool)(handles as *mut u8) };
        out
    }

    pub fn iter(&self) -> impl Iterator<Item = Found> + '_ {
        self.list[..self.count].iter().flatten().copied()
    }

    pub fn find(&self, spec: &str) -> Option<Found> {
        match spec.strip_prefix("partuuid=") {
            Some(want) => self.iter().find(|f| f.partuuid_matches(want)),
            None => {
                let want = VolumeSpec::parse(spec)?;
                self.iter().find(|f| f.spec == want)
            }
        }
    }

    pub fn spec_of(&self, handle: Handle) -> Option<VolumeSpec> {
        self.iter().find(|f| f.handle == handle).map(|f| f.spec)
    }
}

pub fn wide_path(path: &str) -> Result<([u16; PATH_MAX], usize), Error> {
    let mut wide = [0u16; PATH_MAX];
    let mut n = 0;
    for c in path.chars() {
        let c = if c == '/' { '\\' } else { c };
        let mut units = [0u16; 2];
        let enc = c.encode_utf16(&mut units);
        if n + enc.len() >= PATH_MAX {
            return Err(Error::Kernel("path too long"));
        }
        wide[n..n + enc.len()].copy_from_slice(enc);
        n += enc.len();
    }
    Ok((wide, n))
}

fn read_open(file: *mut File, limit: Option<usize>, mut progress: impl FnMut(usize, usize)) -> Result<Loaded, Error> {
    let mut info = [0u64; 64];
    let mut size = core::mem::size_of_val(&info);
    check(
        unsafe { ((*file).get_info)(file, &FILE_INFO, &mut size, info.as_mut_ptr() as *mut u8) },
        "GetInfo",
    )?;
    if size < core::mem::size_of::<FileInfo>() {
        return Err(Error::Firmware("GetInfo", LOAD_ERROR));
    }
    let info = unsafe { &*(info.as_ptr() as *const FileInfo) };
    if info.file_size > FILE_MAX {
        return Err(Error::Kernel("file larger than 1 GiB"));
    }
    let len = limit.map_or(info.file_size as usize, |limit| limit.min(info.file_size as usize));
    let base = uefi::allocate(LOADER_DATA, ALLOCATE_ANY_PAGES, 0, len.max(1))?;
    let mut done = 0;
    while done < len {
        let mut chunk = (len - done).min(READ_CHUNK);
        let status = unsafe { ((*file).read)(file, &mut chunk, (base as usize + done) as *mut u8) };
        if status != SUCCESS || chunk == 0 || chunk > READ_CHUNK.min(len - done) {
            uefi::free(base, len.max(1));
            return Err(Error::Firmware("Read", status));
        }
        done += chunk;
        progress(done, len);
    }
    Ok(Loaded { base, len })
}
