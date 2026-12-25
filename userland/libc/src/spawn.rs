use alloc::boxed::Box;
use alloc::vec::Vec;
use core::ffi::{VaList, c_char, c_int, c_short, c_uint};

use hxproto::Bytes;
use hxproto::proc::{Inherited, LAUNCH_BYTES, SAME_GROUP, STAGE_BYTES};
use hxproto::vfs::LONGEST_PATH;
use hxrt::sys::abi::CPtr;

use crate::errno::{self, E2BIG, EBADF, EINVAL, ENAMETOOLONG, ENOENT, ENOEXEC, ENOMEM, ENOTDIR, ENOTSUP, EPERM, Errno};
use crate::fcntl::open_in;
use crate::path::{Place, c_bytes};
use crate::pthread::SchedParam;
use crate::signal::SigSet;
use crate::spin::Spin;
use crate::state::{self, Child, Fd};

const DEFAULT_PATH: &[u8] = b"/bin";

static STAGING: Spin<()> = Spin::new(());
const STDIO_COUNT: usize = 3;

enum Action {
    Open {
        fd: c_int,
        path: Vec<u8>,
        flags: c_int,
        mode: c_uint,
    },
    Close(c_int),
    CloseFrom(c_int),
    Dup2(c_int, c_int),
    Chdir(Vec<u8>),
    Fchdir(c_int),
}

#[repr(C)]
pub struct FileActions {
    actions: *mut Vec<Action>,
}

pub const POSIX_SPAWN_SETPGROUP: c_short = 0x02;
pub const POSIX_SPAWN_SETSCHEDPARAM: c_short = 0x04;
pub const POSIX_SPAWN_SETSCHEDULER: c_short = 0x08;
pub const POSIX_SPAWN_SETSIGDEF: c_short = 0x10;
pub const POSIX_SPAWN_SETSIGMASK: c_short = 0x20;
const SCHED_OTHER: u8 = 2;
const FIRST_POLICY: c_int = 1;
const LAST_POLICY: c_int = 3;
const KNOWN_FLAGS: c_short = POSIX_SPAWN_SETPGROUP
    | POSIX_SPAWN_SETSCHEDPARAM
    | POSIX_SPAWN_SETSCHEDULER
    | POSIX_SPAWN_SETSIGDEF
    | POSIX_SPAWN_SETSIGMASK;

#[repr(C)]
pub struct Attributes {
    flags: c_short,
    policy: u8,
    priority: u8,
    group: c_int,
    default_signals: SigSet,
    mask: SigSet,
}

fn requested_group(attributes: *const Attributes) -> Result<Option<u64>, Errno> {
    let Some(attributes) = (unsafe { attributes.as_ref() }) else {
        return Ok(None);
    };
    if attributes.flags & !KNOWN_FLAGS != 0 {
        return Err(Errno(ENOTSUP));
    }
    let schedules = attributes.flags & (POSIX_SPAWN_SETSCHEDPARAM | POSIX_SPAWN_SETSCHEDULER) != 0;
    let is_usual = attributes.policy == SCHED_OTHER && attributes.priority == 0;
    if schedules && !is_usual {
        return Err(Errno(EPERM));
    }
    match attributes.flags & POSIX_SPAWN_SETPGROUP != 0 {
        true => u64::try_from(attributes.group).map(Some).map_err(|_| Errno(EINVAL)),
        false => Ok(None),
    }
}

enum Source {
    Parent(CPtr),
    Opened(CPtr),
}

impl Source {
    fn cap(&self) -> CPtr {
        match self {
            Self::Parent(c) | Self::Opened(c) => *c,
        }
    }
}

struct Entry {
    source: Source,
    status: c_int,
    cloexec: bool,
}

struct Plan {
    files: Vec<Option<Entry>>,
    directory: Source,
}

fn release_opened(source: Source) {
    if let Source::Opened(cap) = source {
        state::release(cap);
    }
}

pub(crate) fn duplicate(cap: CPtr) -> Result<CPtr, Errno> {
    Ok(hxproto::vfs::handle(state::file(cap).duplicate()?)
        .map_err(Errno::from)?
        .endpoint()
        .0)
}

impl Plan {
    fn from_parent(files: Vec<Option<Fd>>, cwd: CPtr) -> Self {
        let entry = |fd: Fd| Entry {
            source: Source::Parent(fd.file),
            status: fd.status,
            cloexec: fd.cloexec,
        };
        Self {
            files: files.into_iter().map(|fd| fd.map(entry)).collect(),
            directory: Source::Parent(cwd),
        }
    }

    fn discard(self) {
        self.files.into_iter().flatten().for_each(|e| release_opened(e.source));
        release_opened(self.directory);
    }

    fn slot(fd: c_int) -> Result<usize, Errno> {
        usize::try_from(fd)
            .ok()
            .filter(|&n| n < state::OPEN_MAX)
            .ok_or(Errno(EBADF))
    }

    fn set(&mut self, fd: c_int, entry: Option<Entry>) -> Result<(), Errno> {
        let n = match Self::slot(fd) {
            Ok(n) => n,
            Err(e) => {
                entry.into_iter().for_each(|e| release_opened(e.source));
                return Err(e);
            }
        };
        if self.files.len() <= n {
            self.files.resize_with(n + 1, || None);
        }
        if let Some(old) = core::mem::replace(&mut self.files[n], entry) {
            release_opened(old.source);
        }
        Ok(())
    }

    fn enter(&mut self, directory: CPtr) {
        release_opened(core::mem::replace(&mut self.directory, Source::Opened(directory)));
    }

    fn entry_of(&self, fd: c_int) -> Result<&Entry, Errno> {
        self.files
            .get(Self::slot(fd)?)
            .and_then(Option::as_ref)
            .ok_or(Errno(EBADF))
    }

    fn source_of(&self, fd: c_int) -> Result<CPtr, Errno> {
        self.entry_of(fd).map(|e| e.source.cap())
    }

    fn open(&self, path: &[u8], flags: c_int, mode: c_uint) -> Result<Entry, Errno> {
        let mut text = path.to_vec();
        text.push(0);
        let n = open_in(self.directory.cap(), text.as_ptr().cast(), flags, mode)?;
        let fd = state::lock()?.take(n)?;
        Ok(Entry {
            source: Source::Opened(fd.file),
            status: fd.status,
            cloexec: fd.cloexec,
        })
    }

    fn apply(&mut self, action: &Action) -> Result<(), Errno> {
        match action {
            Action::Close(fd) => {
                self.entry_of(*fd)?;
                self.set(*fd, None)?;
            }
            Action::CloseFrom(first) => {
                let count = c_int::try_from(self.files.len()).map_err(|_| Errno(EINVAL))?;
                for fd in *first..count {
                    self.set(fd, None)?;
                }
            }
            Action::Dup2(from, to) => {
                let entry = self.entry_of(*from)?;
                let (cap, status) = (entry.source.cap(), entry.status);
                if from != to {
                    let source = Source::Opened(duplicate(cap)?);
                    let cloexec = false;
                    self.set(
                        *to,
                        Some(Entry {
                            source,
                            status,
                            cloexec,
                        }),
                    )?;
                }
            }
            Action::Open { fd, path, flags, mode } => {
                let opened = self.open(path, *flags, *mode)?;
                self.set(*fd, Some(opened))?;
            }
            Action::Chdir(path) => {
                let place = Place::within(self.directory.cap(), path)?;
                let flags = hxproto::vfs::SEARCH | hxproto::vfs::DIRECTORY;
                let opened = place.directory().open(place.path(), flags, 0)?;
                self.enter(hxproto::vfs::handle(opened).map_err(Errno::from)?.endpoint().0);
            }
            Action::Fchdir(fd) => {
                let cap = self.source_of(*fd)?;
                if state::file(cap).stat()?.kind != hxproto::vfs::KIND_DIRECTORY {
                    return Err(Errno(ENOTDIR));
                }
                self.enter(duplicate(cap)?);
            }
        }
        Ok(())
    }

    fn program_path(&self, path: &[u8]) -> Result<Vec<u8>, Errno> {
        if path.starts_with(b"/") {
            return Ok(path.to_vec());
        }
        let root = state::lock()?.files()?.root;
        let base = crate::cwd::path_of(root, self.directory.cap())?;
        Ok(crate::path::normalize(&base, path).into_bytes())
    }

    fn lend(self) -> Result<Lent, Errno> {
        let mut failed = None;
        let mut take = |source: Source| match (source, failed.is_none()) {
            (Source::Opened(cap), true) => Some(cap),
            (Source::Parent(cap), true) => duplicate(cap).map_err(|e| failed = Some(e)).ok(),
            (other, false) => {
                release_opened(other);
                None
            }
        };
        let files: Vec<Option<Lend>> = self
            .files
            .into_iter()
            .map(|e| match e {
                Some(Entry {
                    source, cloexec: true, ..
                }) => {
                    release_opened(source);
                    None
                }
                Some(Entry { source, status, .. }) => take(source).map(|cap| Lend { cap, status }),
                None => None,
            })
            .collect();
        let directory = take(self.directory);
        match (failed, directory) {
            (None, Some(directory)) => Ok(Lent { files, directory }),
            (failure, directory) => {
                files
                    .into_iter()
                    .flatten()
                    .map(|l| l.cap)
                    .chain(directory)
                    .for_each(state::release);
                Err(failure.unwrap_or(Errno(ENOMEM)))
            }
        }
    }
}

#[derive(Clone, Copy)]
struct Lend {
    cap: CPtr,
    status: c_int,
}

struct Lent {
    files: Vec<Option<Lend>>,
    directory: CPtr,
}

impl Lent {
    fn caps(&self) -> Vec<CPtr> {
        self.files
            .iter()
            .flatten()
            .map(|l| l.cap)
            .chain([self.directory])
            .collect()
    }

    fn stdio(&self) -> Stdio {
        core::array::from_fn(|n| self.files.get(n).copied().flatten().map(|l| hxproto::Cap::Slot(l.cap)))
    }

    fn extra(&self) -> impl Iterator<Item = (u32, Lend)> + '_ {
        self.files
            .iter()
            .enumerate()
            .skip(STDIO_COUNT)
            .filter_map(|(fd, l)| Some((u32::try_from(fd).ok()?, (*l)?)))
    }
}

const LAUNCH_MARGIN: usize = 2 * LONGEST_PATH;
pub const ARG_MAX: usize = LAUNCH_BYTES - LAUNCH_MARGIN;

struct Launch {
    bytes: Vec<u8>,
    argc: u32,
    ignored_signals: u64,
    blocked_signals: u64,
}

fn launch(argv: *const *const c_char, envp: *const *const c_char) -> Result<Launch, Errno> {
    let mut bytes: Vec<u8> = Vec::new();
    let mut push = |entry: *const c_char| -> Result<(), Errno> {
        let entry = c_bytes(entry)?;
        bytes.try_reserve(entry.len() + 1).map_err(|_| Errno(ENOMEM))?;
        bytes.extend_from_slice(entry);
        bytes.push(0);
        match bytes.len() > ARG_MAX {
            true => Err(Errno(E2BIG)),
            false => Ok(()),
        }
    };
    let mut argc = 0;
    for arg in crate::env::entries(argv.cast()) {
        push(arg)?;
        argc += 1;
    }
    for entry in crate::env::entries(envp.cast()) {
        if !c_bytes(entry)?.is_empty() {
            push(entry)?;
        }
    }
    let (ignored_signals, blocked_signals) = crate::signal::for_child(0, None);
    Ok(Launch {
        bytes,
        argc,
        ignored_signals,
        blocked_signals,
    })
}

type Stdio = [Option<hxproto::Cap>; STDIO_COUNT];

fn staged<T>(
    client: &hxproto::proc::Client,
    launch: &Launch,
    path: &[u8],
    lent: &Lent,
    finish: impl FnOnce(Stdio) -> Result<T, hxproto::proc::Error>,
) -> Result<T, hxproto::proc::Error> {
    STAGING.with(|()| {
        let whole = [path, b"\0", &launch.bytes].concat();
        for (i, part) in whole.chunks(STAGE_BYTES).enumerate() {
            client.stage(Bytes::from_slice(part).unwrap_or_default(), i == 0)?;
        }
        client.stage_inheritance(launch.ignored_signals, launch.blocked_signals, crate::perm::current())?;
        let limits = crate::resource::inheritable();
        client.stage_limits(
            limits.descriptors.current,
            limits.descriptors.ceiling,
            limits.cores.current,
            limits.cores.ceiling,
        )?;
        client.stage_directory(hxproto::Cap::Slot(lent.directory))?;
        for (fd, lend) in lent.extra() {
            let status = u32::try_from(lend.status).unwrap_or_default();
            client.stage_file(Inherited { fd, status }, hxproto::Cap::Slot(lend.cap))?;
        }
        finish(lent.stdio())
    })
}

fn planned(
    files: Vec<Option<Fd>>,
    cwd: CPtr,
    actions: *const FileActions,
    path: &[u8],
) -> Result<(Lent, Vec<u8>), Errno> {
    let mut plan = Plan::from_parent(files, cwd);
    let list = match actions.is_null() {
        true => core::ptr::null_mut(),
        false => unsafe { (*actions).actions },
    };
    let applied = match unsafe { list.as_ref() } {
        Some(list) => list.iter().try_for_each(|action| plan.apply(action)),
        None => Ok(()),
    };
    let program =
        applied
            .and_then(|()| plan.program_path(path))
            .and_then(|program| match program.len() >= LONGEST_PATH {
                true => Err(Errno(ENAMETOOLONG)),
                false => Ok(program),
            });
    match program {
        Ok(program) => Ok((plan.lend()?, program)),
        Err(e) => {
            plan.discard();
            Err(e)
        }
    }
}

fn spawn(
    path: &[u8],
    actions: *const FileActions,
    attributes: *const Attributes,
    argv: *const *const c_char,
    envp: *const *const c_char,
) -> Result<c_int, Errno> {
    let group = requested_group(attributes)?.unwrap_or(SAME_GROUP);
    let mut launch = launch(argv, envp)?;
    if let Some(attributes) = unsafe { attributes.as_ref() } {
        let flagged = |flag: c_short| attributes.flags & flag != 0;
        let reset = match flagged(POSIX_SPAWN_SETSIGDEF) {
            true => attributes.default_signals.mask(),
            false => 0,
        };
        let mask = flagged(POSIX_SPAWN_SETSIGMASK).then(|| attributes.mask.mask());
        (launch.ignored_signals, launch.blocked_signals) = crate::signal::for_child(reset, mask);
    }
    let (service, files, cwd) = {
        let mut s = state::lock()?;
        let service = s.processes()?.service;
        let cwd = s.files()?.cwd;
        (service, s.descriptors(), cwd)
    };
    let (lent, program) = planned(files, cwd, actions, path)?;
    let client = state::proc_client(service);
    let spawned = staged(&client, &launch, &program, &lent, |stdio| {
        client.launch(stdio, group, launch.argc)
    });
    let lent = lent.caps();
    match spawned {
        Ok(pid) => {
            state::lock()?.processes()?.children.push(Child { pid, lent });
            Ok(pid as c_int)
        }
        Err(e) => {
            lent.into_iter().for_each(state::release);
            Err(e.into())
        }
    }
}

fn request_image(program: Option<CPtr>, path: &[u8], argv: *const *const c_char, envp: *const *const c_char) -> Errno {
    let prepared = launch(argv, envp).and_then(|launch| {
        let mut s = state::lock()?;
        let service = s.processes()?.service;
        let cwd = s.files()?.cwd;
        Ok((launch, service, s.descriptors(), cwd))
    });
    let (launch, service, files, cwd) = match prepared {
        Ok(prepared) => prepared,
        Err(e) => return e,
    };
    let (lent, path) = match planned(files, cwd, core::ptr::null(), path) {
        Ok(planned) => planned,
        Err(e) => return e,
    };
    let client = state::proc_client(service);
    let replaced = staged(&client, &launch, &path, &lent, |stdio| {
        if let Some(program) = program {
            client.stage_program(hxproto::Cap::Slot(program))?;
        }
        client.replace(stdio, launch.argc)
    });
    lent.caps().into_iter().for_each(state::release);
    match replaced {
        Ok(()) => hxrt::abort(),
        Err(e) => e.into(),
    }
}

fn replace_image(program: Option<CPtr>, path: &[u8], argv: *const *const c_char, envp: *const *const c_char) -> Errno {
    crate::sysv::leave_all();
    let failure = request_image(program, path, argv, envp);
    crate::sysv::rejoin_all();
    failure
}

fn exec_failed(e: Errno) -> c_int {
    errno::status(Err(e))
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn execve(path: *const c_char, argv: *const *const c_char, envp: *const *const c_char) -> c_int {
    let failure = c_bytes(path).map_or_else(|e| e, |path| replace_image(None, path, argv, envp));
    exec_failed(failure)
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn fexecve(fd: c_int, argv: *const *const c_char, envp: *const *const c_char) -> c_int {
    let program = state::lock().and_then(|s| s.fd(fd).map(|f| f.file));
    let failure = match program {
        Ok(program) => replace_image(Some(program), alloc::format!("/dev/fd/{fd}").as_bytes(), argv, envp),
        Err(e) => e,
    };
    exec_failed(failure)
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn execv(path: *const c_char, argv: *const *const c_char) -> c_int {
    unsafe { execve(path, argv, crate::env::current().cast()) }
}

const SHELL: &core::ffi::CStr = c"/bin/sh";

fn through_shell<T>(
    path: &[u8],
    argv: *const *const c_char,
    run: impl FnOnce(*const *const c_char) -> Result<T, Errno>,
) -> Result<T, Errno> {
    let script = [path, b"\0"].concat();
    let rest = crate::env::entries(argv.cast()).skip(1).map(|entry| entry.cast_const());
    let arguments: Vec<*const c_char> = [SHELL.as_ptr(), script.as_ptr().cast()]
        .into_iter()
        .chain(rest)
        .chain([core::ptr::null()])
        .collect();
    run(arguments.as_ptr())
}

fn replace_or_interpret(path: &[u8], argv: *const *const c_char, envp: *const *const c_char) -> Errno {
    match replace_image(None, path, argv, envp) {
        Errno(ENOEXEC) => {
            let replaced = through_shell::<c_int>(path, argv, |argv| {
                Err(replace_image(None, SHELL.to_bytes(), argv, envp))
            });
            replaced.err().unwrap_or(Errno(ENOEXEC))
        }
        e => e,
    }
}

fn search_image(file: *const c_char, argv: *const *const c_char, envp: *const *const c_char) -> Errno {
    let name = match c_bytes(file) {
        Ok(name) => name,
        Err(e) => return e,
    };
    if name.contains(&b'/') {
        return replace_or_interpret(name, argv, envp);
    }
    match search(name, |full| Err(replace_or_interpret(full, argv, envp))) {
        Ok(_) => Errno(ENOENT),
        Err(e) => e,
    }
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn execvp(file: *const c_char, argv: *const *const c_char) -> c_int {
    exec_failed(search_image(file, argv, crate::env::current().cast()))
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn execvpe(file: *const c_char, argv: *const *const c_char, envp: *const *const c_char) -> c_int {
    exec_failed(search_image(file, argv, envp))
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn execvP(file: *const c_char, path: *const c_char, argv: *const *const c_char) -> c_int {
    let environment = crate::env::current().cast();
    let failed = match (c_bytes(file), c_bytes(path)) {
        (Ok(name), _) if name.contains(&b'/') => replace_or_interpret(name, argv, environment),
        (Ok(name), Ok(path)) => {
            match search_in(path, name, |full| Err(replace_or_interpret(full, argv, environment))) {
                Ok(_) => Errno(ENOENT),
                Err(e) => e,
            }
        }
        (Err(e), _) | (_, Err(e)) => e,
    };
    exec_failed(failed)
}

unsafe fn listed(first: *const c_char, args: &mut VaList) -> Vec<*const c_char> {
    let mut list = Vec::from([first]);
    while let Some(&last) = list.last()
        && !last.is_null()
    {
        list.push(unsafe { args.next_arg::<*const c_char>() });
    }
    list
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn execl(path: *const c_char, first: *const c_char, mut args: ...) -> c_int {
    let list = unsafe { listed(first, &mut args) };
    unsafe { execve(path, list.as_ptr(), crate::env::current().cast()) }
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn execlp(file: *const c_char, first: *const c_char, mut args: ...) -> c_int {
    let list = unsafe { listed(first, &mut args) };
    exec_failed(search_image(file, list.as_ptr(), crate::env::current().cast()))
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn execle(path: *const c_char, first: *const c_char, mut args: ...) -> c_int {
    let list = unsafe { listed(first, &mut args) };
    let envp = unsafe { args.next_arg::<*const *const c_char>() };
    unsafe { execve(path, list.as_ptr(), envp) }
}

fn report(pid: *mut c_int, spawned: Result<c_int, Errno>) -> c_int {
    match spawned {
        Ok(child) => {
            if !pid.is_null() {
                unsafe { *pid = child };
            }
            0
        }
        Err(e) => e.0,
    }
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn posix_spawn(
    pid: *mut c_int,
    path: *const c_char,
    actions: *const FileActions,
    attributes: *const Attributes,
    argv: *const *const c_char,
    envp: *const *const c_char,
) -> c_int {
    report(
        pid,
        c_bytes(path).and_then(|p| spawn(p, actions, attributes, argv, envp)),
    )
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn posix_spawnp(
    pid: *mut c_int,
    file: *const c_char,
    actions: *const FileActions,
    attributes: *const Attributes,
    argv: *const *const c_char,
    envp: *const *const c_char,
) -> c_int {
    let start = |path: &[u8]| match spawn(path, actions, attributes, argv, envp) {
        Err(Errno(ENOEXEC)) => through_shell(path, argv, |argv| {
            spawn(SHELL.to_bytes(), actions, attributes, argv, envp)
        }),
        done => done,
    };
    let spawned = c_bytes(file).and_then(|name| match name.contains(&b'/') {
        true => start(name),
        false => search(name, start),
    });
    report(pid, spawned)
}

fn actions_of<'a>(actions: *mut FileActions) -> Result<&'a mut Vec<Action>, Errno> {
    if actions.is_null() {
        return Err(Errno(EINVAL));
    }
    let list = unsafe { (*actions).actions };
    match list.is_null() {
        true => Err(Errno(EINVAL)),
        false => Ok(unsafe { &mut *list }),
    }
}

fn push(actions: *mut FileActions, action: Action) -> c_int {
    match actions_of(actions) {
        Ok(list) => match list.try_reserve(1) {
            Ok(()) => {
                list.push(action);
                0
            }
            Err(_) => ENOMEM,
        },
        Err(e) => e.0,
    }
}

fn valid_fd(fd: c_int) -> bool {
    (0..state::OPEN_MAX as c_int).contains(&fd)
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn posix_spawn_file_actions_init(actions: *mut FileActions) -> c_int {
    if actions.is_null() {
        return EINVAL;
    }
    unsafe { (*actions).actions = Box::into_raw(Box::new(Vec::new())) };
    0
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn posix_spawn_file_actions_destroy(actions: *mut FileActions) -> c_int {
    match actions_of(actions) {
        Ok(list) => {
            drop(unsafe { Box::from_raw(list as *mut Vec<Action>) });
            unsafe { (*actions).actions = core::ptr::null_mut() };
            0
        }
        Err(e) => e.0,
    }
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn posix_spawn_file_actions_addclose(actions: *mut FileActions, fd: c_int) -> c_int {
    match valid_fd(fd) {
        true => push(actions, Action::Close(fd)),
        false => EBADF,
    }
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn posix_spawn_file_actions_addclosefrom_np(actions: *mut FileActions, first: c_int) -> c_int {
    match valid_fd(first) {
        true => push(actions, Action::CloseFrom(first)),
        false => EBADF,
    }
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn posix_spawn_file_actions_adddup2(actions: *mut FileActions, from: c_int, to: c_int) -> c_int {
    match valid_fd(from) && valid_fd(to) {
        true => push(actions, Action::Dup2(from, to)),
        false => EBADF,
    }
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn posix_spawn_file_actions_addopen(
    actions: *mut FileActions,
    fd: c_int,
    path: *const c_char,
    flags: c_int,
    mode: u16,
) -> c_int {
    if !valid_fd(fd) {
        return EBADF;
    }
    match c_bytes(path) {
        Ok(p) => push(
            actions,
            Action::Open {
                fd,
                path: p.to_vec(),
                flags,
                mode: c_uint::from(mode),
            },
        ),
        Err(e) => e.0,
    }
}

fn directory_action(actions: *mut FileActions, path: *const c_char) -> c_int {
    match c_bytes(path) {
        Ok([]) => ENOENT,
        Ok(p) => push(actions, Action::Chdir(p.to_vec())),
        Err(e) => e.0,
    }
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn posix_spawn_file_actions_addchdir(actions: *mut FileActions, path: *const c_char) -> c_int {
    directory_action(actions, path)
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn posix_spawn_file_actions_addchdir_np(actions: *mut FileActions, path: *const c_char) -> c_int {
    directory_action(actions, path)
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn posix_spawn_file_actions_addfchdir(actions: *mut FileActions, fd: c_int) -> c_int {
    match valid_fd(fd) {
        true => push(actions, Action::Fchdir(fd)),
        false => EBADF,
    }
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn posix_spawn_file_actions_addfchdir_np(actions: *mut FileActions, fd: c_int) -> c_int {
    unsafe { posix_spawn_file_actions_addfchdir(actions, fd) }
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn posix_spawnattr_init(attributes: *mut Attributes) -> c_int {
    if attributes.is_null() {
        return EINVAL;
    }
    unsafe {
        attributes.write(Attributes {
            flags: 0,
            policy: SCHED_OTHER,
            priority: 0,
            group: 0,
            default_signals: SigSet::default(),
            mask: SigSet::default(),
        })
    };
    0
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn posix_spawnattr_getpgroup(attributes: *const Attributes, group: *mut c_int) -> c_int {
    if attributes.is_null() || group.is_null() {
        return EINVAL;
    }
    unsafe { *group = (*attributes).group };
    0
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn posix_spawnattr_setpgroup(attributes: *mut Attributes, group: c_int) -> c_int {
    if attributes.is_null() || group < 0 {
        return EINVAL;
    }
    unsafe { (*attributes).group = group };
    0
}

fn attribute<T>(attributes: *const Attributes, out: *mut T, read: impl FnOnce(&Attributes) -> T) -> c_int {
    match unsafe { (attributes.as_ref(), out.is_null()) } {
        (Some(attributes), false) => {
            unsafe { out.write(read(attributes)) };
            0
        }
        _ => EINVAL,
    }
}

fn change_attribute(
    attributes: *mut Attributes,
    value: c_int,
    field: impl FnOnce(&mut Attributes) -> &mut u8,
) -> c_int {
    match (unsafe { attributes.as_mut() }, u8::try_from(value)) {
        (Some(attributes), Ok(value)) => {
            *field(attributes) = value;
            0
        }
        _ => EINVAL,
    }
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn posix_spawnattr_getschedpolicy(attributes: *const Attributes, policy: *mut c_int) -> c_int {
    attribute(attributes, policy, |a| a.policy.into())
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn posix_spawnattr_setschedpolicy(attributes: *mut Attributes, policy: c_int) -> c_int {
    match policy {
        FIRST_POLICY..=LAST_POLICY => change_attribute(attributes, policy, |a| &mut a.policy),
        _ => EINVAL,
    }
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn posix_spawnattr_getschedparam(attributes: *const Attributes, param: *mut SchedParam) -> c_int {
    attribute(attributes, param, |a| SchedParam {
        sched_priority: a.priority.into(),
    })
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn posix_spawnattr_setschedparam(attributes: *mut Attributes, param: *const SchedParam) -> c_int {
    match unsafe { param.as_ref() } {
        Some(param) => change_attribute(attributes, param.sched_priority, |a| &mut a.priority),
        None => EINVAL,
    }
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn posix_spawnattr_destroy(attributes: *mut Attributes) -> c_int {
    match attributes.is_null() {
        true => EINVAL,
        false => 0,
    }
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn posix_spawnattr_getflags(attributes: *const Attributes, flags: *mut c_short) -> c_int {
    if attributes.is_null() || flags.is_null() {
        return EINVAL;
    }
    unsafe { *flags = (*attributes).flags };
    0
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn posix_spawnattr_setflags(attributes: *mut Attributes, flags: c_short) -> c_int {
    if attributes.is_null() {
        return EINVAL;
    }
    unsafe { (*attributes).flags = flags };
    0
}

fn read_set(attributes: *const Attributes, out: *mut SigSet, field: fn(&Attributes) -> SigSet) -> c_int {
    match (unsafe { attributes.as_ref() }, out.is_null()) {
        (Some(a), false) => {
            unsafe { out.write(field(a)) };
            0
        }
        _ => EINVAL,
    }
}

fn write_set(attributes: *mut Attributes, set: *const SigSet, field: fn(&mut Attributes) -> &mut SigSet) -> c_int {
    match (unsafe { attributes.as_mut() }, unsafe { set.as_ref() }) {
        (Some(a), Some(&s)) => {
            *field(a) = s;
            0
        }
        _ => EINVAL,
    }
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn posix_spawnattr_getsigdefault(attributes: *const Attributes, set: *mut SigSet) -> c_int {
    read_set(attributes, set, |a| a.default_signals)
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn posix_spawnattr_setsigdefault(attributes: *mut Attributes, set: *const SigSet) -> c_int {
    write_set(attributes, set, |a| &mut a.default_signals)
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn posix_spawnattr_getsigmask(attributes: *const Attributes, set: *mut SigSet) -> c_int {
    read_set(attributes, set, |a| a.mask)
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn posix_spawnattr_setsigmask(attributes: *mut Attributes, set: *const SigSet) -> c_int {
    write_set(attributes, set, |a| &mut a.mask)
}

fn search(name: &[u8], attempt: impl FnMut(&[u8]) -> Result<c_int, Errno>) -> Result<c_int, Errno> {
    search_in(crate::env::value(b"PATH").unwrap_or(DEFAULT_PATH), name, attempt)
}

fn search_in(path: &[u8], name: &[u8], mut attempt: impl FnMut(&[u8]) -> Result<c_int, Errno>) -> Result<c_int, Errno> {
    if name.is_empty() {
        return Err(Errno(ENOENT));
    }
    let mut last = Errno(ENOENT);
    for directory in path.split(|&b| b == b':') {
        let directory = if directory.is_empty() { &b"."[..] } else { directory };
        let full: Vec<u8> = directory.iter().chain(b"/").chain(name).copied().collect();
        match attempt(&full) {
            Err(Errno(ENOENT)) => {}
            Err(e) if e.0 == ENAMETOOLONG => last = e,
            other => return other,
        }
    }
    Err(last)
}

pub(crate) fn is_quiet() -> bool {
    STAGING.is_free()
}
