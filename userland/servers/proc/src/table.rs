use alloc::boxed::Box;
use alloc::collections::BTreeMap;
use alloc::sync::Arc;

use alloc::vec::Vec;
use hxproto::pledge::Promises;
use hxproto::proc::signal::{self, Default, SIGCHLD, SIGCONT, SIGHUP, SIGSTOP};

use hxproto::proc::{
    CONTINUED, ChildReport, Credentials, Error as ProcError, Exit, FILES, Inherited, KEEP_ID, KILLED, KINDEST,
    LAUNCH_BYTES, LEAST_KIND, MAX_FILES, MAX_GROUPS, MAX_MEMORY_BITS, MEMORY_LOW, MEMORY_PLENTY, MEMORY_WANTED,
    MIN_MEMORY_BITS, NAME_BYTES, NEW_GROUP, NICE_GROUP, NICE_PROCESS, NICE_USER, ProcessInfo, REPORT_CONTINUED,
    REPORT_ENDED, REPORT_STOPPED, RUNNING_AGAIN, ReceivedSignal, SELF, SIGNALED, STATE_RUNNING, STATE_STOPPED,
    STATE_ZOMBIE, STOPPED, USER_PROCESSES,
};
use hxproto::{Bytes, Cap, vfs};
use hxrt::hxabi::start::{Inheritance, Limits};
use hxrt::ipc::{Msg, Notification};
use hxrt::space;
use hxrt::sys::abi::{CPtr, Error, Rights};
use hxrt::sys::invoke::tcb_set_held;
use hxspawn::{NameGrant, Twin};

use crate::blocks::{Block, Blocks};
use crate::command::Command;
use crate::image::Files;
use crate::images::{ImageId, Images};
use crate::pending::{Origin, Pending};
use crate::watchers::ExitWatchers;

pub const PID_BADGE: usize = 1 << 40;
pub const SESSION_BADGE: usize = 1 << 41;
pub const ORPHAN: usize = 0;
const EPOCH_SHIFT: u32 = SESSION_BADGE.trailing_zeros() + 1;
const LAST_EPOCH: u32 = (usize::MAX >> EPOCH_SHIFT) as u32;

pub struct Child {
    pub process: hxspawn::Child<Block>,
    pub image: ImageId,
}

impl Child {
    fn main_thread(&self) -> CPtr {
        self.process.main_thread()
    }
}

pub fn badge_of(pid: u64) -> usize {
    PID_BADGE | pid as usize
}

pub fn pid_of(badge: usize) -> Option<u64> {
    (badge & PID_BADGE != 0 && badge & SESSION_BADGE == 0).then_some((badge & !PID_BADGE) as u64)
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Epoch(u32);

impl Epoch {
    pub const FIRST: Self = Self(0);

    fn next(self) -> Option<Self> {
        (self.0 < LAST_EPOCH).then_some(Self(self.0 + 1))
    }
}

fn is_boot_task(badge: usize) -> bool {
    badge & (PID_BADGE | SESSION_BADGE) == 0
}

pub fn credential_of(pid: u64, epoch: Epoch) -> usize {
    badge_of(pid) | (epoch.0 as usize) << EPOCH_SHIFT
}

fn split_epoch(badge: usize) -> (usize, Epoch) {
    let known = badge & ((1 << EPOCH_SHIFT) - 1);
    (known, Epoch((badge >> EPOCH_SHIFT) as u32))
}

pub fn session_of_badge(badge: usize) -> Option<u64> {
    (badge & SESSION_BADGE != 0 && badge & PID_BADGE == 0).then_some((badge & !SESSION_BADGE) as u64)
}

pub enum Life {
    Running(Box<Child>),
    Zombie(Exit),
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Membership {
    pub group: u64,
    pub session: u64,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Wanted {
    Any,
    Pid(u64),
    Group(u64),
}

impl Wanted {
    fn matches(self, pid: u64, process: &Process) -> bool {
        match self {
            Self::Any => true,
            Self::Pid(p) => p == pid,
            Self::Group(g) => process.membership.group == g,
        }
    }
}

#[derive(Clone, Copy)]
pub enum Kin {
    Forked(u64),
    Started(usize),
}

pub struct FileSession {
    token: Notification,
    anchor: vfs::Client,
}

impl FileSession {
    pub fn close(self) {
        let _ = self.anchor.release();
        let _ = space::revoke_and_destroy(self.token.0);
    }
}

struct Embryo {
    pid: u64,
    child: Child,
    credentials: Credentials,
    pledge: Pledge,
    files: Option<FileSession>,
    root: Option<CPtr>,
}

pub struct Nursery {
    pub pid: u64,
    pub cspace: CPtr,
    pub vspace: CPtr,
    pub root: Option<CPtr>,
}

pub struct Midwife<'a> {
    pub parent: &'a hxspawn::Parent,
    pub names: &'a dyn Fn(u64, &Credentials, Promises) -> Vec<NameGrant<'static>>,
    pub files_rights: Rights,
}

#[derive(Clone, Copy)]
pub struct Pledge {
    pub own: Promises,
    pub programs: Promises,
}

impl Pledge {
    pub const UNLIMITED: Self = Self {
        own: Promises::ALL,
        programs: Promises::ALL,
    };

    pub const fn for_program(self) -> Self {
        Self {
            own: self.programs,
            programs: self.programs,
        }
    }
}

pub struct Started {
    pub epoch: Epoch,
    pub membership: Membership,
    pub credentials: Credentials,
    pub pledge: Pledge,
    pub command: Arc<Command>,
    pub files: Option<FileSession>,
    pub given: Vec<Given>,
}

pub struct Given {
    pub file: Inherited,
    pub handle: CPtr,
}

pub fn discard_given(given: Vec<Given>) {
    for g in given {
        let _ = space::destroy(g.handle);
    }
}

pub struct Process {
    pub owner: usize,
    epoch: Epoch,
    pub life: Life,
    pub membership: Membership,
    pub credentials: Credentials,
    pub pledge: Pledge,
    pub command: Arc<Command>,
    niceness: i32,
    niceness_is_news: bool,
    files: Option<FileSession>,
    signals: Option<CPtr>,
    pending: Pending,
    stopped: bool,
    change: Option<Change>,
    given: Vec<Given>,
    handed: Option<CPtr>,
    quiet_stops: bool,
    expects_signals: bool,
    discards_children: bool,
    spent_us: u64,
    children_us: u64,
}

fn restrict(files: &vfs::Client, session: &FileSession, promises: Promises) -> Result<(), ProcError> {
    if !promises.is_limited() {
        return Ok(());
    }
    let anchor = Cap::Slot(session.anchor.endpoint().0);
    files.restrict(anchor, promises.bits()).map_err(|_| ProcError::NoMemory)
}

impl Process {
    fn running(&self) -> bool {
        matches!(self.life, Life::Running(_))
    }

    fn total_us(&self) -> u64 {
        self.spent_us.saturating_add(self.children_us)
    }

    fn drop_given(&mut self) {
        discard_given(core::mem::take(&mut self.given));
        if let Some(handed) = self.handed.take() {
            let _ = space::destroy(handed);
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Change {
    Stopped(u8),
    Continued,
}

impl Change {
    fn reported(self, report: u8) -> bool {
        match self {
            Self::Stopped(_) => report & REPORT_STOPPED != 0,
            Self::Continued => report & REPORT_CONTINUED != 0,
        }
    }

    fn exit(self, pid: u64) -> Exit {
        match self {
            Self::Stopped(number) => Exit {
                pid,
                how: STOPPED,
                code: i64::from(number),
            },
            Self::Continued => Exit {
                pid,
                how: CONTINUED,
                code: 0,
            },
        }
    }
}

fn stops(number: u8) -> bool {
    signal::default_action(number) == Default::Stop
}

fn stopped_by_terminal(number: u8) -> bool {
    stops(number) && number != SIGSTOP
}

fn stop_bits() -> u64 {
    (1..=signal::LAST)
        .filter(|&n| stops(n))
        .map(signal::bit)
        .fold(0, |a, b| a | b)
}

pub struct Table {
    pub memory: Blocks,
    pub images: Images,
    processes: BTreeMap<u64, Process>,
    watchers: BTreeMap<usize, CPtr>,
    signalers: BTreeMap<u64, CPtr>,
    terminals: BTreeMap<u64, u32>,
    exit_watchers: ExitWatchers,
    staging: BTreeMap<usize, Staging>,
    embryos: BTreeMap<u64, Embryo>,
    next_pid: u64,
    init: Option<u64>,
    spawned: usize,
    expected: Option<usize>,
    files: Option<vfs::Client>,
    own_root: Option<vfs::Client>,
}

pub struct OpenProgram(CPtr);

impl OpenProgram {
    pub const fn new(file: CPtr) -> Self {
        Self(file)
    }

    pub const fn file(&self) -> CPtr {
        self.0
    }
}

impl Drop for OpenProgram {
    fn drop(&mut self) {
        let _ = space::destroy(self.0);
    }
}

pub struct Staging {
    pub program: Option<OpenProgram>,
    pub launch: Vec<u8>,
    pub directory: Option<CPtr>,
    pub files: Vec<Given>,
    pub inheritance: Inheritance,
}

impl core::default::Default for Staging {
    fn default() -> Self {
        Self {
            program: None,
            launch: Vec::new(),
            directory: None,
            files: Vec::new(),
            inheritance: Inheritance::DEFAULT,
        }
    }
}

impl Staging {
    pub fn discard_directory(&mut self) {
        if let Some(directory) = self.directory.take() {
            let _ = space::destroy(directory);
        }
    }

    fn discard(&mut self) {
        self.discard_directory();
        discard_given(core::mem::take(&mut self.files));
    }
}

const SUPERUSER_RESERVE: usize = 8 << 20;
const HELD_PER_FREE_BYTE: usize = 7;
const LEAST_FREE: usize = 12 << 20;
const LEAST_FREE_PERCENT: usize = 3;

fn endow(memory: &mut Blocks, child: &mut Child, bits: u8) -> Result<CPtr, ProcError> {
    if !(MIN_MEMORY_BITS..=MAX_MEMORY_BITS).contains(&bits) {
        return Err(ProcError::BadArguments);
    }
    let bytes = 1usize << bits;
    if child.process.used.saturating_add(bytes) > child.process.limit {
        return Err(ProcError::NoMemory);
    }
    let block = hxspawn::Memory::alloc(memory, bits).map_err(|_| ProcError::NoMemory)?;
    child.process.grant(block, bytes);
    Ok(hxspawn::Memory::cap(memory, block))
}

impl Table {
    pub fn new(memory: Blocks, images: Images, expected: Option<usize>, files: Option<vfs::Client>) -> Self {
        Self {
            memory,
            images,
            processes: BTreeMap::new(),
            watchers: BTreeMap::new(),
            signalers: BTreeMap::new(),
            terminals: BTreeMap::new(),
            exit_watchers: ExitWatchers::new(),
            staging: BTreeMap::new(),
            embryos: BTreeMap::new(),
            next_pid: 1,
            init: None,
            spawned: 0,
            expected,
            own_root: files.as_ref().and_then(|f| vfs::attach(f.endpoint()).ok()),
            files,
        }
    }

    pub fn files_for(&self, owner: usize) -> Result<Option<Files<'_>>, ProcError> {
        let Some(service) = self.files.as_ref() else {
            return Ok(None);
        };
        let root = match pid_of(owner) {
            Some(parent) => self
                .processes
                .get(&parent)
                .and_then(|p| p.files.as_ref())
                .map(|s| &s.anchor),
            None => self.own_root.as_ref(),
        };
        root.map(|root| Some(Files { root, service }))
            .ok_or(ProcError::NoAccess)
    }

    pub fn finished(&self) -> bool {
        self.expected.is_some_and(|n| self.spawned >= n) && self.processes.is_empty()
    }

    pub fn set_init(&mut self, pid: u64) {
        self.init = Some(pid);
    }

    fn adopter(&self, departed: u64) -> usize {
        match self.init {
            Some(init) if init != departed && self.processes.contains_key(&init) => badge_of(init),
            _ => ORPHAN,
        }
    }

    pub fn next_pid(&mut self) -> u64 {
        let pid = self.next_pid;
        self.next_pid += 1;
        pid
    }

    pub fn membership_for(&self, pid: u64, owner: usize, group: Option<u64>) -> Result<Membership, ProcError> {
        let inherited = pid_of(owner)
            .and_then(|parent| self.processes.get(&parent))
            .map(|p| p.membership);
        let session = inherited.map_or(pid, |m| m.session);
        let group = match (group, inherited) {
            (None, Some(m)) => m.group,
            (None, None) | (Some(NEW_GROUP), _) => pid,
            (Some(g), _) if self.group_in_session(g, session) => g,
            (Some(_), _) => return Err(ProcError::NotPermitted),
        };
        Ok(Membership { group, session })
    }

    fn group_in_session(&self, group: u64, session: u64) -> bool {
        self.processes
            .values()
            .any(|p| p.membership.group == group && p.membership.session == session)
    }

    pub fn members(&self, group: u64) -> Vec<(u64, Membership)> {
        self.processes
            .iter()
            .filter(|(_, p)| p.membership.group == group && matches!(p.life, Life::Running(_)))
            .map(|(&pid, p)| (pid, p.membership))
            .collect()
    }

    pub fn set_group(&mut self, caller: u64, target: u64, group: u64) -> Result<(), ProcError> {
        let own = self.processes.get(&caller).ok_or(ProcError::NotAProcess)?.membership;
        let process = self.processes.get(&target).ok_or(ProcError::NoChild)?;
        if target != caller && process.owner != badge_of(caller) {
            return Err(ProcError::NoChild);
        }
        let membership = process.membership;
        let group = if group == NEW_GROUP { target } else { group };
        let leader = membership.session == target;
        let joinable = group == target || self.group_in_session(group, own.session);
        if membership.session != own.session || leader || !joinable {
            return Err(ProcError::NotPermitted);
        }
        let anchored = self.anchored_groups_near(target);
        if let Some(p) = self.processes.get_mut(&target) {
            p.membership.group = group;
        }
        self.hang_up_orphans(anchored);
        Ok(())
    }

    pub fn new_session(&mut self, caller: u64) -> Result<u64, ProcError> {
        if self.processes.values().any(|p| p.membership.group == caller) {
            return Err(ProcError::NotPermitted);
        }
        let anchored = self.anchored_groups_near(caller);
        let process = self.processes.get_mut(&caller).ok_or(ProcError::NotAProcess)?;
        process.membership = Membership {
            group: caller,
            session: caller,
        };
        self.hang_up_orphans(anchored);
        Ok(caller)
    }

    pub fn stage(&mut self, owner: usize, part: &[u8], first: bool) -> Result<(), ProcError> {
        let staged = self.staging.entry(owner).or_default();
        if first {
            staged.launch.clear();
            staged.discard();
            staged.inheritance = Inheritance::DEFAULT;
        }
        if staged.launch.len() + part.len() > LAUNCH_BYTES {
            staged.launch = Vec::new();
            return Err(ProcError::TooLong);
        }
        if staged.launch.try_reserve(part.len()).is_err() {
            staged.launch = Vec::new();
            return Err(ProcError::NoMemory);
        }
        staged.launch.extend_from_slice(part);
        Ok(())
    }

    pub fn stage_inheritance(&mut self, owner: usize, inheritance: Inheritance) {
        self.staging.entry(owner).or_default().inheritance = inheritance;
    }

    pub fn stage_limits(&mut self, owner: usize, limits: Limits) {
        self.staging.entry(owner).or_default().inheritance.limits = limits;
    }

    pub fn stage_directory(&mut self, owner: usize, directory: CPtr) {
        let staged = self.staging.entry(owner).or_default();
        staged.discard_directory();
        staged.directory = Some(directory);
    }

    pub fn stage_program(&mut self, owner: usize, program: OpenProgram) {
        self.staging.entry(owner).or_default().program = Some(program);
    }

    pub fn stage_file(&mut self, owner: usize, given: Given) -> Result<(), ProcError> {
        let staged = self.staging.entry(owner).or_default();
        if let Some(i) = staged.files.iter().position(|g| g.file.fd == given.file.fd) {
            let _ = space::destroy(staged.files.swap_remove(i).handle);
        }
        if staged.files.len() == MAX_FILES || given.file.fd as usize >= MAX_FILES {
            let _ = space::destroy(given.handle);
            return Err(ProcError::BadArguments);
        }
        staged.files.push(given);
        Ok(())
    }

    pub fn take_file(&mut self, pid: u64) -> Result<(CPtr, Inherited), ProcError> {
        let process = self.processes.get_mut(&pid).ok_or(ProcError::NotAProcess)?;
        if let Some(handed) = process.handed.take() {
            let _ = space::destroy(handed);
        }
        let given = process.given.pop().ok_or(ProcError::NotFound)?;
        process.handed = Some(given.handle);
        Ok((given.handle, given.file))
    }

    fn held_by(&self, user: u32) -> usize {
        self.processes
            .values()
            .filter(|p| p.credentials.uid == user)
            .filter_map(|p| match &p.life {
                Life::Running(child) => Some(child.process.used.saturating_sub(child.process.lent_bytes())),
                Life::Zombie(_) => None,
            })
            .sum()
    }

    fn leaves_reserve(&self, credentials: &Credentials, bits: u8) -> Result<(), ProcError> {
        if credentials.privileged() {
            return Ok(());
        }
        let wanted = 1usize.checked_shl(u32::from(bits)).ok_or(ProcError::BadArguments)?;
        let left = self
            .memory
            .free_bytes()
            .checked_sub(SUPERUSER_RESERVE.saturating_add(wanted))
            .ok_or(ProcError::NoMemory)?;
        let held = self.held_by(credentials.uid).saturating_add(wanted);
        match held <= left.saturating_mul(HELD_PER_FREE_BYTE) {
            true => Ok(()),
            false => Err(ProcError::NoMemory),
        }
    }

    pub fn may_start(&self, credentials: &Credentials) -> Result<(), ProcError> {
        if credentials.privileged() {
            return Ok(());
        }
        let same_user = |other: &Credentials| other.uid == credentials.uid;
        let running = self.processes.values().filter(|p| same_user(&p.credentials)).count();
        let unborn = self.embryos.values().filter(|e| same_user(&e.credentials)).count();
        if running + unborn >= USER_PROCESSES {
            return Err(ProcError::TooManyProcesses);
        }
        self.leaves_reserve(credentials, hxspawn::GROWING_MEMORY_BITS)
    }

    pub fn grant_memory(&mut self, pid: u64, bits: u8) -> Result<CPtr, ProcError> {
        self.grant_what_is_free(pid, bits).or_else(|e| match e {
            ProcError::NoMemory => {
                self.images.drop_idle(&mut self.memory);
                self.grant_what_is_free(pid, bits)
            }
            e => Err(e),
        })
    }

    fn grant_what_is_free(&mut self, pid: u64, bits: u8) -> Result<CPtr, ProcError> {
        let process = self.processes.get(&pid).ok_or(ProcError::NotAProcess)?;
        self.leaves_reserve(&process.credentials, bits)?;
        match self.processes.get_mut(&pid).map(|p| &mut p.life) {
            Some(Life::Running(child)) => endow(&mut self.memory, child, bits),
            _ => Err(ProcError::NotAProcess),
        }
    }

    fn free_and_least(&self) -> (usize, usize) {
        let whole = self.memory.system_usage().map_or(0, |usage| usage.limit as usize);
        (
            self.memory.free_bytes(),
            LEAST_FREE.max(whole / 100 * LEAST_FREE_PERCENT),
        )
    }

    fn free_beside_idle_images(&mut self, is_enough: impl Fn(usize, usize) -> bool) -> (usize, usize) {
        let (free, least) = self.free_and_least();
        if is_enough(free, least) {
            return (free, least);
        }
        self.images.drop_idle(&mut self.memory);
        self.free_and_least()
    }

    pub fn memory_state(&mut self) -> u8 {
        let (free, least) = self.free_beside_idle_images(|free, least| free >= least + least / 2);
        match free {
            free if free < least + least / 2 => MEMORY_WANTED,
            free if free < 4 * least => MEMORY_LOW,
            _ => MEMORY_PLENTY,
        }
    }

    pub fn lend_memory(&mut self, pid: u64, bits: u8, id: u64, urgent: bool) -> Result<CPtr, ProcError> {
        if !(MIN_MEMORY_BITS..=MAX_MEMORY_BITS).contains(&bits) {
            return Err(ProcError::BadArguments);
        }
        let bytes = 1usize << bits;
        let (free, least) = self.free_beside_idle_images(|free, least| free >= least + bytes);
        if !urgent && free < least + bytes {
            return Err(ProcError::NoMemory);
        }
        let Some(Life::Running(child)) = self.processes.get_mut(&pid).map(|p| &mut p.life) else {
            return Err(ProcError::NotAProcess);
        };
        if child.process.used.saturating_add(bytes) > child.process.limit {
            return Err(ProcError::NoMemory);
        }
        let block = hxspawn::Memory::alloc(&mut self.memory, bits).map_err(|_| ProcError::NoMemory)?;
        if child.process.lend(id, block, bytes).is_err() {
            let _ = hxspawn::Memory::release(&mut self.memory, block);
            return Err(ProcError::BadArguments);
        }
        Ok(hxspawn::Memory::cap(&self.memory, block))
    }

    pub fn reclaim_memory(&mut self, pid: u64, id: u64) -> Result<(), ProcError> {
        let Some(Life::Running(child)) = self.processes.get_mut(&pid).map(|p| &mut p.life) else {
            return Err(ProcError::NotAProcess);
        };
        let block = child.process.take_lent(id).ok_or(ProcError::NotFound)?;
        hxspawn::Memory::release(&mut self.memory, block).map_err(|_| ProcError::NoMemory)
    }

    pub fn grant_embryo_memory(&mut self, parent: u64, bits: u8) -> Result<CPtr, ProcError> {
        let embryo = self.embryos.get(&parent).ok_or(ProcError::NoChild)?;
        self.leaves_reserve(&embryo.credentials, bits)?;
        let embryo = self.embryos.get_mut(&parent).ok_or(ProcError::NoChild)?;
        endow(&mut self.memory, &mut embryo.child, bits)
    }

    pub fn admit(&self, badge: usize) -> Option<usize> {
        let (known, epoch) = split_epoch(badge);
        match pid_of(known) {
            Some(pid) => self.processes.get(&pid).filter(|p| p.epoch == epoch).map(|_| known),
            None => (epoch == Epoch::FIRST).then_some(known),
        }
    }

    pub fn next_epoch(&self, pid: u64) -> Result<Epoch, ProcError> {
        let process = self.processes.get(&pid).ok_or(ProcError::NotAProcess)?;
        process.epoch.next().ok_or(ProcError::NotPermitted)
    }

    pub fn conceive(&mut self, parent: u64, midwife: &Midwife) -> Result<Nursery, ProcError> {
        self.miscarry(parent);
        let original = self
            .processes
            .get(&parent)
            .filter(|p| p.running())
            .ok_or(ProcError::NotAProcess)?;
        let (credentials, pledge) = (original.credentials, original.pledge);
        self.may_start(&credentials)?;
        let opened = self.open_files(credentials, pledge.own, Kin::Forked(parent))?;
        let pid = self.next_pid();
        let (root, files) = opened.unzip();
        let mut built = self.prepare_twin(parent, (pid, &credentials, pledge.own), root.as_ref(), midwife);
        if matches!(built, Err(ProcError::NoMemory)) {
            self.images.drop_idle(&mut self.memory);
            built = self.prepare_twin(parent, (pid, &credentials, pledge.own), root.as_ref(), midwife);
        }
        let child = match built {
            Ok(child) => child,
            Err(e) => {
                if let Some(root) = root {
                    let _ = root.release();
                }
                files.into_iter().for_each(FileSession::close);
                return Err(e);
            }
        };
        let nursery = Nursery {
            pid,
            cspace: child.process.cspace(),
            vspace: child.process.vspace(),
            root: root.map(|root| root.endpoint().0),
        };
        let embryo = Embryo {
            pid,
            child,
            credentials,
            pledge,
            files,
            root: nursery.root,
        };
        self.embryos.insert(parent, embryo);
        Ok(nursery)
    }

    fn prepare_twin(
        &mut self,
        parent: u64,
        (pid, credentials, promises): (u64, &Credentials, Promises),
        root: Option<&vfs::Client>,
        midwife: &Midwife,
    ) -> Result<Child, ProcError> {
        let Some(Life::Running(original)) = self.processes.get(&parent).map(|p| &p.life) else {
            return Err(ProcError::NotAProcess);
        };
        let files = NameGrant {
            name: FILES,
            cap: midwife.parent.service.0,
            rights: midwife.files_rights,
            badge: Some(badge_of(pid)),
        };
        let root = root.map(|root| NameGrant {
            name: vfs::ROOT_HANDLE,
            cap: root.endpoint().0,
            rights: Rights::ALL,
            badge: None,
        });
        let grants: Vec<NameGrant> = (midwife.names)(pid, credentials, promises)
            .into_iter()
            .chain([files])
            .chain(root)
            .collect();
        let twin = Twin {
            id: badge_of(pid),
            of: &original.process,
            image: self.images.get(original.image).ok_or(ProcError::BadImage)?,
            grants: &grants,
            cpu: pid as usize,
        };
        let process =
            hxspawn::prepare_twin(&mut self.memory, midwife.parent, &twin).map_err(|_| ProcError::NoMemory)?;
        let image = original.image;
        self.images.share(image);
        Ok(Child { process, image })
    }

    pub fn give_birth(&mut self, parent: u64, at: &hxspawn::Resume) -> Result<(), ProcError> {
        let embryo = self.embryos.remove(&parent).ok_or(ProcError::NoChild)?;
        let Some(original) = self.processes.get(&parent) else {
            self.discard_embryo(embryo);
            return Err(ProcError::NotAProcess);
        };
        let membership = original.membership;
        let command = Arc::clone(&original.command);
        let quiet_stops = original.quiet_stops;
        let discards_children = original.discards_children;
        let expects_signals = original.signals.is_some() || original.expects_signals;
        if embryo.child.process.resume(at).is_err() {
            self.discard_embryo(embryo);
            return Err(ProcError::BadArguments);
        }
        if let Some(root) = embryo.root {
            let _ = space::destroy(root);
        }
        let started = Started {
            epoch: Epoch::FIRST,
            membership,
            credentials: embryo.credentials,
            pledge: embryo.pledge,
            command,
            files: embryo.files,
            given: Vec::new(),
        };
        self.insert(embryo.pid, badge_of(parent), embryo.child, started);
        if let Some(child) = self.processes.get_mut(&embryo.pid) {
            child.quiet_stops = quiet_stops;
            child.discards_children = discards_children;
            child.expects_signals = expects_signals;
        }
        Ok(())
    }

    pub fn miscarry(&mut self, parent: u64) {
        if let Some(embryo) = self.embryos.remove(&parent) {
            self.discard_embryo(embryo);
        }
    }

    fn discard_embryo(&mut self, embryo: Embryo) {
        if let Some(root) = embryo.root {
            let _ = space::destroy(root);
        }
        embryo.files.into_iter().for_each(FileSession::close);
        let _ = self.retire(embryo.child);
        if let Some(files) = &self.files {
            let _ = files.reap();
        }
    }

    pub fn report_child_stops(&mut self, pid: u64, report: bool) -> Result<(), ProcError> {
        let process = self.processes.get_mut(&pid).ok_or(ProcError::NotAProcess)?;
        process.quiet_stops = !report;
        Ok(())
    }

    pub fn discard_children(&mut self, pid: u64, discard: bool) -> Result<(), ProcError> {
        let process = self.processes.get_mut(&pid).ok_or(ProcError::NotAProcess)?;
        process.discards_children = discard;
        Ok(())
    }

    fn discarded_by(&self, owner: usize) -> bool {
        pid_of(owner)
            .and_then(|parent| self.processes.get(&parent))
            .is_some_and(|p| p.discards_children)
    }

    pub fn take_staged(&mut self, owner: usize) -> Staging {
        self.staging.remove(&owner).unwrap_or_default()
    }

    pub fn signaler(&mut self, session: u64, mint: impl FnOnce() -> Result<CPtr, Error>) -> Result<CPtr, Error> {
        if let Some(&cap) = self.signalers.get(&session) {
            return Ok(cap);
        }
        let cap = mint()?;
        self.signalers.insert(session, cap);
        Ok(cap)
    }

    pub fn terminal_of(&self, session: u64) -> Option<u32> {
        self.terminals.get(&session).copied()
    }

    pub fn give_terminal(&mut self, session: u64, number: u32) {
        self.terminals.insert(session, number);
    }

    fn forget_sessions(&mut self) {
        let processes = &self.processes;
        self.terminals
            .retain(|session, _| processes.values().any(|p| p.membership.session == *session));
        self.signalers.retain(|&session, &mut cap| {
            let alive = processes.values().any(|p| p.membership.session == session);
            if !alive {
                let _ = space::destroy(cap);
            }
            alive
        });
    }

    pub fn credentials_for(&self, owner: usize) -> Result<Credentials, ProcError> {
        match pid_of(owner) {
            Some(pid) => self.processes.get(&pid).map(|p| p.credentials),
            None => is_boot_task(owner).then_some(Credentials::ROOT),
        }
        .ok_or(ProcError::NotAProcess)
    }

    pub fn open_files(
        &self,
        credentials: Credentials,
        promises: Promises,
        kin: Kin,
    ) -> Result<Option<(vfs::Client, FileSession)>, ProcError> {
        let Some(files) = &self.files else {
            return Ok(None);
        };
        let token = Notification::new().map_err(|_| ProcError::NoMemory)?;
        let opened = vfs::attach_as(files, token, credentials).and_then(|root| match root.dup() {
            Ok(anchor) => Ok((root, anchor)),
            Err(e) => {
                let _ = root.release();
                Err(e)
            }
        });
        match opened {
            Ok((root, anchor)) => {
                let session = FileSession { token, anchor };
                match self
                    .inherit_view(files, &session, kin)
                    .and_then(|()| restrict(files, &session, promises))
                {
                    Ok(()) => Ok(Some((root, session))),
                    Err(e) => {
                        let _ = root.release();
                        session.close();
                        Err(e)
                    }
                }
            }
            Err(_) => {
                let _ = token.destroy();
                Err(ProcError::NoMemory)
            }
        }
    }

    fn inherit_view(&self, files: &vfs::Client, child: &FileSession, kin: Kin) -> Result<(), ProcError> {
        let (parent, forked) = match kin {
            Kin::Forked(parent) => (Some(parent), true),
            Kin::Started(owner) => (pid_of(owner), false),
        };
        let parent = parent.and_then(|pid| self.processes.get(&pid));
        let Some(session) = parent.and_then(|p| p.files.as_ref()) else {
            return Ok(());
        };
        let anchor = |session: &FileSession| Cap::Slot(session.anchor.endpoint().0);
        files
            .inherit_view(anchor(child), anchor(session), forked)
            .map_err(|_| ProcError::NoMemory)
    }

    pub fn visible_command(&self, viewer: usize, pid: u64) -> Result<&Arc<Command>, ProcError> {
        let process = self.processes.get(&pid).ok_or(ProcError::NotAProcess)?;
        let by = self.credentials_for(viewer)?;
        match by.privileged() || by.uid == process.credentials.uid {
            true => Ok(&process.command),
            false => Err(ProcError::NotPermitted),
        }
    }

    pub fn rename(&mut self, pid: u64, line: &[u8]) -> Result<(), ProcError> {
        let process = self.processes.get_mut(&pid).ok_or(ProcError::NotAProcess)?;
        process.command = process.command.renamed(line);
        Ok(())
    }

    pub fn pledge_of(&self, owner: usize) -> Result<Pledge, ProcError> {
        match pid_of(owner) {
            Some(pid) => self.processes.get(&pid).map(|p| p.pledge).ok_or(ProcError::NotAProcess),
            None => Ok(Pledge::UNLIMITED),
        }
    }

    pub fn pledge(&mut self, pid: u64, wanted: Pledge) -> Result<(), ProcError> {
        let process = self.processes.get_mut(&pid).ok_or(ProcError::NotAProcess)?;
        if !process.pledge.own.covers(wanted.own) || !process.pledge.programs.covers(wanted.programs) {
            return Err(ProcError::NotPermitted);
        }
        if let (Some(files), Some(session)) = (&self.files, &process.files) {
            restrict(files, session, wanted.own)?;
        }
        process.pledge = wanted;
        self.miscarry(pid);
        Ok(())
    }

    fn change_credentials(&mut self, pid: u64, change: impl FnOnce(&mut Credentials)) -> Result<(), ProcError> {
        let process = self.processes.get_mut(&pid).ok_or(ProcError::NotAProcess)?;
        let mut updated = process.credentials;
        change(&mut updated);
        if let (Some(files), Some(session)) = (&self.files, &process.files) {
            let anchor = Cap::Slot(session.anchor.endpoint().0);
            files
                .set_credentials(anchor, updated)
                .map_err(|_| ProcError::NoMemory)?;
        }
        process.credentials = updated;
        self.miscarry(pid);
        Ok(())
    }

    pub fn renew_names(&self, pid: u64, services: &[NameGrant], granted: &[NameGrant]) -> Result<(), ProcError> {
        match self.processes.get(&pid).map(|p| &p.life) {
            Some(Life::Running(child)) => child
                .process
                .renew_names(services, granted)
                .map_err(|_| ProcError::NoMemory),
            _ => Err(ProcError::NotAProcess),
        }
    }

    pub fn set_ids(&mut self, pid: u64, users: bool, wanted: [u32; 3]) -> Result<(), ProcError> {
        let c = self.processes.get(&pid).ok_or(ProcError::NotAProcess)?.credentials;
        let current = match users {
            true => [c.uid, c.euid, c.suid],
            false => [c.gid, c.egid, c.sgid],
        };
        let allowed = |id: u32| id == KEEP_ID || c.privileged() || current.contains(&id);
        if !wanted.iter().all(|&id| allowed(id)) {
            return Err(ProcError::NotPermitted);
        }
        let updated: [u32; 3] = core::array::from_fn(|i| if wanted[i] == KEEP_ID { current[i] } else { wanted[i] });
        self.change_credentials(pid, |c| match users {
            true => [c.uid, c.euid, c.suid] = updated,
            false => [c.gid, c.egid, c.sgid] = updated,
        })
    }

    pub fn set_groups(&mut self, pid: u64, groups: &[u32]) -> Result<(), ProcError> {
        let process = self.processes.get(&pid).ok_or(ProcError::NotAProcess)?;
        if !process.credentials.privileged() {
            return Err(ProcError::NotPermitted);
        }
        if groups.len() > MAX_GROUPS || groups.contains(&KEEP_ID) {
            return Err(ProcError::BadArguments);
        }
        self.change_credentials(pid, |c| {
            c.groups = [0; MAX_GROUPS];
            c.groups[..groups.len()].copy_from_slice(groups);
            c.groups_len = groups.len() as u8;
        })
    }

    pub fn insert(&mut self, pid: u64, owner: usize, child: Child, started: Started) {
        let Started {
            epoch,
            membership,
            credentials,
            pledge,
            command,
            files,
            given,
        } = started;
        let niceness = pid_of(owner)
            .and_then(|parent| self.processes.get(&parent))
            .map_or(0, |parent| parent.niceness);
        self.processes.insert(
            pid,
            Process {
                owner,
                epoch,
                membership,
                credentials,
                pledge,
                command,
                niceness,
                niceness_is_news: false,
                files,
                life: Life::Running(Box::new(child)),
                signals: None,
                pending: Pending::new(),
                stopped: false,
                change: None,
                given,
                handed: None,
                quiet_stops: false,
                expects_signals: false,
                discards_children: false,
                spent_us: 0,
                children_us: 0,
            },
        );
        self.spawned += 1;
    }

    pub fn replace(&mut self, pid: u64, child: Child, started: Started, kept: &[CPtr]) -> Result<(), Error> {
        if let Some(session) = &started.files {
            let given = started.given.iter().map(|g| g.handle);
            for handle in kept.iter().copied().chain(given) {
                let _ = session.anchor.claim(Cap::Slot(handle));
            }
        }
        self.miscarry(pid);
        let Some(process) = self.processes.get_mut(&pid) else {
            discard_given(started.given);
            return self.retire(child);
        };
        process.epoch = started.epoch;
        process.drop_given();
        process.given = started.given;
        let Life::Running(old) = core::mem::replace(&mut process.life, Life::Running(Box::new(child))) else {
            return Ok(());
        };
        if let Some(signals) = process.signals.take() {
            let _ = space::destroy(signals);
        }
        if let Some(session) = core::mem::replace(&mut process.files, started.files) {
            session.close();
        }
        process.credentials = started.credentials;
        process.pledge = started.pledge;
        process.command = started.command;
        process.stopped = false;
        process.change = None;
        process.quiet_stops = false;
        process.discards_children = false;
        process.expects_signals = false;
        process.spent_us = process.spent_us.saturating_add(old.process.cpu_time_us());
        let badge = badge_of(pid);
        if let Some(watcher) = self.watchers.remove(&badge) {
            let _ = space::destroy(watcher);
        }
        let torn_down = self.retire(*old);
        if let Some(files) = &self.files {
            let _ = files.reap();
        }
        torn_down
    }

    pub fn retire(&mut self, child: Child) -> Result<(), Error> {
        let torn_down = child.process.teardown(&mut self.memory);
        self.images.release(child.image, &mut self.memory);
        torn_down
    }

    pub fn process_count(&self) -> usize {
        self.processes.len()
    }

    pub fn describe(&self, index: usize) -> Option<ProcessInfo> {
        let (&pid, process) = self.processes.iter().nth(index)?;
        let (state, memory, cpu_us, name) = match &process.life {
            Life::Running(child) => (
                if process.stopped { STATE_STOPPED } else { STATE_RUNNING },
                child.process.used as u64,
                child.process.cpu_time_us(),
                child
                    .process
                    .name
                    .rsplit('/')
                    .next()
                    .unwrap_or("")
                    .trim_start_matches('-'),
            ),
            Life::Zombie(_) => (STATE_ZOMBIE, 0, 0, ""),
        };
        let name = &name.as_bytes()[..name.len().min(NAME_BYTES)];
        Some(ProcessInfo {
            pid,
            parent: pid_of(process.owner).unwrap_or(0),
            group: process.membership.group,
            session: process.membership.session,
            uid: process.credentials.uid,
            gid: process.credentials.gid,
            state,
            memory,
            cpu_us,
            name: Bytes::from_slice(name).unwrap_or_default(),
        })
    }

    pub fn get(&self, pid: u64) -> Option<&Process> {
        self.processes.get(&pid)
    }

    pub fn watch(&mut self, owner: usize, signal: CPtr) {
        if let Some(old) = self.watchers.insert(owner, signal) {
            let _ = space::destroy(old);
        }
    }

    pub fn receive_signals(&mut self, pid: u64, signal: CPtr) -> bool {
        let Some(process) = self.processes.get_mut(&pid) else {
            return false;
        };
        process.expects_signals = false;
        if let Some(old) = process.signals.replace(signal) {
            let _ = space::destroy(old);
        }
        process.niceness_is_news = process.niceness != 0;
        if !process.pending.is_empty() || process.niceness_is_news {
            Notification(signal).signal();
        }
        true
    }

    pub fn take_signals(&mut self, pid: u64) -> u64 {
        self.processes.get_mut(&pid).map_or(0, |p| p.pending.take_all())
    }

    pub fn take_signal(&mut self, pid: u64) -> Option<ReceivedSignal> {
        let process = self.processes.get_mut(&pid)?;
        match process.pending.take() {
            Some(signal) => Some(ReceivedSignal {
                more: signal.more || process.niceness_is_news,
                ..signal
            }),
            None => {
                process.niceness_is_news = false;
                None
            }
        }
    }

    fn in_scope(&self, caller: usize, scope: u8, who: u64) -> Result<Vec<u64>, ProcError> {
        let own = pid_of(caller).and_then(|pid| self.processes.get(&pid).map(|p| (pid, p)));
        let own_id = |of: fn(u64, &Process) -> u64| own.map_or(who, |(pid, p)| of(pid, p));
        let who = match (who, scope) {
            (SELF, NICE_PROCESS) => own_id(|pid, _| pid),
            (SELF, NICE_GROUP) => own_id(|_, p| p.membership.group),
            _ => who,
        };
        let matches = |pid: u64, process: &Process| match scope {
            NICE_PROCESS => pid == who,
            NICE_GROUP => process.membership.group == who,
            _ => u64::from(process.credentials.uid) == who,
        };
        if scope > NICE_USER {
            return Err(ProcError::BadArguments);
        }
        let found: Vec<u64> = self
            .running()
            .filter(|(pid, process)| matches(*pid, process))
            .map(|(pid, _)| pid)
            .collect();
        match found.is_empty() {
            true => Err(ProcError::NoChild),
            false => Ok(found),
        }
    }

    pub fn niceness(&self, caller: usize, scope: u8, who: u64) -> Result<i32, ProcError> {
        let found = self.in_scope(caller, scope, who)?;
        let values = found
            .iter()
            .filter_map(|pid| self.processes.get(pid))
            .map(|p| p.niceness);
        values.min().ok_or(ProcError::NoChild)
    }

    pub fn set_niceness(&mut self, caller: usize, scope: u8, who: u64, value: i32) -> Result<(), ProcError> {
        let by = self.credentials_for(caller)?;
        let value = value.clamp(LEAST_KIND, KINDEST);
        let mut outcome = Ok(());
        for pid in self.in_scope(caller, scope, who)? {
            let Some(process) = self.processes.get_mut(&pid) else {
                continue;
            };
            if !by.privileged() && by.uid != process.credentials.uid {
                outcome = Err(ProcError::NotPermitted);
                continue;
            }
            if !by.privileged() && value < process.niceness {
                outcome = Err(ProcError::NoAccess);
                continue;
            }
            if process.niceness == value {
                continue;
            }
            process.niceness = value;
            process.niceness_is_news = true;
            if let Some(signals) = process.signals {
                Notification(signals).signal();
            }
        }
        outcome
    }

    pub fn running(&self) -> impl Iterator<Item = (u64, &Process)> {
        let processes = self.processes.iter().map(|(&pid, p)| (pid, p));
        processes.filter(|(_, p)| matches!(p.life, Life::Running(_)))
    }

    pub fn deliver(&mut self, pid: u64, number: u8, origin: Origin) -> Result<(), Error> {
        let Some(process) = self.processes.get_mut(&pid) else {
            return Ok(());
        };
        if stops(number) {
            process.pending.discard(signal::bit(SIGCONT));
        }
        if number == SIGCONT {
            process.pending.discard(stop_bits());
        }
        if let Some(target) = process.signals {
            process.pending.add(number, origin);
            Notification(target).signal();
            return Ok(());
        }
        if process.expects_signals {
            process.pending.add(number, origin);
            return Ok(());
        }
        let action = signal::default_action(number);
        if process.stopped && action == Default::Terminate {
            process.pending.add(number, origin);
            return Ok(());
        }
        match action {
            Default::Ignore => Ok(()),
            Default::Stop => {
                let _ = self.hold(pid, number);
                Ok(())
            }
            Default::Continue => {
                self.release(pid);
                Ok(())
            }
            Default::Terminate => self.terminate(pid, number),
        }
    }

    fn hold(&mut self, pid: u64, number: u8) -> Result<(), ProcError> {
        self.check_stop(pid, number)?;
        let Some(Process {
            life: Life::Running(child),
            ..
        }) = self.processes.get(&pid)
        else {
            return Err(ProcError::NotAProcess);
        };
        if self.processes.get(&pid).is_some_and(|p| p.stopped) {
            return Ok(());
        }
        tcb_set_held(child.main_thread(), true).map_err(|_| ProcError::NotAProcess)?;
        self.record_change(pid, Change::Stopped(number));
        Ok(())
    }

    fn release(&mut self, pid: u64) {
        let Some(Process {
            life: Life::Running(child),
            stopped: true,
            ..
        }) = self.processes.get(&pid)
        else {
            return;
        };
        if tcb_set_held(child.main_thread(), false).is_err() {
            return;
        }
        self.record_change(pid, Change::Continued);
        let held = self.processes.get_mut(&pid).map_or(0, |p| p.pending.take_all());
        if let Some(number) = (1..=signal::LAST).find(|&n| held & signal::bit(n) != 0) {
            let _ = self.terminate(pid, number);
        }
    }

    fn check_stop(&self, pid: u64, number: u8) -> Result<(), ProcError> {
        let process = self
            .processes
            .get(&pid)
            .filter(|p| p.running())
            .ok_or(ProcError::NotAProcess)?;
        if !signal::is_valid(number) || !stops(number) {
            return Err(ProcError::BadSignal);
        }
        if stopped_by_terminal(number) && self.orphaned(process.membership.group) {
            return Err(ProcError::NotPermitted);
        }
        Ok(())
    }

    pub fn report_stop(&mut self, pid: u64, number: u8) -> Result<(), ProcError> {
        let stopped = self
            .processes
            .get(&pid)
            .filter(|p| p.running())
            .ok_or(ProcError::NotAProcess)?
            .stopped;
        match number {
            RUNNING_AGAIN if stopped => self.record_change(pid, Change::Continued),
            RUNNING_AGAIN => {}
            n => {
                self.check_stop(pid, n)?;
                self.record_change(pid, Change::Stopped(n));
            }
        }
        Ok(())
    }

    fn record_change(&mut self, pid: u64, change: Change) {
        let Some(process) = self.processes.get_mut(&pid) else {
            return;
        };
        process.stopped = matches!(change, Change::Stopped(_));
        process.change = Some(change);
        let owner = process.owner;
        let origin = Origin::child(change.exit(pid), process.credentials.uid);
        if let Some(&watcher) = self.watchers.get(&owner) {
            Notification(watcher).signal();
        }
        let parent = pid_of(owner).filter(|p| self.processes.get(p).is_some_and(|p| !p.quiet_stops));
        if let Some(parent) = parent {
            let _ = self.deliver(parent, SIGCHLD, origin);
        }
    }

    fn anchored(&self, process: &Process) -> bool {
        pid_of(process.owner)
            .and_then(|parent| self.processes.get(&parent))
            .is_some_and(|parent| {
                parent.running()
                    && parent.membership.session == process.membership.session
                    && parent.membership.group != process.membership.group
            })
    }

    fn orphaned(&self, group: u64) -> bool {
        !self
            .processes
            .values()
            .any(|p| p.running() && p.membership.group == group && self.anchored(p))
    }

    fn anchored_groups_near(&self, pid: u64) -> Vec<u64> {
        let badge = badge_of(pid);
        let mut groups: Vec<u64> = self
            .processes
            .iter()
            .filter(|&(&p, process)| process.running() && (p == pid || process.owner == badge))
            .map(|(_, process)| process.membership.group)
            .filter(|&g| !self.orphaned(g))
            .collect();
        groups.sort_unstable();
        groups.dedup();
        groups
    }

    fn hang_up_orphans(&mut self, groups: Vec<u64>) {
        for group in groups {
            let members: Vec<u64> = self
                .processes
                .iter()
                .filter(|(_, p)| p.running() && p.membership.group == group)
                .map(|(&pid, _)| pid)
                .collect();
            let stopped = members
                .iter()
                .any(|pid| self.processes.get(pid).is_some_and(|p| p.stopped));
            if !stopped || !self.orphaned(group) {
                continue;
            }
            for &pid in &members {
                let _ = self.deliver(pid, SIGHUP, Origin::SYSTEM);
                let _ = self.deliver(pid, SIGCONT, Origin::SYSTEM);
            }
        }
    }

    pub fn take_change(&mut self, owner: usize, wanted: Wanted, report: u8) -> Option<Exit> {
        let (&pid, process) = self.processes.iter_mut().find(|(pid, p)| {
            p.owner == owner
                && wanted.matches(**pid, p)
                && matches!(p.life, Life::Running(_))
                && p.change.is_some_and(|c| c.reported(report))
        })?;
        process.change.take().map(|c| c.exit(pid))
    }

    pub fn terminate(&mut self, pid: u64, number: u8) -> Result<(), Error> {
        self.end(
            pid,
            Exit {
                pid,
                how: SIGNALED,
                code: i64::from(number),
            },
        )
    }

    pub fn has_children(&self, owner: usize, wanted: Wanted) -> bool {
        self.processes
            .iter()
            .any(|(&pid, p)| p.owner == owner && wanted.matches(pid, p))
    }

    pub fn reap(&mut self, owner: usize, wanted: Wanted) -> Option<Exit> {
        let (&found, _) = self.processes.iter().find(|&(&p, proc)| {
            proc.owner == owner && wanted.matches(p, proc) && matches!(proc.life, Life::Zombie(_))
        })?;
        let removed = self.processes.remove(&found)?;
        self.forget_sessions();
        if let Some(parent) = pid_of(owner).and_then(|parent| self.processes.get_mut(&parent)) {
            parent.children_us = parent.children_us.saturating_add(removed.total_us());
        }
        match removed.life {
            Life::Zombie(exit) => Some(exit),
            Life::Running(_) => None,
        }
    }

    pub fn report_child(&mut self, owner: usize, wanted: Wanted, report: u8, keep: bool) -> Option<ChildReport> {
        let changed = |p: &Process| match p.life {
            Life::Running(_) => p.change.is_some_and(|c| c.reported(report)),
            Life::Zombie(_) => report & REPORT_ENDED != 0,
        };
        let (&pid, process) = self
            .processes
            .iter()
            .find(|(pid, p)| p.owner == owner && wanted.matches(**pid, p) && changed(p))?;
        let exit = match (&process.life, process.change) {
            (Life::Zombie(exit), _) => *exit,
            (Life::Running(_), change) => change?.exit(pid),
        };
        let found = ChildReport {
            pid,
            how: exit.how,
            code: exit.code,
            uid: process.credentials.uid,
            cpu_us: process.total_us(),
        };
        if !keep {
            match process.running() {
                true => self.take_change(owner, Wanted::Pid(pid), report),
                false => self.reap(owner, Wanted::Pid(pid)),
            };
        }
        Some(found)
    }

    pub fn watch_exit(
        &mut self,
        pid: u64,
        owner: u64,
        waiter: u64,
        signal: Option<CPtr>,
    ) -> Result<Option<Exit>, ProcError> {
        let found = match self.processes.get(&pid).map(|p| &p.life) {
            None => Err(ProcError::NoChild),
            Some(Life::Zombie(exit)) => Ok(Some(*exit)),
            Some(Life::Running(_)) => Ok(None),
        };
        match (found, signal) {
            (Ok(None), Some(signal)) => match self.exit_watchers.add(pid, owner, waiter, signal) {
                true => Ok(None),
                false => Err(ProcError::NoMemory),
            },
            (found, signal) => {
                if let Some(signal) = signal {
                    let _ = space::destroy(signal);
                }
                found
            }
        }
    }

    pub fn children_usage(&self, pid: u64) -> Option<u64> {
        self.processes.get(&pid).map(|p| p.children_us)
    }

    pub fn end(&mut self, pid: u64, exit: Exit) -> Result<(), Error> {
        if !self
            .processes
            .get(&pid)
            .is_some_and(|p| matches!(p.life, Life::Running(_)))
        {
            return Ok(());
        }
        self.miscarry(pid);
        let anchored = self.anchored_groups_near(pid);
        let Some(process) = self.processes.get_mut(&pid) else {
            return Ok(());
        };
        let owner = process.owner;
        let origin = Origin::child(exit, process.credentials.uid);
        let Life::Running(child) = core::mem::replace(&mut process.life, Life::Zombie(exit)) else {
            return Ok(());
        };
        process.spent_us = process.spent_us.saturating_add(child.process.cpu_time_us());
        process.drop_given();
        if let Some(signals) = process.signals.take() {
            let _ = space::destroy(signals);
        }
        if let Some(session) = process.files.take() {
            session.close();
        }
        process.pending.take_all();
        self.exit_watchers.ended(pid);
        let torn_down = self.retire(*child);
        if let Some(files) = &self.files {
            let _ = files.reap();
        }
        let badge = badge_of(pid);
        let adopter = self.adopter(pid);
        if adopter == ORPHAN {
            self.processes
                .retain(|_, p| p.owner != badge || matches!(p.life, Life::Running(_)));
        }
        let mut adopted_zombie = false;
        for p in self.processes.values_mut().filter(|p| p.owner == badge) {
            p.owner = adopter;
            adopted_zombie |= matches!(p.life, Life::Zombie(_));
        }
        if adopted_zombie && let Some(&signal) = self.watchers.get(&adopter) {
            Notification(signal).signal();
        }
        if let Some(mut staged) = self.staging.remove(&badge) {
            staged.discard();
        }
        if let Some(signal) = self.watchers.remove(&badge) {
            let _ = space::destroy(signal);
        }
        if owner == ORPHAN {
            self.processes.remove(&pid);
        } else {
            if let Some(&signal) = self.watchers.get(&owner) {
                Notification(signal).signal();
            }
            if self.discarded_by(owner) {
                self.processes.remove(&pid);
            }
            if let Some(parent) = pid_of(owner) {
                let _ = self.deliver(parent, SIGCHLD, origin);
            }
        }
        self.forget_sessions();
        self.hang_up_orphans(anchored);
        torn_down
    }

    pub fn kill(&mut self, pid: u64) -> Result<(), Error> {
        self.end(
            pid,
            Exit {
                pid,
                how: KILLED,
                code: 0,
            },
        )
    }
}

pub fn exit_of(pid: u64, msg: &Msg) -> Exit {
    use hxproto::proc::{EXITED, FAULTED};
    use hxrt::hxabi::start::EXIT;
    if msg.label() == EXIT {
        Exit {
            pid,
            how: EXITED,
            code: msg.mr[0] as isize as i64,
        }
    } else {
        Exit {
            pid,
            how: FAULTED,
            code: hxrt::fault::of_message(msg)
                .map_or(signal::SIGKILL, |f| signal::of_fault(f.kind))
                .into(),
        }
    }
}
