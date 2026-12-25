use alloc::string::String;
use alloc::vec::Vec;
use core::ops::Range;

use hxabi::start::{self, FillError, Inheritance, LaunchWriter, StartInfo};
use hxrt::ipc::Endpoint;
use hxrt::space::{self, LARGE_PAGE_SIZE, PAGE_SIZE};
use hxrt::sys::abi::bootinfo::MAX_CPUS;
use hxrt::sys::abi::object::{CLUSTER_CPUS, SLOT_BITS, vm};
use hxrt::sys::abi::{CPtr, Error, ObjectType, Rights, SlotRegion};
use hxrt::sys::invoke::{
    SlotRange, asid_pool_assign, cnode_copy, cnode_copy_range, cnode_delete, cnode_map_frames, cnode_mint,
    cnode_mutate, page_table_map, sched_control_configure_on, tcb_configure, tcb_set_sched_params, tcb_set_tls_base,
    tcb_write_registers,
};

use crate::loader::{Access, LoadError};
use crate::prepared::Prepared;

const CPTR_DEPTH: usize = usize::BITS as usize;
const WORD: usize = size_of::<usize>();
const CNODE_BITS: usize = 12;
const GUARD: usize = CPTR_DEPTH - CNODE_BITS;
pub(crate) const SLOT_RUN: usize = 32;
const STACK_PAGES: usize = start::MAIN_STACK_PAGES;
const IPC_BUFFER_PAGE: usize = 3;
const STACK_PAGE: usize = IPC_BUFFER_PAGE + start::MAIN_STACK_ABOVE_IPC_BUFFER / PAGE_SIZE;
const TABLE_ALLOWANCE: usize = 16;
const OBJECT_ALLOWANCE: usize = 4 * PAGE_SIZE;
const SLICE_US: usize = 10_000;
const LONGEST_PERIOD_US: usize = 100_000;
const IMAGE_SHARE: usize = 4;
pub const SERVER_MEMORY_BITS: u8 = 24;
pub const GROWING_MEMORY_BITS: u8 = 21;

pub trait Memory {
    type Block: Copy;

    fn alloc(&mut self, bits: u8) -> Result<Self::Block, Error>;
    fn cap(&self, block: Self::Block) -> CPtr;
    fn release(&mut self, block: Self::Block) -> Result<(), Error>;
}

#[derive(Clone, Copy)]
pub struct NameGrant<'a> {
    pub name: &'a str,
    pub cap: CPtr,
    pub rights: Rights,
    pub badge: Option<usize>,
}

fn place(cspace: CPtr, dest: CPtr, src: CPtr, rights: Rights) -> Result<(), Error> {
    cnode_copy(cspace, dest, CPTR_DEPTH, space::cnode(), src, CPTR_DEPTH, rights)
}

fn place_badged(cspace: CPtr, dest: CPtr, ep: CPtr, rights: Rights, badge: usize) -> Result<(), Error> {
    cnode_mint(cspace, dest, CPTR_DEPTH, space::cnode(), ep, CPTR_DEPTH, rights, badge)
}

fn place_name(cspace: CPtr, dest: CPtr, grant: &NameGrant) -> Result<(), Error> {
    match grant.badge {
        Some(badge) => place_badged(cspace, dest, grant.cap, grant.rights, badge),
        None => place(cspace, dest, grant.cap, grant.rights),
    }
}

mod slot {
    use hxrt::sys::abi::CPtr;

    pub const TCB: CPtr = 1;
    pub const CNODE: CPtr = 2;
    pub const VSPACE: CPtr = 3;
    pub const SCHED_CONTEXT: CPtr = 4;
    pub const EXIT: CPtr = 5;
    pub const PARENT: CPtr = 6;
    pub const SCHED_CONTROL: CPtr = 16;
    pub const UNTYPED: CPtr = 32;
    pub const NAMES: CPtr = 64;
    pub const FIRST_FREE: CPtr = 80;
}

const _: () = assert!(slot::SCHED_CONTROL + MAX_CPUS <= slot::UNTYPED);
const _: () = assert!(slot::UNTYPED + start::MAX_UNTYPED <= slot::NAMES);
const _: () = assert!(slot::NAMES + start::MAX_NAMES <= slot::FIRST_FREE);
const _: () = assert!(slot::FIRST_FREE < 1 << CNODE_BITS);

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SpawnError {
    Load(LoadError),
    Quota,
    Fill(FillError),
    Kernel(Error),
}

impl From<LoadError> for SpawnError {
    fn from(e: LoadError) -> Self {
        Self::Load(e)
    }
}

impl From<Error> for SpawnError {
    fn from(e: Error) -> Self {
        Self::Kernel(e)
    }
}

impl From<FillError> for SpawnError {
    fn from(e: FillError) -> Self {
        Self::Fill(e)
    }
}

pub struct Child<B> {
    pub id: usize,
    pub name: String,
    pub limit: usize,
    pub used: usize,
    pub slide: usize,
    pub names: Vec<String>,
    blocks: Vec<B>,
    lent: Vec<(u64, B, usize)>,
    slots: Vec<CPtr>,
    shared: Vec<CPtr>,
    thread: CPtr,
    sched: CPtr,
    cspace: CPtr,
    vspace: CPtr,
    base: usize,
    layout: Layout,
}

impl<B: Copy> Child<B> {
    pub fn cspace(&self) -> CPtr {
        self.cspace
    }

    pub fn vspace(&self) -> CPtr {
        self.vspace
    }

    pub fn renew_names(&self, services: &[NameGrant], granted: &[NameGrant]) -> Result<(), Error> {
        let renewable = |name: &str| services.iter().any(|s| s.name == name);
        for (i, name) in self.names.iter().enumerate().filter(|(_, name)| renewable(name)) {
            cnode_delete(self.cspace, slot::NAMES + i, CPTR_DEPTH)?;
            if let Some(grant) = granted.iter().find(|g| g.name == name) {
                place_name(self.cspace, slot::NAMES + i, grant)?;
            }
        }
        Ok(())
    }

    pub fn main_thread(&self) -> CPtr {
        self.thread
    }

    pub fn cpu_time_us(&self) -> u64 {
        hxrt::sys::invoke::sched_context_total(self.sched).map_or(0, |us| us as u64)
    }

    pub fn grant(&mut self, block: B, bytes: usize) {
        self.blocks.push(block);
        self.used += bytes;
    }

    pub fn lend(&mut self, id: u64, block: B, bytes: usize) -> Result<(), Error> {
        if self.lent.iter().any(|&(lent, _, _)| lent == id) {
            return Err(Error::InvalidArgument);
        }
        self.lent.try_reserve(1).map_err(|_| Error::NotEnoughMemory)?;
        self.lent.push((id, block, bytes));
        self.used += bytes;
        Ok(())
    }

    pub fn take_lent(&mut self, id: u64) -> Option<B> {
        let at = self.lent.iter().position(|&(lent, _, _)| lent == id)?;
        let (_, block, bytes) = self.lent.swap_remove(at);
        self.used -= bytes;
        Some(block)
    }

    pub fn adopt(&mut self, prepared: Prepared<B>) {
        let (blocks, frames) = prepared.into_owned();
        self.blocks.extend(blocks);
        self.slots.extend(frames);
    }

    pub fn teardown<M: Memory<Block = B>>(self, memory: &mut M) -> Result<(), Error> {
        let mut result = Ok(());
        let lent = self.lent.into_iter().map(|(_, block, _)| block);
        for b in self.blocks.into_iter().chain(lent) {
            if let Err(e) = memory.release(b) {
                result = Err(e);
            }
        }
        if let Err(e) = space::destroy_all(&self.shared) {
            result = Err(e);
        }
        if result.is_ok() {
            self.slots.into_iter().for_each(space::free_slot);
        }
        result
    }
}

pub struct Parent {
    pub supervisor: Endpoint,
    pub service: Endpoint,
    pub counter_frequency: usize,
    pub user_top: usize,
    pub asid_pool: CPtr,
}

#[derive(Clone, Copy)]
struct Layout {
    start: usize,
    ipc_buffer: usize,
    stack_bottom: usize,
    stack_top: usize,
    spill: usize,
}

impl Layout {
    const PAGES: usize = STACK_PAGE + STACK_PAGES;

    fn placed(image_end: usize, user_top: usize, spill_pages: usize) -> Result<Self, LoadError> {
        let low = image_end
            .checked_next_multiple_of(LARGE_PAGE_SIZE)
            .ok_or(LoadError::Layout)?;
        let room = (user_top / 2)
            .checked_sub(LARGE_PAGE_SIZE + (Self::PAGES + 1 + spill_pages) * PAGE_SIZE)
            .and_then(|top| top.checked_sub(low))
            .ok_or(LoadError::Layout)?;
        let base = low + hxrt::random::below((room / PAGE_SIZE + 1) as u64) as usize * PAGE_SIZE;
        let stack_bottom = base + STACK_PAGE * PAGE_SIZE;
        let stack_top = stack_bottom + STACK_PAGES * PAGE_SIZE;
        Ok(Self {
            start: base + PAGE_SIZE,
            ipc_buffer: base + IPC_BUFFER_PAGE * PAGE_SIZE,
            stack_bottom,
            stack_top,
            spill: stack_top + start::SPILL_ABOVE_STACK,
        })
    }
}

fn relocate(page: &mut [u8], page_start: usize, at: usize, slide: usize) {
    let mut word = [0u8; WORD];
    for (k, b) in word.iter_mut().enumerate() {
        if let Some(i) = (at + k).checked_sub(page_start).filter(|&i| i < PAGE_SIZE) {
            *b = page[i];
        }
    }
    let moved = usize::from_ne_bytes(word).wrapping_add(slide).to_ne_bytes();
    for (k, &b) in moved.iter().enumerate() {
        if let Some(i) = (at + k).checked_sub(page_start).filter(|&i| i < PAGE_SIZE) {
            page[i] = b;
        }
    }
}

fn bits_for(bytes: usize) -> u8 {
    bytes.next_power_of_two().trailing_zeros() as u8
}

fn own_slots(first: CPtr, count: usize) -> SlotRange {
    SlotRange {
        root: space::cnode(),
        first,
        depth: CPTR_DEPTH,
        count,
    }
}

struct Window {
    va: usize,
    bytes: usize,
}

impl Window {
    fn map(frames: &[CPtr]) -> Result<Self, Error> {
        let bytes = frames.len() * PAGE_SIZE;
        let va = space::reserve(bytes)?;
        let window = Self { va, bytes };
        match space::map_frames(frames, va, Rights::RW) {
            Ok(()) => Ok(window),
            Err(e) => {
                space::release(va, bytes);
                Err(e)
            }
        }
    }

    fn bytes(&mut self) -> &mut [u8] {
        unsafe { core::slice::from_raw_parts_mut(self.va as *mut u8, self.bytes) }
    }

    fn unmap(self, frames: &[CPtr]) {
        space::unmap_frames(frames);
        space::release(self.va, self.bytes);
    }
}

struct Builder<'p, M: Memory> {
    pool: &'p mut M,
    child: Child<M::Block>,
    process: CPtr,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Contents {
    Whole,
    WithoutWritable,
}

impl<M: Memory> Builder<'_, M> {
    fn retype(&mut self, ty: ObjectType, bits: usize) -> Result<CPtr, Error> {
        let slot = space::alloc_slot()?;
        match space::retype(self.process, ty, bits, slot) {
            Ok(()) => {
                self.child.slots.push(slot);
                Ok(slot)
            }
            Err(e) => {
                space::free_slot(slot);
                Err(e)
            }
        }
    }

    fn frames(&mut self, count: usize) -> Result<Vec<CPtr>, Error> {
        let mut frames = Vec::with_capacity(count);
        while frames.len() < count {
            let wanted = (count - frames.len()).min(SLOT_RUN);
            let first = space::alloc_slots(wanted)?;
            let run = first..first + wanted;
            if let Err(e) = space::retype_run(self.process, ObjectType::SmallFrame, 0, first, wanted) {
                run.for_each(space::free_slot);
                return Err(e);
            }
            self.child.slots.extend(run.clone());
            frames.extend(run);
        }
        Ok(frames)
    }

    fn share_run(&mut self, frames: &[CPtr]) -> Result<Range<CPtr>, Error> {
        let first = space::alloc_slots(frames.len())?;
        let copies = own_slots(first, frames.len());
        let copied = cnode_copy_range(copies, space::cnode(), frames[0], CPTR_DEPTH, Rights::READ);
        let done = copied.unwrap_or(0);
        self.child.shared.extend(first..first + done);
        (first + done..first + frames.len()).for_each(space::free_slot);
        match done == frames.len() {
            true => Ok(first..first + done),
            false => Err(copied.err().unwrap_or(Error::FailedLookup)),
        }
    }

    fn share(&mut self, frames: &[CPtr]) -> Result<Vec<CPtr>, Error> {
        let mut shared = Vec::with_capacity(frames.len());
        for run in space::runs(frames) {
            for part in frames[run].chunks(SLOT_RUN) {
                shared.extend(self.share_run(part)?);
            }
        }
        Ok(shared)
    }

    fn map_run(&mut self, frames: &[CPtr], va: usize, access: Access) -> Result<(), Error> {
        let rights = if access.write { Rights::RW } else { Rights::READ };
        let attrs = if access.exec { vm::ATTR_EXECUTE } else { 0 };
        let mut done = 0;
        while done < frames.len() {
            let at = va + done * PAGE_SIZE;
            let rest = own_slots(frames[done], frames.len() - done);
            match cnode_map_frames(rest, self.child.vspace, at, rights, attrs) {
                Ok(mapped) => done += mapped,
                Err(Error::FailedLookup) => {
                    let table = self.retype(ObjectType::PageTable, 0)?;
                    page_table_map(table, self.child.vspace, at)?;
                }
                Err(e) => return Err(e),
            }
        }
        Ok(())
    }

    fn map_all(&mut self, frames: &[CPtr], va: usize, access: Access) -> Result<(), Error> {
        space::runs(frames).try_for_each(|run| {
            let at = va + run.start * PAGE_SIZE;
            self.map_run(&frames[run], at, access)
        })
    }

    fn map(&mut self, frame: CPtr, va: usize, access: Access) -> Result<(), Error> {
        self.map_run(&[frame], va, access)
    }

    fn place(&mut self, dest: CPtr, src: CPtr, rights: Rights) -> Result<(), Error> {
        place(self.child.cspace, dest, src, rights)
    }

    fn place_badged(&mut self, dest: CPtr, ep: CPtr, rights: Rights, badge: usize) -> Result<(), Error> {
        place_badged(self.child.cspace, dest, ep, rights, badge)
    }

    fn place_name(&mut self, dest: CPtr, grant: &NameGrant) -> Result<(), Error> {
        place_name(self.child.cspace, dest, grant)
    }

    fn guarded_cspace(&mut self) -> Result<CPtr, Error> {
        let plain = self.retype(ObjectType::CNode, CNODE_BITS)?;
        let guarded = space::alloc_slot()?;
        let root = space::cnode();
        if let Err(e) = cnode_mutate(root, guarded, CPTR_DEPTH, root, plain, CPTR_DEPTH, GUARD) {
            space::free_slot(guarded);
            return Err(e);
        }
        if let Some(s) = self.child.slots.iter_mut().find(|s| **s == plain) {
            *s = guarded;
        }
        space::free_slot(plain);
        Ok(guarded)
    }

    fn load(&mut self, image: &Prepared<M::Block>, contents: Contents) -> Result<(), SpawnError> {
        let base = self.child.base;
        let wanted = |i: &usize| contents == Contents::Whole || !image.pages()[*i].access.write;
        let private: Vec<usize> = (0..image.pages().len())
            .filter(|&i| image.pages()[i].private)
            .filter(wanted)
            .collect();
        let frames = self.frames(private.len())?;
        if !frames.is_empty() {
            let mut window = Window::map(&frames)?;
            let slide = image.slide(base);
            for (w, &i) in private.iter().enumerate() {
                let out = &mut window.bytes()[w * PAGE_SIZE..(w + 1) * PAGE_SIZE];
                out.copy_from_slice(image.page_bytes(i));
                for at in image.relocations_in(i) {
                    relocate(out, i * PAGE_SIZE, at, slide);
                }
            }
            hxrt::cache::sync_instructions(window.bytes().as_ptr() as usize, window.bytes().len());
            window.unmap(&frames);
        }
        let pages = image.pages();
        let same = |a: &usize, b: &usize| {
            *b == *a + 1 && pages[*a].private == pages[*b].private && pages[*a].access == pages[*b].access
        };
        let chosen: Vec<usize> = (0..pages.len()).filter(wanted).collect();
        let mut privates = frames.as_slice();
        for group in chosen.chunk_by(same) {
            let first = group[0];
            let at = base + first * PAGE_SIZE;
            let access = pages[first].access;
            if pages[first].private {
                let (these, rest) = privates.split_at(group.len());
                privates = rest;
                self.map_all(these, at, access)?;
                continue;
            }
            let originals: Vec<CPtr> = group.iter().map(|&i| image.frame(i)).collect();
            let shared = self.share(&originals)?;
            self.map_all(&shared, at, access)?;
        }
        Ok(())
    }

    fn write_start(
        &mut self,
        frame: CPtr,
        fill: impl FnOnce(&mut StartInfo) -> Result<(), SpawnError>,
    ) -> Result<(), SpawnError> {
        let mut window = Window::map(&[frame])?;
        let filled = fill(unsafe { &mut *(window.bytes().as_mut_ptr() as *mut StartInfo) });
        window.unmap(&[frame]);
        filled
    }

    fn abandon(self) {
        let _ = self.child.teardown(self.pool);
    }
}

pub struct Program<'a, B> {
    pub id: usize,
    pub args: &'a [&'a [u8]],
    pub environment: &'a [&'a [u8]],
    pub names: &'a [NameGrant<'a>],
    pub image: &'a Prepared<B>,
    pub quota: usize,
    pub memory_bits: u8,
    pub cpu: usize,
    pub inheritance: Inheritance,
}

struct Launch {
    bytes: Vec<u8>,
    args_len: usize,
}

impl Launch {
    fn of<B>(program: &Program<B>) -> Result<Self, SpawnError> {
        let text: usize = program
            .args
            .iter()
            .chain(program.environment)
            .map(|entry| entry.len() + 1)
            .sum();
        let wanted = text + start::launch_overhead();
        if wanted > start::LAUNCH_BYTES {
            return Err(FillError::ArgsTooLong.into());
        }
        let mut bytes = Vec::new();
        bytes.try_reserve_exact(wanted).map_err(|_| Error::NotEnoughMemory)?;
        bytes.resize(wanted, 0);
        let mut writer = LaunchWriter::new(&mut bytes);
        let args_len = writer.entries(program.args.iter().copied())?;
        writer.entries(program.environment.iter().copied())?;
        let len = writer.finish(program.inheritance, hxrt::cpu::features())?;
        bytes.truncate(len);
        Ok(Self { bytes, args_len })
    }

    fn spill_pages(&self) -> usize {
        match self.bytes.len() <= start::ARGS_BYTES {
            true => 0,
            false => self.bytes.len().div_ceil(PAGE_SIZE),
        }
    }
}

const TITLE_BYTES: usize = 128;

fn title(args: &[&[u8]]) -> String {
    let joined = args.iter().flat_map(|arg| arg.iter().copied().chain(*b" "));
    let bytes: Vec<u8> = joined.take(TITLE_BYTES).collect();
    let mut title = String::from_utf8_lossy(&bytes).into_owned();
    title.truncate(title.trim_end().len());
    title
}

pub fn spawn<M: Memory>(
    pool: &mut M,
    parent: &Parent,
    program: &Program<M::Block>,
) -> Result<Child<M::Block>, SpawnError> {
    let image = program.image;
    let base = image.choose_base(parent.user_top / IMAGE_SHARE)?;
    let launch = Launch::of(program)?;
    let layout = Layout::placed(base + image.bytes(), parent.user_top, launch.spill_pages())?;
    let pages = image.private_pages() + 2 + STACK_PAGES + launch.spill_pages() + TABLE_ALLOWANCE;
    let process_bits = bits_for((1 << (CNODE_BITS + SLOT_BITS)) + pages * PAGE_SIZE + OBJECT_ALLOWANCE);
    let used = (1usize << process_bits) + (1 << program.memory_bits);
    if used > program.quota {
        return Err(SpawnError::Quota);
    }
    let process = pool.alloc(process_bits)?;
    let mut b = Builder {
        child: Child {
            id: program.id,
            name: title(program.args),
            limit: program.quota,
            used,
            slide: program.image.slide(base),
            names: program.names.iter().map(|g| String::from(g.name)).collect(),
            blocks: Vec::from([process]),
            lent: Vec::new(),
            slots: Vec::new(),
            shared: Vec::new(),
            thread: 0,
            sched: 0,
            cspace: 0,
            vspace: 0,
            base,
            layout,
        },
        process: pool.cap(process),
        pool,
    };
    match build(&mut b, parent, program, &launch) {
        Ok(()) => Ok(b.child),
        Err(e) => {
            b.abandon();
            Err(e)
        }
    }
}

const READ_WRITE: Access = Access {
    write: true,
    exec: false,
};

fn create_objects<M: Memory>(b: &mut Builder<M>, parent: &Parent, memory_bits: u8) -> Result<CPtr, SpawnError> {
    b.child.cspace = b.guarded_cspace()?;
    b.child.vspace = b.retype(ObjectType::VSpace, 0)?;
    asid_pool_assign(parent.asid_pool, b.child.vspace)?;
    b.child.thread = b.retype(ObjectType::Tcb, 0)?;
    b.child.sched = b.retype(ObjectType::SchedContext, 0)?;
    let memory = b.pool.alloc(memory_bits)?;
    b.child.blocks.push(memory);
    Ok(b.pool.cap(memory))
}

fn place_capabilities<M: Memory>(
    b: &mut Builder<M>,
    parent: &Parent,
    id: usize,
    memory: CPtr,
    cpus: usize,
) -> Result<(), SpawnError> {
    b.place(slot::TCB, b.child.thread, Rights::ALL)?;
    b.place(slot::CNODE, b.child.cspace, Rights::ALL)?;
    b.place(slot::VSPACE, b.child.vspace, Rights::ALL)?;
    b.place(slot::SCHED_CONTEXT, b.child.sched, Rights::ALL)?;
    b.place_badged(slot::EXIT, parent.supervisor.0, Rights::WRITE, id)?;
    b.place_badged(
        slot::PARENT,
        parent.service.0,
        Rights::WRITE.union(Rights::GRANT).union(Rights::GRANT_REPLY),
        id,
    )?;
    for cpu in 0..cpus {
        let control = space::sched_control(cpu).ok_or(Error::RangeError)?;
        b.place_badged(slot::SCHED_CONTROL + cpu, control, Rights::ALL, LONGEST_PERIOD_US)?;
    }
    b.place(slot::UNTYPED, memory, Rights::ALL)?;
    Ok(())
}

fn configure<B: Copy>(child: &Child<B>, cpu: usize, cpus: usize, ipc_frame: CPtr) -> Result<(), SpawnError> {
    let priority = space::priority().saturating_sub(1);
    let control = space::sched_control(cpu % cpus.max(1)).ok_or(Error::RangeError)?;
    let buffer = child.layout.ipc_buffer;
    tcb_configure(child.thread, slot::EXIT, child.cspace, child.vspace, buffer, ipc_frame)?;
    sched_control_configure_on(control, child.sched, SLICE_US, SLICE_US, 0, 0, CLUSTER_CPUS)?;
    tcb_set_sched_params(child.thread, priority, priority, child.sched)?;
    Ok(())
}

fn place_spill<M: Memory>(b: &mut Builder<M>, launch: &Launch) -> Result<(), SpawnError> {
    let frames = b.frames(launch.spill_pages())?;
    if frames.is_empty() {
        return Ok(());
    }
    let mut window = Window::map(&frames)?;
    window.bytes()[..launch.bytes.len()].copy_from_slice(&launch.bytes);
    window.unmap(&frames);
    b.map_all(&frames, b.child.layout.spill, Access::default())?;
    Ok(())
}

fn build<M: Memory>(
    b: &mut Builder<M>,
    parent: &Parent,
    program: &Program<M::Block>,
    launch: &Launch,
) -> Result<(), SpawnError> {
    let layout = b.child.layout;
    let memory = create_objects(b, parent, program.memory_bits)?;
    b.load(program.image, Contents::Whole)?;
    let start_frame = b.retype(ObjectType::SmallFrame, 0)?;
    let ipc_frame = b.retype(ObjectType::SmallFrame, 0)?;
    let stack = b.frames(STACK_PAGES)?;
    b.map(ipc_frame, layout.ipc_buffer, READ_WRITE)?;
    b.map_all(&stack, layout.stack_bottom, READ_WRITE)?;

    let cpus = space::cpus().min(MAX_CPUS);
    place_capabilities(b, parent, program.id, memory, cpus)?;
    for (i, grant) in program.names.iter().enumerate() {
        b.place_name(slot::NAMES + i, grant)?;
    }

    place_spill(b, launch)?;
    b.write_start(start_frame, |si| {
        si.magic = start::MAGIC;
        si.version = start::VERSION;
        si.ipc_buffer = layout.ipc_buffer;
        si.user_top = parent.user_top;
        si.counter_frequency = parent.counter_frequency;
        si.tcb = slot::TCB;
        si.cnode = slot::CNODE;
        si.cnode_bits = CNODE_BITS;
        si.vspace = slot::VSPACE;
        si.sched_context = slot::SCHED_CONTEXT;
        si.exit = slot::EXIT;
        si.parent = slot::PARENT;
        si.priority = space::priority().saturating_sub(1);
        si.empty = SlotRegion {
            start: slot::FIRST_FREE,
            end: 1 << CNODE_BITS,
        };
        si.untyped = SlotRegion {
            start: slot::UNTYPED,
            end: slot::UNTYPED + 1,
        };
        si.untyped_bits[0] = program.memory_bits;
        si.sched_control = SlotRegion {
            start: slot::SCHED_CONTROL,
            end: slot::SCHED_CONTROL + cpus,
        };
        hxrt::random::fill(&mut si.seed);
        match launch.spill_pages() {
            0 => si.set_launch(&launch.bytes, launch.args_len)?,
            _ => si.set_spill(layout.spill, launch.bytes.len(), launch.args_len),
        }
        si.set_names(
            program
                .names
                .iter()
                .enumerate()
                .map(|(i, g)| (g.name.as_bytes(), slot::NAMES + i)),
        )?;
        Ok(())
    })?;
    b.map(start_frame, layout.start, Access::default())?;

    configure(&b.child, program.cpu, cpus, ipc_frame)?;
    let registers = [program.image.entry(b.child.base), layout.stack_top, layout.start];
    tcb_write_registers(b.child.thread, true, &registers)?;
    Ok(())
}

pub struct Twin<'a, B> {
    pub id: usize,
    pub of: &'a Child<B>,
    pub image: &'a Prepared<B>,
    pub grants: &'a [NameGrant<'a>],
    pub cpu: usize,
}

pub fn prepare_twin<M: Memory>(
    pool: &mut M,
    parent: &Parent,
    twin: &Twin<M::Block>,
) -> Result<Child<M::Block>, SpawnError> {
    let pages = twin.image.private_pages() + 1 + TABLE_ALLOWANCE;
    let process_bits = bits_for((1 << (CNODE_BITS + SLOT_BITS)) + pages * PAGE_SIZE + OBJECT_ALLOWANCE);
    let used = (1usize << process_bits) + (1 << GROWING_MEMORY_BITS);
    if used > twin.of.limit {
        return Err(SpawnError::Quota);
    }
    let process = pool.alloc(process_bits)?;
    let mut b = Builder {
        child: Child {
            id: twin.id,
            name: twin.of.name.clone(),
            limit: twin.of.limit,
            used,
            slide: twin.of.slide,
            names: twin.of.names.clone(),
            blocks: Vec::from([process]),
            lent: Vec::new(),
            slots: Vec::new(),
            shared: Vec::new(),
            thread: 0,
            sched: 0,
            cspace: 0,
            vspace: 0,
            base: twin.of.base,
            layout: twin.of.layout,
        },
        process: pool.cap(process),
        pool,
    };
    match build_twin(&mut b, parent, twin) {
        Ok(()) => Ok(b.child),
        Err(e) => {
            b.abandon();
            Err(e)
        }
    }
}

fn build_twin<M: Memory>(b: &mut Builder<M>, parent: &Parent, twin: &Twin<M::Block>) -> Result<(), SpawnError> {
    let memory = create_objects(b, parent, GROWING_MEMORY_BITS)?;
    b.load(twin.image, Contents::WithoutWritable)?;
    let ipc_frame = b.retype(ObjectType::SmallFrame, 0)?;
    b.map(ipc_frame, b.child.layout.ipc_buffer, READ_WRITE)?;
    let cpus = space::cpus().min(MAX_CPUS);
    place_capabilities(b, parent, twin.id, memory, cpus)?;
    for (i, name) in twin.of.names.iter().enumerate() {
        if let Some(grant) = twin.grants.iter().find(|g| g.name == name) {
            b.place_name(slot::NAMES + i, grant)?;
        }
    }
    configure(&b.child, twin.cpu, cpus, ipc_frame)
}

pub struct Resume {
    pub entry: usize,
    pub stack: usize,
    pub argument: usize,
    pub thread_pointer: usize,
}

impl<B: Copy> Child<B> {
    pub fn resume(&self, at: &Resume) -> Result<(), Error> {
        tcb_set_tls_base(self.thread, at.thread_pointer)?;
        tcb_write_registers(self.thread, true, &[at.entry, at.stack, at.argument])
    }
}
