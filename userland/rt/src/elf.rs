pub const PT_LOAD: u32 = 1;
pub const PT_DYNAMIC: u32 = 2;
pub const PT_TLS: u32 = 7;
pub const PT_GNU_RELRO: u32 = 0x6474_e552;
const PF_W: u32 = 2;

const E_PHOFF: usize = 32;
const E_PHENTSIZE: usize = 54;
const E_PHNUM: usize = 56;

#[derive(Clone, Copy)]
pub struct Segment {
    pub kind: u32,
    flags: u32,
    pub offset: usize,
    pub vaddr: usize,
    pub filesz: usize,
    pub memsz: usize,
    pub align: usize,
}

impl Segment {
    pub const fn writable(&self) -> bool {
        self.flags & PF_W != 0
    }
}

#[derive(Clone, Copy)]
pub struct Image {
    header: usize,
}

unsafe fn read<T: Copy>(addr: usize) -> T {
    unsafe { core::ptr::read_unaligned(addr as *const T) }
}

impl Image {
    pub const unsafe fn at(header: usize) -> Self {
        Self { header }
    }

    pub fn segments(self) -> impl Iterator<Item = Segment> {
        let (table, entry, count) = unsafe {
            (
                self.header
                    .wrapping_add(read::<u64>(self.header.wrapping_add(E_PHOFF)) as usize),
                read::<u16>(self.header.wrapping_add(E_PHENTSIZE)) as usize,
                read::<u16>(self.header.wrapping_add(E_PHNUM)) as usize,
            )
        };
        (0..count).map(move |i| {
            let p = table.wrapping_add(i.wrapping_mul(entry));
            unsafe {
                Segment {
                    kind: read::<u32>(p),
                    flags: read::<u32>(p.wrapping_add(4)),
                    offset: read::<u64>(p.wrapping_add(8)) as usize,
                    vaddr: read::<u64>(p.wrapping_add(16)) as usize,
                    filesz: read::<u64>(p.wrapping_add(32)) as usize,
                    memsz: read::<u64>(p.wrapping_add(40)) as usize,
                    align: read::<u64>(p.wrapping_add(48)) as usize,
                }
            }
        })
    }

    pub fn segment(self, kind: u32) -> Option<Segment> {
        self.segments().find(|s| s.kind == kind)
    }

    pub fn bias(self) -> usize {
        self.segments()
            .find(|s| s.kind == PT_LOAD && s.offset == 0)
            .map_or(0, |s| self.header.wrapping_sub(s.vaddr))
    }
}
