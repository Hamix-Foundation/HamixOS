use crate::CPtr;

pub const SLOT_NULL: CPtr = 0;
pub const SLOT_TCB: CPtr = 1;
pub const SLOT_CNODE: CPtr = 2;
pub const SLOT_VSPACE: CPtr = 3;
pub const SLOT_IRQ_CONTROL: CPtr = 4;
pub const SLOT_ASID_CONTROL: CPtr = 5;
pub const SLOT_ASID_POOL: CPtr = 6;
pub const SLOT_IPC_BUFFER: CPtr = 7;
pub const SLOT_BOOTINFO_FRAME: CPtr = 8;
pub const SLOT_SCHED_CONTEXT: CPtr = 9;
pub const SLOT_IO_PORT_CONTROL: CPtr = 10;
pub const SLOT_DOMAIN_SET: CPtr = 11;
pub const SLOT_IO_SPACE_CONTROL: CPtr = 12;
pub const SLOT_FIRST_FREE_FIXED: CPtr = 13;

pub const MAX_UNTYPEDS: usize = 240;
pub const MAX_CPUS: usize = 16;

#[repr(C)]
#[derive(Clone, Copy, Debug, Default)]
pub struct SlotRegion {
    pub start: CPtr,
    pub end: CPtr,
}

impl SlotRegion {
    pub const fn len(&self) -> usize {
        self.end - self.start
    }

    pub const fn is_empty(&self) -> bool {
        self.end == self.start
    }
}

#[repr(C)]
#[derive(Clone, Copy, Debug, Default)]
pub struct UntypedDesc {
    pub paddr: usize,
    pub size_bits: u8,
    pub is_device: u8,
    pub cluster: u8,
    pub padding: [u8; 5],
}

#[repr(C)]
pub struct BootInfo {
    pub magic: usize,
    pub abi_version: usize,
    pub node_id: usize,
    pub num_nodes: usize,
    pub ipc_buffer: usize,
    pub cnode_bits: usize,
    pub max_priority: usize,
    pub acpi_rsdp: usize,
    pub fdt: usize,
    pub fdt_size: usize,
    pub user_top: usize,
    pub domains: usize,
    pub empty: SlotRegion,
    pub user_image_frames: SlotRegion,
    pub user_image_paging: SlotRegion,
    pub untyped: SlotRegion,
    pub sched_control: SlotRegion,
    pub untyped_list: [UntypedDesc; MAX_UNTYPEDS],
    pub vector_bytes: usize,
    pub clusters: usize,
    pub cpu_cluster: [u8; MAX_CPUS],
    pub counter_frequency: usize,
    pub extra: usize,
    pub extra_size: usize,
    pub platform_control: CPtr,
    pub debug_control: CPtr,
}

const _: () = assert!(core::mem::size_of::<BootInfo>() <= 4096);

pub const BOOTINFO_MAGIC: usize = 0x5a45_524e_4f42_4f4f;

pub mod extra {
    pub const CMDLINE: u32 = 1;
    pub const ENTROPY: u32 = 2;
    pub const FRAMEBUFFER: u32 = 3;
    pub const INITRD: u32 = 4;
    pub const INITRD_MEMORY: u32 = 5;
    pub const WALL_CLOCK: u32 = 6;
    pub const CPU_FEATURES: u32 = 7;
    pub const ENTROPY_BYTES: usize = 32;
    pub const RECORD_ALIGN: usize = 8;

    pub mod cpu {
        pub const ARM_CRC32: u64 = 1 << 0;
        pub const ARM_RANDOM: u64 = 1 << 1;
        pub const ARM_AES: u64 = 1 << 2;
        pub const ARM_PMULL: u64 = 1 << 3;
        pub const ARM_SHA1: u64 = 1 << 4;
        pub const ARM_SHA2: u64 = 1 << 5;
        pub const ARM_SHA512: u64 = 1 << 6;
        pub const ARM_SHA3: u64 = 1 << 7;
        pub const ARM_ATOMICS: u64 = 1 << 8;
    }

    pub mod pixel {
        pub const RGBX8888: u32 = 1;
        pub const BGRX8888: u32 = 2;
    }

    #[repr(C)]
    #[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
    pub struct Header {
        pub kind: u32,
        pub len: u32,
    }

    #[repr(C)]
    #[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
    pub struct Framebuffer {
        pub base: u64,
        pub size: u64,
        pub width: u32,
        pub height: u32,
        pub stride: u32,
        pub format: u32,
    }

    #[repr(C)]
    #[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
    pub struct Initrd {
        pub vaddr: u64,
        pub size: u64,
        pub frames_start: u64,
        pub frames_end: u64,
        pub frame_bits: u64,
    }

    #[repr(C)]
    #[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
    pub struct InitrdMemory {
        pub paddr: u64,
        pub size: u64,
        pub untyped_start: u64,
        pub untyped_end: u64,
        pub cluster: u64,
    }

    #[repr(C)]
    #[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
    pub struct WallClock {
        pub unix_ns: i64,
        pub counter: u64,
    }

    pub const HEADER_SIZE: usize = core::mem::size_of::<Header>();
    pub const INITRD_BYTES: usize = core::mem::size_of::<Initrd>();
    pub const INITRD_MEMORY_BYTES: usize = core::mem::size_of::<InitrdMemory>();
    pub const WALL_CLOCK_BYTES: usize = core::mem::size_of::<WallClock>();
    pub const CPU_FEATURES_BYTES: usize = core::mem::size_of::<u64>();

    fn word(b: &[u8], i: usize) -> Option<u64> {
        Some(u64::from_le_bytes(b.get(i * 8..i * 8 + 8)?.try_into().ok()?))
    }

    fn pack<const N: usize>(words: &[u64]) -> [u8; N] {
        let mut out = [0u8; N];
        for (dst, w) in out.as_chunks_mut::<8>().0.iter_mut().zip(words) {
            dst.copy_from_slice(&w.to_le_bytes());
        }
        out
    }

    pub fn cpu_features(b: &[u8]) -> Option<u64> {
        word(b, 0)
    }

    impl InitrdMemory {
        pub fn from_bytes(b: &[u8]) -> Option<Self> {
            Some(Self {
                paddr: word(b, 0)?,
                size: word(b, 1)?,
                untyped_start: word(b, 2)?,
                untyped_end: word(b, 3)?,
                cluster: word(b, 4)?,
            })
        }

        pub fn to_bytes(&self) -> [u8; INITRD_MEMORY_BYTES] {
            pack(&[
                self.paddr,
                self.size,
                self.untyped_start,
                self.untyped_end,
                self.cluster,
            ])
        }

        pub fn untyped_bits(self) -> impl Iterator<Item = u32> {
            let size = self.size;
            (0..u64::BITS).rev().filter(move |b| size & (1 << b) != 0)
        }
    }

    impl WallClock {
        pub fn from_bytes(b: &[u8]) -> Option<Self> {
            Some(Self {
                unix_ns: word(b, 0)? as i64,
                counter: word(b, 1)?,
            })
        }

        pub fn to_bytes(&self) -> [u8; WALL_CLOCK_BYTES] {
            pack(&[self.unix_ns as u64, self.counter])
        }
    }

    impl Initrd {
        pub fn from_bytes(b: &[u8]) -> Option<Self> {
            Some(Self {
                vaddr: word(b, 0)?,
                size: word(b, 1)?,
                frames_start: word(b, 2)?,
                frames_end: word(b, 3)?,
                frame_bits: word(b, 4)?,
            })
        }

        pub fn to_bytes(&self) -> [u8; INITRD_BYTES] {
            pack(&[
                self.vaddr,
                self.size,
                self.frames_start,
                self.frames_end,
                self.frame_bits,
            ])
        }
    }

    pub const fn record_size(len: usize) -> usize {
        (HEADER_SIZE + len).next_multiple_of(RECORD_ALIGN)
    }

    #[derive(Clone, Copy)]
    pub struct Records<'a> {
        bytes: &'a [u8],
    }

    impl<'a> Records<'a> {
        pub const fn new(bytes: &'a [u8]) -> Self {
            Self { bytes }
        }

        pub fn record(mut self, kind: u32) -> Option<&'a [u8]> {
            self.find_map(|(k, data)| (k == kind).then_some(data))
        }
    }

    impl<'a> Iterator for Records<'a> {
        type Item = (u32, &'a [u8]);

        fn next(&mut self) -> Option<Self::Item> {
            let head = self.bytes.get(..HEADER_SIZE)?;
            let kind = u32::from_le_bytes([head[0], head[1], head[2], head[3]]);
            let len = u32::from_le_bytes([head[4], head[5], head[6], head[7]]) as usize;
            let data = self.bytes.get(HEADER_SIZE..HEADER_SIZE.checked_add(len)?)?;
            self.bytes = self.bytes.get(record_size(len)..).unwrap_or(&[]);
            Some((kind, data))
        }
    }

    impl Framebuffer {
        pub fn from_bytes(b: &[u8]) -> Option<Self> {
            let w = |i: usize| -> Option<u32> { Some(u32::from_le_bytes(b.get(i..i + 4)?.try_into().ok()?)) };
            let d = |i: usize| -> Option<u64> { Some(u64::from_le_bytes(b.get(i..i + 8)?.try_into().ok()?)) };
            Some(Self {
                base: d(0)?,
                size: d(8)?,
                width: w(16)?,
                height: w(20)?,
                stride: w(24)?,
                format: w(28)?,
            })
        }

        pub fn to_bytes(&self) -> [u8; 32] {
            let mut out = [0u8; 32];
            out[0..8].copy_from_slice(&self.base.to_le_bytes());
            out[8..16].copy_from_slice(&self.size.to_le_bytes());
            out[16..20].copy_from_slice(&self.width.to_le_bytes());
            out[20..24].copy_from_slice(&self.height.to_le_bytes());
            out[24..28].copy_from_slice(&self.stride.to_le_bytes());
            out[28..32].copy_from_slice(&self.format.to_le_bytes());
            out
        }
    }
}
