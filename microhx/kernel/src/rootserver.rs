use microhx_abi::bootinfo::extra::{self, ENTROPY_BYTES, INITRD_BYTES, INITRD_MEMORY_BYTES, record_size};
use microhx_abi::bootinfo::*;
use microhx_abi::object::{
    LARGE_PAGE_BITS, MAX_UNTYPED_BITS, MIN_UNTYPED_BITS, PAGE_SIZE, SCHED_CONTEXT_BITS, SLOT_BITS,
};
use microhx_abi::{BootInfo, Rights, SlotRegion, UntypedDesc};
use microhx_boot::cpio::Archive;

use crate::arch::mmu;
use crate::boot::{BootParams, Region};
use crate::cap::lookup::slot_of;
use crate::cap::{Cap, Cte, FrameSize, Mapping, cte};
use crate::config::ROOT_CNODE_BITS;
use crate::mem::paging::{self, Attr, MemKind};
use crate::mem::{align_down, align_up, frames, phys_ptr, phys_to_virt};
use crate::object::sched_context::{self, SchedContext};
use crate::object::tcb::Tcb;
use crate::object::{obj, vspace};
use crate::sched;
use microhx_boot::elf::Elf;

const ROOT_ASID: usize = 1;
const STACK_PAGES: usize = 16;
const MAX_FDT_COPY: usize = 1 << 20;
const LARGE_PAGE: usize = 1 << LARGE_PAGE_BITS;
const DEFAULT_ROOT_TASK: &str = "hxroot";

struct Builder {
    cnode: Cap,
    next_slot: usize,
    vspace_root: usize,
}

impl Builder {
    fn alloc(&self, bytes: usize) -> usize {
        frames::alloc(bytes, bytes.max(PAGE_SIZE)).expect("out of memory while building the root task")
    }

    fn slot(&self, i: usize) -> *mut crate::cap::Cte {
        slot_of(&self.cnode, i)
    }

    fn push(&mut self, cap: Cap) -> usize {
        let i = self.next_slot;
        assert!(i < 1 << ROOT_CNODE_BITS, "root CNode is full");
        cte::insert_original(cap, self.slot(i));
        self.next_slot += 1;
        i
    }

    fn ensure_tables(&mut self, va: usize, size: FrameSize) {
        while let Err(level) = paging::lookup_slot(self.vspace_root, va, size.level()) {
            let table = self.alloc(PAGE_SIZE);
            let pte = paging::lookup_slot(self.vspace_root, va, level).unwrap();
            unsafe { *pte = mmu::make_table(table, true) };
            let base = align_down(va, paging::level_size(level));
            self.push(Cap::page_table(table).with_mapping(
                Some(Mapping {
                    asid: ROOT_ASID,
                    vaddr: base,
                }),
                level,
            ));
        }
    }

    fn map_page(&mut self, va: usize, pa: usize, write: bool, exec: bool) -> usize {
        self.map_frame(va, pa, FrameSize::Small, write, exec)
    }

    fn map_child_frame(&mut self, va: usize, pa: usize, parent: *mut Cte) {
        let cap = self.install_leaf(va, pa, FrameSize::Large, false, false);
        let slot = self.next_slot;
        assert!(slot < 1 << ROOT_CNODE_BITS, "root CNode is full");
        cte::insert_child(cap, parent, self.slot(slot));
        self.next_slot += 1;
    }

    fn map_frame(&mut self, va: usize, pa: usize, size: FrameSize, write: bool, exec: bool) -> usize {
        let cap = self.install_leaf(va, pa, size, write, exec);
        self.push(cap)
    }

    fn install_leaf(&mut self, va: usize, pa: usize, size: FrameSize, write: bool, exec: bool) -> Cap {
        let leaf = size.level();
        let pte = paging::lookup_slot(self.vspace_root, va, leaf).expect("root task page table");
        let attr = Attr {
            write,
            exec,
            user: true,
            global: false,
            kind: MemKind::Normal,
        };
        unsafe { *pte = mmu::make_leaf(pa, leaf, attr) };
        Cap::frame(pa, size, Rights::RW, false).with_mapping(
            Some(Mapping {
                asid: ROOT_ASID,
                vaddr: va,
            }),
            0,
        )
    }
}

struct Records<'a> {
    out: &'a mut [u8],
    at: usize,
}

impl Records<'_> {
    fn push(&mut self, kind: u32, data: &[u8]) {
        let header = extra::Header {
            kind,
            len: data.len() as u32,
        };
        let body = self.at + extra::HEADER_SIZE;
        self.out[self.at..self.at + 4].copy_from_slice(&header.kind.to_le_bytes());
        self.out[self.at + 4..body].copy_from_slice(&header.len.to_le_bytes());
        self.out[body..body + data.len()].copy_from_slice(data);
        self.at += record_size(data.len());
    }
}

fn framebuffer_record(fb: microhx_boot::Framebuffer) -> Option<extra::Framebuffer> {
    let format = match fb.format {
        microhx_boot::pixel::RGBX8888 => extra::pixel::RGBX8888,
        microhx_boot::pixel::BGRX8888 => extra::pixel::BGRX8888,
        _ => return None,
    };
    Some(extra::Framebuffer {
        base: fb.base,
        size: fb.size,
        width: fb.width,
        height: fb.height,
        stride: fb.stride,
        format,
    })
}

struct Extra {
    cmdline: &'static str,
    entropy: Option<[u8; ENTROPY_BYTES]>,
    framebuffer: Option<extra::Framebuffer>,
    wall_clock: Option<extra::WallClock>,
    initrd: extra::Initrd,
    initrd_memory: extra::InitrdMemory,
}

impl Extra {
    fn collect(params: &BootParams) -> Self {
        let mut pool = crate::entropy::gather(params);
        let sources = pool.sources();
        crate::kprintln!(
            "entropy for user space: {}",
            match (sources.firmware, sources.hardware) {
                (true, true) => "firmware seed and cpu rng",
                (true, false) => "firmware seed",
                (false, true) => "cpu rng",
                (false, false) => "none, the root task must gather its own",
            }
        );
        Self {
            cmdline: params.cmdline,
            entropy: sources.strong().then(|| pool.extract()),
            framebuffer: params.framebuffer.and_then(framebuffer_record),
            wall_clock: params.wall_clock.map(|w| extra::WallClock {
                unix_ns: w.unix_ns,
                counter: w.counter,
            }),
            initrd: extra::Initrd::default(),
            initrd_memory: extra::InitrdMemory::default(),
        }
    }

    fn len(&self) -> usize {
        record_size(self.cmdline.len())
            + self.entropy.map_or(0, |e| record_size(e.len()))
            + self
                .framebuffer
                .map_or(0, |_| record_size(size_of::<extra::Framebuffer>()))
            + self.wall_clock.map_or(0, |_| record_size(extra::WALL_CLOCK_BYTES))
            + record_size(extra::CPU_FEATURES_BYTES)
            + record_size(INITRD_BYTES)
            + record_size(INITRD_MEMORY_BYTES)
    }

    fn write(&self, out: &mut [u8]) {
        let mut r = Records { out, at: 0 };
        r.push(extra::CMDLINE, self.cmdline.as_bytes());
        if let Some(seed) = self.entropy {
            r.push(extra::ENTROPY, &seed);
        }
        if let Some(fb) = self.framebuffer {
            r.push(extra::FRAMEBUFFER, &fb.to_bytes());
        }
        if let Some(clock) = self.wall_clock {
            r.push(extra::WALL_CLOCK, &clock.to_bytes());
        }
        r.push(extra::CPU_FEATURES, &crate::arch::features::for_user().to_le_bytes());
        r.push(extra::INITRD, &self.initrd.to_bytes());
        r.push(extra::INITRD_MEMORY, &self.initrd_memory.to_bytes());
    }
}

struct Initrd {
    pa: usize,
    len: usize,
}

impl Initrd {
    fn relocate(params: &BootParams) -> Self {
        let region = params.initrd.expect("no initrd was supplied by the boot loader");
        let len = region.len();
        let mapped = align_up(len, LARGE_PAGE);
        let largest = 1 << (usize::BITS - 1 - mapped.leading_zeros());
        let pa = frames::alloc(mapped, largest).expect("out of memory for the initrd");
        unsafe { core::ptr::copy_nonoverlapping(phys_to_virt(region.start) as *const u8, phys_ptr::<u8>(pa), len) };
        let mut reusable = params.ram.clone();
        params.reserved.iter().for_each(|r| reusable.remove(*r));
        reusable.remove(crate::mem::kernel_phys_region());
        reusable.remove(Region::new(0, region.start));
        reusable.remove(Region::new(region.end, usize::MAX));
        reusable.iter().for_each(|r| frames::release(r.align_inward(PAGE_SIZE)));
        Self { pa, len }
    }

    fn bytes(&self) -> &'static [u8] {
        unsafe { core::slice::from_raw_parts(phys_ptr::<u8>(self.pa), self.len) }
    }

    fn mapped_len(&self) -> usize {
        align_up(self.len, LARGE_PAGE)
    }

    fn memory(&self) -> extra::InitrdMemory {
        extra::InitrdMemory {
            paddr: self.pa as u64,
            size: self.mapped_len() as u64,
            cluster: crate::cluster::of_paddr(self.pa) as u64,
            ..Default::default()
        }
    }

    fn untypeds(&self) -> impl Iterator<Item = Cap> {
        let memory = self.memory();
        memory.untyped_bits().scan(self.pa, |base, bits| {
            let mut ut = Cap::untyped(*base, bits as usize, false);
            ut.set_untyped_free(1 << bits);
            *base += 1 << bits;
            Some(ut)
        })
    }
}

fn root_task_path(cmdline: &str) -> &str {
    cmdline
        .split_ascii_whitespace()
        .find_map(|a| a.strip_prefix("roottask="))
        .unwrap_or(DEFAULT_ROOT_TASK)
}

fn root_task_image(archive: Archive<'static>, path: &str) -> Elf<'static> {
    let entries = archive
        .validate()
        .unwrap_or_else(|e| panic!("initrd is not a cpio newc archive: {e:?}"));
    let file = archive
        .find(path)
        .ok()
        .flatten()
        .filter(|f| f.is_regular())
        .unwrap_or_else(|| panic!("initrd ({entries} entries) has no root task '{path}'"));
    crate::kprintln!(
        "initrd: {entries} entries, root task '{path}' of {} bytes",
        file.data.len()
    );
    Elf::parse(file.data)
        .unwrap_or_else(|e| panic!("root task '{path}' is not a valid 64-bit little endian ELF: {e:?}"))
}

pub fn create(params: &BootParams) {
    let initrd = Initrd::relocate(params);
    let elf = root_task_image(Archive::new(initrd.bytes()), root_task_path(params.cmdline));

    let lo = elf
        .loads()
        .map(|s| align_down(s.vaddr, PAGE_SIZE))
        .min()
        .expect("root task has no segments");
    let hi = elf
        .loads()
        .map(|s| align_up(s.vaddr + s.memsz, PAGE_SIZE))
        .max()
        .unwrap();
    let bootinfo_va = hi + PAGE_SIZE;
    let ipc_va = bootinfo_va + PAGE_SIZE;
    let stack_bottom = ipc_va + 2 * PAGE_SIZE;
    let stack_top = stack_bottom + STACK_PAGES * PAGE_SIZE;
    let fdt = params
        .fdt
        .and_then(|pa| unsafe { crate::boot::fdt::Fdt::from_ptr(phys_to_virt(pa) as *const u8) })
        .filter(|f| f.packed_len() <= MAX_FDT_COPY);
    let fdt_len = fdt.map_or(0, |f| f.packed_len());
    let fdt_va = stack_top + PAGE_SIZE;
    let mut records = Extra::collect(params);
    let extra_len = records.len();
    let extra_va = fdt_va + align_up(fdt_len, PAGE_SIZE);
    let extra_end = extra_va + align_up(extra_len, PAGE_SIZE);
    let initrd_va = align_up(extra_end, LARGE_PAGE);
    let initrd_end = initrd_va + initrd.mapped_len();

    let cnode_bytes = 1 << (ROOT_CNODE_BITS + SLOT_BITS);
    let cnode_pa = frames::alloc(cnode_bytes, cnode_bytes).expect("root CNode");
    let cnode = Cap::cnode(cnode_pa, ROOT_CNODE_BITS, usize::BITS as usize - ROOT_CNODE_BITS, 0);
    let mut b = Builder {
        cnode,
        next_slot: SLOT_FIRST_FREE_FIXED,
        vspace_root: 0,
    };
    cte::insert_original(cnode, b.slot(SLOT_CNODE));

    let pool_pa = b.alloc(PAGE_SIZE);
    cte::insert_original(vspace::install_pool(pool_pa, 0), b.slot(SLOT_ASID_POOL));

    let root = b.alloc(PAGE_SIZE);
    mmu::init_user_root(root, crate::mem::kspace::root());
    b.vspace_root = root;
    cte::insert_original(Cap::vspace(root), b.slot(SLOT_VSPACE));
    vspace::assign(&unsafe { (*b.slot(SLOT_ASID_POOL)).cap }, b.slot(SLOT_VSPACE)).expect("root ASID");

    cte::insert_original(Cap::irq_control(), b.slot(SLOT_IRQ_CONTROL));
    cte::insert_original(Cap::asid_control(), b.slot(SLOT_ASID_CONTROL));
    cte::insert_original(Cap::domain_set(), b.slot(SLOT_DOMAIN_SET));
    let platform_control = b.push(Cap::platform_control());
    let debug_control = b.push(Cap::debug_control());
    if crate::arch::ioport::SUPPORTED {
        crate::arch::ioport::reserve_kernel();
        cte::insert_original(Cap::io_port_control(), b.slot(SLOT_IO_PORT_CONTROL));
    }
    if crate::iommu::present() {
        cte::insert_original(Cap::io_space_control(), b.slot(SLOT_IO_SPACE_CONTROL));
    }
    let control_start = b.next_slot;
    for cpu in 0..crate::smp::count() {
        b.push(Cap::sched_control(cpu));
    }
    let control_end = b.next_slot;

    let paging_start = b.next_slot;
    (lo..extra_end)
        .step_by(PAGE_SIZE)
        .for_each(|va| b.ensure_tables(va, FrameSize::Small));
    (initrd_va..initrd_end)
        .step_by(LARGE_PAGE)
        .for_each(|va| b.ensure_tables(va, FrameSize::Large));
    let frames_start = b.next_slot;
    {
        let mut va = lo;
        while va < hi {
            let pa = b.alloc(PAGE_SIZE);
            let (mut write, mut exec) = (false, false);
            for s in elf.loads() {
                let (seg_lo, seg_hi) = (s.vaddr, s.vaddr + s.memsz);
                if seg_hi <= va || seg_lo >= va + PAGE_SIZE {
                    continue;
                }
                write |= s.writable();
                exec |= s.executable();
                let file_lo = s.vaddr.max(va);
                let file_hi = (s.vaddr + s.filesz).min(va + PAGE_SIZE);
                if file_hi > file_lo {
                    let src = elf
                        .bytes(s.offset + (file_lo - s.vaddr), file_hi - file_lo)
                        .expect("segment bytes were checked by Elf::parse");
                    let dst = phys_ptr::<u8>(pa + (file_lo - va));
                    unsafe { core::ptr::copy_nonoverlapping(src.as_ptr(), dst, src.len()) };
                }
            }
            if exec {
                crate::arch::publish_code(phys_to_virt(pa), PAGE_SIZE);
            }
            b.map_page(va, pa, write, exec);
            va += PAGE_SIZE;
        }
    }

    let bootinfo_pa = b.alloc(PAGE_SIZE);
    b.map_page(bootinfo_va, bootinfo_pa, false, false);
    let ipc_pa = b.alloc(PAGE_SIZE);
    b.map_page(ipc_va, ipc_pa, true, false);
    for i in 0..STACK_PAGES {
        let pa = b.alloc(PAGE_SIZE);
        b.map_page(stack_bottom + i * PAGE_SIZE, pa, true, false);
    }
    if let Some(tree) = fdt {
        let bytes = align_up(fdt_len, PAGE_SIZE);
        let pa = frames::alloc(bytes, PAGE_SIZE).expect("out of memory for the device tree copy");
        let dst = unsafe { core::slice::from_raw_parts_mut(phys_ptr::<u8>(pa), bytes) };
        tree.pack_into(dst).expect("device tree copy");
        for off in (0..bytes).step_by(PAGE_SIZE) {
            b.map_page(fdt_va + off, pa + off, false, false);
        }
    }
    let extra_bytes = align_up(extra_len, PAGE_SIZE);
    let extra_pa = frames::alloc(extra_bytes, PAGE_SIZE).expect("out of memory for the boot records");
    for off in (0..extra_bytes).step_by(PAGE_SIZE) {
        b.map_page(extra_va + off, extra_pa + off, false, false);
    }
    let image_end = b.next_slot;
    let initrd_untyped_start = b.next_slot;
    initrd.untypeds().for_each(|ut| {
        b.push(ut);
    });
    records.initrd_memory = extra::InitrdMemory {
        untyped_start: initrd_untyped_start as u64,
        untyped_end: b.next_slot as u64,
        ..initrd.memory()
    };
    let initrd_frames_start = b.next_slot;
    let mut off = 0;
    for (i, ut) in initrd.untypeds().enumerate() {
        let parent = b.slot(initrd_untyped_start + i);
        for _ in (0..1usize << ut.untyped_bits()).step_by(LARGE_PAGE) {
            b.map_child_frame(initrd_va + off, initrd.pa + off, parent);
            off += LARGE_PAGE;
        }
    }
    records.initrd = extra::Initrd {
        vaddr: initrd_va as u64,
        size: initrd.len as u64,
        frames_start: initrd_frames_start as u64,
        frames_end: b.next_slot as u64,
        frame_bits: LARGE_PAGE_BITS as u64,
    };
    records.write(unsafe { core::slice::from_raw_parts_mut(phys_ptr::<u8>(extra_pa), extra_bytes) });
    cte::insert_original(
        Cap::frame(bootinfo_pa, FrameSize::Small, Rights::RW, false),
        b.slot(SLOT_BOOTINFO_FRAME),
    );
    cte::insert_original(
        Cap::frame(ipc_pa, FrameSize::Small, Rights::RW, false),
        b.slot(SLOT_IPC_BUFFER),
    );

    let tcb_pa = b.alloc(PAGE_SIZE);
    let tcb = obj::<Tcb>(tcb_pa);
    tcb.init();
    tcb.set_name("root");
    tcb.priority = sched::PRIORITIES - 1;
    tcb.mcp = sched::PRIORITIES - 1;
    cte::insert_original(Cap::tcb(tcb_pa), b.slot(SLOT_TCB));
    cte::insert(cnode, b.slot(SLOT_CNODE), &mut tcb.cspace);
    cte::insert(
        unsafe { (*b.slot(SLOT_VSPACE)).cap },
        b.slot(SLOT_VSPACE),
        &mut tcb.vspace,
    );
    cte::insert(
        unsafe { (*b.slot(SLOT_IPC_BUFFER)).cap },
        b.slot(SLOT_IPC_BUFFER),
        &mut tcb.ipc_frame,
    );
    tcb.ipc_buffer = ipc_va;
    let sc_pa = b.alloc(1 << SCHED_CONTEXT_BITS);
    let sc = obj::<SchedContext>(sc_pa);
    sc.init();
    let slice = crate::time::from_us(sched::TIME_SLICE_US);
    sc.configure(slice, slice, 1, 0, 0, 0);
    cte::insert_original(Cap::sched_context(sc_pa), b.slot(SLOT_SCHED_CONTEXT));
    sched_context::bind_tcb(sc, tcb);
    tcb.ctx.init_user(elf.entry, stack_top, bootinfo_va);

    let info = unsafe { &mut *phys_ptr::<BootInfo>(bootinfo_pa) };
    info.magic = BOOTINFO_MAGIC;
    info.abi_version = microhx_abi::VERSION;
    info.node_id = 0;
    info.num_nodes = crate::smp::count();
    info.ipc_buffer = ipc_va;
    info.cnode_bits = ROOT_CNODE_BITS;
    info.max_priority = sched::PRIORITIES - 1;
    info.acpi_rsdp = params.acpi_rsdp.unwrap_or(0);
    info.fdt = if fdt.is_some() { fdt_va } else { 0 };
    info.fdt_size = fdt_len;
    info.user_top = crate::arch::layout::user_top();
    info.domains = crate::domain::DOMAINS;
    info.vector_bytes = crate::arch::fpu::vector_bytes();
    info.clusters = crate::cluster::count();
    info.counter_frequency = crate::time::frequency() as usize;
    info.extra = extra_va;
    info.extra_size = extra_len;
    info.platform_control = platform_control;
    info.debug_control = debug_control;
    for (c, slot) in info.cpu_cluster.iter_mut().enumerate().take(crate::smp::count()) {
        *slot = crate::cluster::of_cpu(c) as u8;
    }
    info.sched_control = SlotRegion {
        start: control_start,
        end: control_end,
    };
    info.user_image_paging = SlotRegion {
        start: paging_start,
        end: frames_start,
    };
    info.user_image_frames = SlotRegion {
        start: frames_start,
        end: image_end,
    };

    let untyped_start = b.next_slot;
    let mut count = 0;
    let free = frames::take_all();
    let mut devices = crate::boot::RegionSet::new();
    devices.add(crate::boot::Region::new(0, crate::arch::phys_limit()));
    params.ram.iter().for_each(|r| devices.remove(*r));
    crate::mem::kspace::device_regions().for_each(|r| devices.remove(r));
    crate::arch::KERNEL_ONLY
        .iter()
        .for_each(|&(s, e)| devices.remove(crate::boot::Region::new(s, e)));
    let mut pieces = [(crate::boot::Region::new(0, 0), 0usize); 2 * crate::cluster::MAX_CLUSTERS + 128];
    let mut npieces = 0;
    crate::cluster::partition(&free, |r, c| {
        if npieces < pieces.len() {
            pieces[npieces] = (r, c);
            npieces += 1;
        }
    });
    let ram = pieces[..npieces].iter().map(|&(r, c)| (r, false, MIN_UNTYPED_BITS, c));
    let dev = devices.iter().map(|r| (r.align_inward(PAGE_SIZE), true, 12, 0));
    'outer: for (r, device, min_bits, cluster) in ram.chain(dev) {
        let mut base = align_up(r.start, 1 << min_bits);
        while base < r.end {
            let remaining = r.end - base;
            if remaining < 1 << min_bits {
                break;
            }
            let align_bits = if base == 0 {
                MAX_UNTYPED_BITS
            } else {
                base.trailing_zeros() as usize
            };
            let size_bits = (usize::BITS as usize - 1 - remaining.leading_zeros() as usize)
                .min(align_bits)
                .min(MAX_UNTYPED_BITS);
            if count == MAX_UNTYPEDS || b.next_slot >= 1 << ROOT_CNODE_BITS {
                break 'outer;
            }
            let mut ut = Cap::untyped(base, size_bits, device);
            if !device {
                ut.set_untyped_free(1 << size_bits);
            }
            b.push(ut);
            info.untyped_list[count] = UntypedDesc {
                paddr: base,
                size_bits: size_bits as u8,
                is_device: device as u8,
                cluster: cluster as u8,
                padding: [0; 5],
            };
            count += 1;
            base += 1 << size_bits;
        }
    }
    info.untyped = SlotRegion {
        start: untyped_start,
        end: untyped_start + count,
    };
    info.empty = SlotRegion {
        start: b.next_slot,
        end: 1 << ROOT_CNODE_BITS,
    };

    let list = &info.untyped_list[..count];
    let total: usize = list
        .iter()
        .filter(|u| u.is_device == 0)
        .map(|u| 1usize << u.size_bits)
        .sum();
    let device_count = list.iter().filter(|u| u.is_device != 0).count();
    crate::kprintln!(
        "root task: entry {:#x}, {} image pages, {} untyped caps ({} MiB RAM, {} device)",
        elf.entry,
        image_end - frames_start,
        count,
        total >> 20,
        device_count
    );
    sched::make_runnable(tcb);
}
