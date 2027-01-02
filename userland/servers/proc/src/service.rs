use crate::energy::Meter;
use crate::load::Load;
use crate::{CLOCK, FOR_INIT, FROM_ROOT, INIT_PID};
use alloc::sync::Arc;
use alloc::vec::Vec;

use hxproto::pledge::{Promises, Rule};
use hxproto::proc::{
    ANY_CHILD, ARGS_BYTES, ChildReport, CpuLoad, Credentials, Error, Exit, FILES, HOST_NAME_BYTES, Inherited,
    LAUNCH_BYTES, MAX_GROUPS, PATH_BYTES, ProcessInfo, ReceivedSignal, SAME_GROUP, SELF, STAGE_BYTES, STDIO, Server,
    System, signal,
};
use hxproto::proc::{LoadAverage, msg};
use hxproto::time;
use hxproto::{Bytes, Caller, Cap, Dispatch, Protocol, Reader, Response, Status, rule};
use hxproto::{audio, battery, gpu_info, initrd, net, proc, role, setup, slot, swap, vfs, window};
use hxrt::ipc::{Endpoint, Msg};
use hxrt::space;
use hxrt::sync::Mutex;
use hxrt::sys;
use hxrt::sys::abi::object::CapKind;
use hxrt::sys::abi::{CPtr, Rights};
use hxrt::sys::invoke::cnode_describe;

use hxrt::hxabi::start::{FillError, Inheritance, Limit, Limits};

const TIME: &str = "/svc/time";

const _: () = assert!(LAUNCH_BYTES == hxrt::hxabi::start::LAUNCH_BYTES);
const SCRIPT_MARK: &[u8] = b"#!";
const SCRIPT_LINE_BYTES: usize = 256;
const SCRIPT_DEPTH: usize = 4;
const UMASK_BITS: u16 = 0o777;

const SIGNALER_RIGHTS: Rights = Rights::WRITE.union(Rights::GRANT_REPLY);
const FILES_RIGHTS: Rights = Rights::WRITE.union(Rights::GRANT).union(Rights::GRANT_REPLY);
use hxspawn::{LoadError, NameGrant, Parent, Prepared, Program, Resume, SpawnError};

use crate::command::Command;
use crate::image::Image;
use crate::images::ImageId;
use crate::pending::Origin;
use crate::table::{
    Child, Epoch, Given, Kin, Life, Membership, Midwife, ORPHAN, OpenProgram, Pledge, SESSION_BADGE, Staging, Started,
    Table, Wanted, badge_of, credential_of, discard_given, pid_of, session_of_badge,
};

pub type HostName = Bytes<HOST_NAME_BYTES>;

pub struct Shared {
    pub table: Mutex<Table>,
    pub parent: Parent,
    pub child_quota: usize,
    pub host_name: Mutex<HostName>,
    pub load: Load,
    pub energy: Meter,
}

pub struct Processes {
    pub shared: Arc<Shared>,
    pub files: initrd::Client,
    pub wake: Endpoint,
    pub inherited: Vec<NameGrant<'static>>,
}

impl Processes {
    fn superuser(&self, caller: &Caller) -> Result<(), Error> {
        let own = pid_of(caller.badge).ok_or(Error::NotAProcess)?;
        match self
            .shared
            .table
            .lock()
            .get(own)
            .ok_or(Error::NotAProcess)?
            .credentials
            .euid
        {
            0 => Ok(()),
            _ => Err(Error::NotPermitted),
        }
    }

    pub fn start(&self, owner: usize, job: &Job, stdio: &[NameGrant], group: Option<u64>) -> Result<u64, Error> {
        self.launch_given(owner, job, stdio, group, Vec::new())
    }

    fn launch_given(
        &self,
        owner: usize,
        job: &Job,
        stdio: &[NameGrant],
        group: Option<u64>,
        given: Vec<Given>,
    ) -> Result<u64, Error> {
        if session_of_badge(owner).is_some() {
            discard_given(given);
            return Err(Error::BadArguments);
        }
        let mut table = self.shared.table.lock();
        if let Err(e) = table.credentials_for(owner).and_then(|c| table.may_start(&c)) {
            discard_given(given);
            return Err(e);
        }
        let pid = table.next_pid();
        let built = table.membership_for(pid, owner, group).and_then(|membership| {
            let identity = Identity {
                pid,
                epoch: Epoch::FIRST,
                membership,
            };
            let grants = self.grants(stdio, &identity, &given);
            self.build(&mut table, owner, &identity, job, &grants)
        });
        let (child, mut started) = match built {
            Ok(built) => built,
            Err(e) => {
                discard_given(given);
                return Err(e);
            }
        };
        started.given = given;
        table.insert(pid, owner, child, started);
        Ok(pid)
    }

    fn replace_image(&self, pid: u64, job: &Job, stdio: &[NameGrant], given: Vec<Given>) -> Result<(), Error> {
        let mut table = self.shared.table.lock();
        let successor = table.next_epoch(pid).and_then(|epoch| {
            let membership = table.get(pid).ok_or(Error::NotAProcess)?.membership;
            Ok(Identity { pid, epoch, membership })
        });
        let built = successor.and_then(|identity| {
            let grants = self.grants(stdio, &identity, &given);
            self.build(&mut table, badge_of(pid), &identity, job, &grants)
        });
        let (child, mut started) = match built {
            Ok(built) => built,
            Err(e) => {
                discard_given(given);
                return Err(e);
            }
        };
        started.given = given;
        let kept: Vec<CPtr> = stdio.iter().map(|grant| grant.cap).collect();
        table.replace(pid, child, started, &kept).map_err(|_| Error::NoMemory)
    }

    fn grants<'a>(&self, stdio: &[NameGrant<'a>], identity: &Identity, given: &[Given]) -> Vec<NameGrant<'a>> {
        let files = (!given.is_empty()).then(|| NameGrant {
            name: FILES,
            cap: self.shared.parent.service.0,
            rights: FILES_RIGHTS,
            badge: Some(identity.badge()),
        });
        stdio.iter().copied().chain(files).collect()
    }

    fn build(
        &self,
        table: &mut Table,
        source: usize,
        identity: &Identity,
        job: &Job,
        stdio: &[NameGrant],
    ) -> Result<(Child, Started), Error> {
        let pid = identity.pid;
        let shared = &*self.shared;
        let pledge = table.pledge_of(source)?.for_program();
        let inherited = table.credentials_for(source)?;
        let (image, script) = self.executable(table, source, job)?;
        let job = script.as_ref().unwrap_or(job);
        let argv = borrowed(&job.argv)?;
        let environment = borrowed(&job.environment)?;
        let credentials = image.credentials(inherited);
        if pledge.own.is_limited() && credentials != inherited {
            image.close();
            return Err(Error::NoAccess);
        }
        let loaded = self.load(table, image);
        let opened = loaded.and_then(
            |id| match table.open_files(credentials, pledge.own, Kin::Started(source)) {
                Ok(files) => Ok((id, files)),
                Err(e) => {
                    table.images.release(id, &mut table.memory);
                    Err(e)
                }
            },
        );
        let (image, (root, files)) = match opened? {
            (id, Some((root, session))) => (id, (Some(root), Some(session))),
            (id, None) => (id, (None, None)),
        };
        let mut names = self.names_for(pid, &credentials, pledge.own);
        names.extend_from_slice(stdio);
        names.extend(root.as_ref().map(|r| NameGrant {
            name: vfs::ROOT_HANDLE,
            cap: r.endpoint().0,
            rights: Rights::ALL,
            badge: None,
        }));
        let attempt = |table: &mut Table| match table.images.get(image) {
            Some(prepared) => {
                let program = Program {
                    id: identity.badge(),
                    args: &argv,
                    environment: &environment,
                    names: &names,
                    image: prepared,
                    quota: shared.child_quota,
                    memory_bits: hxspawn::GROWING_MEMORY_BITS,
                    cpu: pid as usize,
                    inheritance: job.inheritance,
                };
                hxspawn::spawn(&mut table.memory, &shared.parent, &program).map_err(spawn_error)
            }
            None => Err(Error::BadImage),
        };
        let spawned = attempt(table).or_else(|e| match e {
            Error::NoMemory => {
                table.images.drop_idle(&mut table.memory);
                attempt(table)
            }
            e => Err(e),
        });
        let child = match spawned {
            Ok(process) => Child { process, image },
            Err(e) => {
                table.images.release(image, &mut table.memory);
                if let Some(root) = root {
                    let _ = root.release();
                }
                if let Some(session) = files {
                    session.close();
                }
                return Err(e);
            }
        };
        if let Some(root) = root {
            let _ = space::destroy(root.endpoint().0);
        }
        let started = Started {
            epoch: identity.epoch,
            membership: identity.membership,
            credentials,
            pledge,
            command: job.command(),
            files,
            given: Vec::new(),
        };
        Ok((child, started))
    }

    fn executable<'a>(&'a self, table: &Table, source: usize, job: &Job) -> Result<(Image<'a>, Option<Job>), Error> {
        let mut script: Option<Job> = None;
        for _ in 0..SCRIPT_DEPTH {
            let current = script.as_ref().unwrap_or(job);
            let path = current.path.trim_prefix(b"/".as_slice());
            let files = table.files_for(source)?;
            let image = match &current.program {
                Some(program) => Image::of(&files.ok_or(Error::Unsupported)?, program.file())?,
                None => Image::open(files, &self.files, path)?,
            };
            if image.key().is_some_and(|key| table.images.holds(key)) {
                return Ok((image, script));
            }
            let line = match script_line(&image) {
                Ok(Some(line)) => line,
                Ok(None) => match hxspawn::needs_interpreter(&image) {
                    Ok(false) => return Ok((image, script)),
                    Ok(true) => {
                        image.close();
                        script = Some(current.linked()?);
                        continue;
                    }
                    Err(_) => {
                        image.close();
                        return Err(Error::BadImage);
                    }
                },
                Err(e) => {
                    image.close();
                    return Err(e);
                }
            };
            image.close();
            script = Some(current.interpreted(&line)?);
        }
        Err(Error::BadImage)
    }

    fn names_for(&self, pid: u64, credentials: &Credentials, promises: Promises) -> Vec<NameGrant<'static>> {
        let promised = |name: &str| match name {
            swap::SERVICE | TIME => true,
            net::SERVICE => promises.meets(Promises::INTERNET.or(Promises::NAMES)),
            audio::SERVICE => promises.meets(Promises::SOUND),
            slot::SERVICE | setup::SERVICE => promises.meets(Promises::DISKS),
            window::SERVICE => promises.meets(Promises::LOCAL_SOCKETS),
            battery::SERVICE | gpu_info::SERVICE => promises.meets(Promises::STATISTICS),
            _ => !promises.is_limited(),
        };
        let allowed =
            |n: &&NameGrant| n.name != CLOCK && (pid == INIT_PID || !FOR_INIT.contains(&n.name)) && promised(n.name);
        let badge = Some(role::badge_of(credentials, pid));
        let resolving_only = promises.is_limited() && !promises.meets(Promises::INTERNET);
        let signed = |name: &NameGrant<'static>| match FROM_ROOT.contains(&name.name) {
            true => *name,
            false if resolving_only && name.name == net::SERVICE => NameGrant {
                badge: badge.map(role::resolving_only),
                ..*name
            },
            false => NameGrant { badge, ..*name },
        };
        self.inherited
            .iter()
            .filter(allowed)
            .filter(|name| is_served(name.cap))
            .map(signed)
            .collect()
    }

    fn change_identity(
        &self,
        caller: &Caller,
        change: impl FnOnce(&mut Table, u64) -> Result<(), Error>,
    ) -> Result<(), Error> {
        let own = pid_of(caller.badge).ok_or(Error::NotAProcess)?;
        let mut table = self.shared.table.lock();
        let role = |table: &Table| {
            let credentials = table.credentials_for(badge_of(own))?;
            let promises = table.pledge_of(badge_of(own))?.own;
            Ok::<_, Error>(((credentials, promises), (role::badge_of(&credentials, own), promises)))
        };
        let (_, before) = role(&table)?;
        change(&mut table, own)?;
        let ((credentials, promises), after) = role(&table)?;
        match before == after {
            true => Ok(()),
            false => table.renew_names(own, &self.inherited, &self.names_for(own, &credentials, promises)),
        }
    }

    fn load(&self, table: &mut Table, image: Image) -> Result<ImageId, Error> {
        let key = image.key();
        if let Some(id) = key.and_then(|k| table.images.acquire(k)) {
            image.close();
            return Ok(id);
        }
        let prepared = Prepared::new(&mut table.memory, &image).or_else(|e| match spawn_error(e) {
            Error::NoMemory => {
                table.images.drop_idle(&mut table.memory);
                Prepared::new(&mut table.memory, &image).map_err(spawn_error)
            }
            e => Err(e),
        });
        image.close();
        Ok(table.images.insert(key, prepared?, &mut table.memory))
    }

    fn launch_with(
        &self,
        caller: &Caller,
        job: Result<Job, Error>,
        stdio: [Option<Cap>; 3],
        directory: Option<CPtr>,
        group: Option<u64>,
    ) -> Result<u64, Error> {
        self.with_grants(stdio, directory, |grants| {
            self.start(caller.badge, &job?, grants, group)
        })
    }

    fn launch_staged(
        &self,
        owner: usize,
        job: Result<Job, Error>,
        staged: Staging,
        stdio: [Option<Cap>; 3],
        group: u64,
    ) -> Result<u64, Error> {
        let group = (group != SAME_GROUP).then_some(group);
        let given = staged.files;
        self.with_grants(stdio, staged.directory, |grants| match job {
            Ok(job) => self.launch_given(owner, &job, grants, group, given),
            Err(e) => {
                discard_given(given);
                Err(e)
            }
        })
    }

    fn replace_staged(
        &self,
        owner: usize,
        job: Result<Job, Error>,
        staged: Staging,
        stdio: [Option<Cap>; 3],
    ) -> Result<(), Error> {
        let given = staged.files;
        self.with_grants(stdio, staged.directory, |grants| match (pid_of(owner), job) {
            (Some(own), Ok(job)) => self.replace_image(own, &job, grants, given),
            (None, _) => {
                discard_given(given);
                Err(Error::NotAProcess)
            }
            (_, Err(e)) => {
                discard_given(given);
                Err(e)
            }
        })
    }

    fn send_signal(&self, caller: &Caller, pid: u64, number: u8, value: Option<i64>) -> Result<(), Error> {
        if number != 0 && !signal::is_valid(number) {
            return Err(Error::BadSignal);
        }
        let mut table = self.shared.table.lock();
        let sender = pid_of(caller.badge)
            .and_then(|own| table.get(own))
            .map(|p| p.credentials);
        let plain = origin_of(pid_of(caller.badge), sender);
        let origin = value.map_or(plain, |value| plain.carrying(value));
        let target = table
            .get(pid)
            .filter(|p| matches!(p.life, Life::Running(_)))
            .ok_or(Error::NoChild)?;
        let allowed = target.owner == caller.badge
            || pid_of(caller.badge) == Some(pid)
            || sender.is_some_and(|s| s.may_signal(&target.credentials));
        if !allowed {
            return Err(Error::NotPermitted);
        }
        let delivered = match number {
            0 => return Ok(()),
            signal::SIGKILL => table.kill(pid),
            _ => table.deliver(pid, number, origin),
        };
        self.wake_if_finished(&table);
        delivered.map_err(|_| Error::NoMemory)
    }

    fn with_grants<T>(
        &self,
        stdio: [Option<Cap>; 3],
        directory: Option<CPtr>,
        run: impl FnOnce(&[NameGrant]) -> Result<T, Error>,
    ) -> Result<T, Error> {
        let launched = stdio_grants(&stdio, directory).and_then(|grants| run(&grants));
        for cap in stdio.into_iter().flatten() {
            if let Cap::Slot(slot) = cap {
                let _ = space::destroy(slot);
            }
        }
        if let Some(directory) = directory {
            let _ = space::destroy(directory);
        }
        launched
    }

    fn membership(&self, caller: &Caller, pid: u64) -> Result<Membership, Error> {
        let target = match pid {
            SELF => pid_of(caller.badge).ok_or(Error::NotAProcess)?,
            p => p,
        };
        let table = self.shared.table.lock();
        table.get(target).map(|p| p.membership).ok_or(Error::NoChild)
    }

    fn collect(&self, caller: &Caller, wanted: Wanted) -> Result<Option<Exit>, Error> {
        let mut table = self.shared.table.lock();
        if !table.has_children(caller.badge, wanted) {
            return Err(Error::NoChild);
        }
        let exit = table.reap(caller.badge, wanted);
        self.wake_if_finished(&table);
        Ok(exit)
    }

    fn wanted(&self, caller: &Caller, pid: u64, group: bool) -> Result<Wanted, Error> {
        Ok(match (group, pid) {
            (true, SELF) => Wanted::Group(self.membership(caller, SELF)?.group),
            (true, g) => Wanted::Group(g),
            (false, ANY_CHILD) => Wanted::Any,
            (false, p) => Wanted::Pid(p),
        })
    }

    fn wake_if_finished(&self, table: &Table) {
        if table.finished() {
            sys::nb_send(self.wake.0, &Msg::default());
        }
    }
}

struct Identity {
    pid: u64,
    epoch: Epoch,
    membership: Membership,
}

impl Identity {
    fn badge(&self) -> usize {
        credential_of(self.pid, self.epoch)
    }
}

const RULES: &[Rule] = &[
    rule!(Promises::PROCESSES; spawn, spawn_io, spawn_job, spawn_staged, launch),
    rule!(Promises::PROGRAMS; spawn, spawn_io, spawn_job, spawn_staged, launch, exec_staged, replace),
    rule!(Promises::PROCESSES; fork_begin, fork_memory, fork_start, set_group, new_session, watch_exit),
    rule!(Promises::PROCESSES; kill, signal, queue_signal, signal_group, signal_all),
    rule!(Promises::TERMINAL.or(Promises::PROCESSES); session_signaler, set_session_terminal),
    rule!(Promises::IDENTITY; set_user_ids, set_group_ids, set_groups),
    rule!(Promises::IDENTITY.or(Promises::PROCESSES); set_niceness),
    rule!(Promises::SET_TIME; set_clock),
    rule!(Promises::NONE; set_host_name),
    rule!(Promises::LIST_PROCESSES; process, server),
    rule!(Promises::LIST_PROCESSES.or(Promises::STATISTICS); cpu_load),
];

pub struct Gate(pub proc::Service<Processes>);

impl Dispatch for Gate {
    const PROTOCOL: &'static Protocol = <proc::Service<Processes> as Dispatch>::PROTOCOL;

    fn dispatch(&mut self, caller: &Caller, ordinal: usize, request: Reader<'_>) -> Response {
        let admitted = {
            let table = self.0.0.shared.table.lock();
            let known = table.admit(caller.badge);
            known.and_then(|badge| Some((badge, table.pledge_of(badge).ok()?.own)))
        };
        match admitted {
            Some((_, promises)) if !promises.permit(RULES, ordinal, Promises::NONE) => {
                Response::reject(Error::NotPermitted.status(), request)
            }
            Some((badge, _)) => self.0.dispatch(&caller.known_as(badge), ordinal, request),
            None => Response::reject(Error::NotAProcess.status(), request),
        }
    }
}

pub struct Job {
    pub program: Option<OpenProgram>,
    pub path: Vec<u8>,
    pub argv: Vec<Vec<u8>>,
    pub environment: Vec<Vec<u8>>,
    pub inheritance: Inheritance,
    pub shown: Option<Arc<Command>>,
}

impl Job {
    pub fn program(path: &[u8]) -> Self {
        Self {
            program: None,
            path: path.to_vec(),
            argv: Vec::from([path.to_vec()]),
            environment: Vec::new(),
            inheritance: Inheritance::DEFAULT,
            shown: None,
        }
    }

    fn linked(&self) -> Result<Self, Error> {
        let name = self.argv.first().unwrap_or(&self.path).clone();
        let argv = [
            hxspawn::INTERPRETER.to_vec(),
            b"--argv0".to_vec(),
            name,
            self.path.clone(),
        ];
        Ok(Self {
            program: None,
            path: hxspawn::INTERPRETER.to_vec(),
            argv: argv.into_iter().chain(self.argv.iter().skip(1).cloned()).collect(),
            environment: self.environment.clone(),
            inheritance: self.inheritance,
            shown: Some(self.command()),
        })
    }

    fn command(&self) -> Arc<Command> {
        self.shown
            .clone()
            .unwrap_or_else(|| Command::new(&self.path, &self.argv))
    }

    fn interpreted(&self, line: &[u8]) -> Result<Self, Error> {
        let blank = |b: &u8| matches!(b, b' ' | b'\t');
        let line = line.trim_ascii();
        let end = line.iter().position(blank).unwrap_or(line.len());
        let (interpreter, argument) = (&line[..end], line[end..].trim_ascii());
        if interpreter.is_empty() {
            return Err(Error::BadImage);
        }
        let argument = (!argument.is_empty()).then(|| argument.to_vec());
        let argv = core::iter::once(interpreter.to_vec())
            .chain(argument)
            .chain([self.path.clone()])
            .chain(self.argv.iter().skip(1).cloned());
        Ok(Self {
            program: None,
            path: interpreter.to_vec(),
            argv: argv.collect(),
            environment: self.environment.clone(),
            inheritance: self.inheritance,
            shown: None,
        })
    }
}

fn script_line(image: &Image) -> Result<Option<Vec<u8>>, Error> {
    let mut head = [0u8; SCRIPT_LINE_BYTES];
    let read = image.read_head(&mut head)?;
    let Some(rest) = head[..read].strip_prefix(SCRIPT_MARK) else {
        return Ok(None);
    };
    match rest.iter().position(|&b| b == b'\n') {
        Some(end) => Ok(Some(rest[..end].to_vec())),
        None if read < SCRIPT_LINE_BYTES => Ok(Some(rest.to_vec())),
        None => Err(Error::BadImage),
    }
}

fn arguments(path: &Bytes<PATH_BYTES>, args: &Bytes<ARGS_BYTES>) -> Result<Job, Error> {
    let mut job = Job::program(path.as_slice());
    if !args.as_slice().is_empty() {
        for a in args.as_slice().split(|&b| b == 0) {
            job.argv.push(a.to_vec());
        }
    }
    Ok(job)
}

fn split_path(staged: &[u8]) -> Result<(&[u8], &[u8]), Error> {
    let end = staged.iter().position(|&b| b == 0).ok_or(Error::BadArguments)?;
    Ok((&staged[..end], &staged[end + 1..]))
}

fn append(list: &mut Vec<Vec<u8>>, entry: &[u8]) -> Result<(), Error> {
    let mut copy = Vec::new();
    copy.try_reserve_exact(entry.len()).map_err(|_| Error::NoMemory)?;
    copy.extend_from_slice(entry);
    list.try_reserve(1).map_err(|_| Error::NoMemory)?;
    list.push(copy);
    Ok(())
}

fn borrowed(list: &[Vec<u8>]) -> Result<Vec<&[u8]>, Error> {
    let mut slices = Vec::new();
    slices.try_reserve_exact(list.len()).map_err(|_| Error::NoMemory)?;
    slices.extend(list.iter().map(Vec::as_slice));
    Ok(slices)
}

fn staged_job(path: &[u8], staged: &[u8], argc: u32, inheritance: Inheritance) -> Result<Job, Error> {
    let mut job = Job::program(path);
    job.inheritance = inheritance;
    if argc > 0 {
        job.argv.clear();
    }
    let mut entries = match staged.split_last() {
        None => None,
        Some((0, entries)) => Some(entries.split(|&b| b == 0)),
        Some(_) => return Err(Error::BadArguments),
    }
    .into_iter()
    .flatten();
    for _ in 0..argc {
        append(&mut job.argv, entries.next().ok_or(Error::BadArguments)?)?;
    }
    for entry in entries {
        if entry.is_empty() {
            return Err(Error::BadArguments);
        }
        append(&mut job.environment, entry)?;
    }
    Ok(job)
}

fn grant(name: &'static str, cap: CPtr) -> NameGrant<'static> {
    NameGrant {
        name,
        cap,
        rights: Rights::ALL,
        badge: None,
    }
}

fn is_served(service: CPtr) -> bool {
    cnode_describe(space::cnode(), service, usize::BITS as usize).is_ok_and(|found| found.kind == CapKind::Endpoint)
}

fn stdio_grants(stdio: &[Option<Cap>; 3], directory: Option<CPtr>) -> Result<Vec<NameGrant<'static>>, Error> {
    let streams = STDIO
        .iter()
        .zip(stdio)
        .filter_map(|(&name, cap)| cap.map(|c| (name, c)))
        .map(|(name, cap)| match cap {
            Cap::Slot(slot) => Ok(grant(name, slot)),
            Cap::Badge(_) => Err(Error::BadArguments),
        });
    let directory = directory.map(|d| Ok(grant(vfs::DIRECTORY_HANDLE, d)));
    streams.chain(directory).collect()
}

fn spawn_error(e: SpawnError) -> Error {
    match e {
        SpawnError::Load(LoadError::Kernel(_)) => Error::NoMemory,
        SpawnError::Load(_) => Error::BadImage,
        SpawnError::Fill(FillError::ArgsTooLong) => Error::TooLong,
        SpawnError::Fill(_) => Error::BadArguments,
        SpawnError::Quota | SpawnError::Kernel(_) => Error::NoMemory,
    }
}

fn origin_of(pid: Option<u64>, credentials: Option<Credentials>) -> Origin {
    match (pid, credentials) {
        (Some(pid), Some(sender)) => Origin::sender(pid, sender.uid),
        _ => Origin::SYSTEM,
    }
}

impl Server for Processes {
    fn spawn(&mut self, caller: &Caller, path: Bytes<PATH_BYTES>, args: Bytes<ARGS_BYTES>) -> Result<u64, Error> {
        let job = arguments(&path, &args)?;
        self.start(caller.badge, &job, &[], None)
    }

    fn stage(&mut self, caller: &Caller, part: Bytes<STAGE_BYTES>, first: bool) -> Result<(), Error> {
        if session_of_badge(caller.badge).is_some() {
            return Err(Error::BadArguments);
        }
        self.shared.table.lock().stage(caller.badge, part.as_slice(), first)
    }

    fn spawn_staged(
        &mut self,
        caller: &Caller,
        path: Bytes<PATH_BYTES>,
        stdio: [Option<Cap>; 3],
        group: u64,
        argc: u32,
    ) -> Result<u64, Error> {
        let staged = self.shared.table.lock().take_staged(caller.badge);
        let job = staged_job(path.as_slice(), &staged.launch, argc, staged.inheritance);
        self.launch_staged(caller.badge, job, staged, stdio, group)
    }

    fn launch(&mut self, caller: &Caller, stdio: [Option<Cap>; 3], group: u64, argc: u32) -> Result<u64, Error> {
        let staged = self.shared.table.lock().take_staged(caller.badge);
        let job = split_path(&staged.launch).and_then(|(path, rest)| staged_job(path, rest, argc, staged.inheritance));
        self.launch_staged(caller.badge, job, staged, stdio, group)
    }

    fn replace(&mut self, caller: &Caller, stdio: [Option<Cap>; 3], argc: u32) -> Result<(), Error> {
        let mut staged = self.shared.table.lock().take_staged(caller.badge);
        let program = staged.program.take();
        let job = split_path(&staged.launch)
            .and_then(|(path, rest)| staged_job(path, rest, argc, staged.inheritance))
            .map(|job| Job { program, ..job });
        self.replace_staged(caller.badge, job, staged, stdio)
    }

    fn exec_staged(
        &mut self,
        caller: &Caller,
        path: Bytes<PATH_BYTES>,
        stdio: [Option<Cap>; 3],
        argc: u32,
    ) -> Result<(), Error> {
        let staged = self.shared.table.lock().take_staged(caller.badge);
        let job = staged_job(path.as_slice(), &staged.launch, argc, staged.inheritance);
        self.replace_staged(caller.badge, job, staged, stdio)
    }

    fn stage_file(&mut self, caller: &Caller, file: Inherited, handle: Cap) -> Result<(), Error> {
        let Cap::Slot(handle) = handle else {
            return Err(Error::BadArguments);
        };
        if session_of_badge(caller.badge).is_some() {
            let _ = space::destroy(handle);
            return Err(Error::BadArguments);
        }
        self.shared
            .table
            .lock()
            .stage_file(caller.badge, Given { file, handle })
    }

    fn take_file(&mut self, caller: &Caller) -> Result<(Cap, Inherited), Error> {
        let own = pid_of(caller.badge).ok_or(Error::NotAProcess)?;
        let (handle, file) = self.shared.table.lock().take_file(own)?;
        Ok((Cap::Slot(handle), file))
    }

    fn memory(&mut self, caller: &Caller, size_bits: u8) -> Result<Cap, Error> {
        let own = pid_of(caller.badge).ok_or(Error::NotAProcess)?;
        self.shared.table.lock().grant_memory(own, size_bits).map(Cap::Slot)
    }

    fn lend_memory(&mut self, caller: &Caller, size_bits: u8, id: u64, urgent: bool) -> Result<Cap, Error> {
        let own = pid_of(caller.badge).ok_or(Error::NotAProcess)?;
        let mut table = self.shared.table.lock();
        table.lend_memory(own, size_bits, id, urgent).map(Cap::Slot)
    }

    fn reclaim_memory(&mut self, caller: &Caller, id: u64) -> Result<(), Error> {
        let own = pid_of(caller.badge).ok_or(Error::NotAProcess)?;
        self.shared.table.lock().reclaim_memory(own, id)
    }

    fn memory_state(&mut self, _: &Caller) -> Result<u8, Error> {
        Ok(self.shared.table.lock().memory_state())
    }

    fn program_path(&mut self, caller: &Caller, pid: u64) -> Result<Bytes<STAGE_BYTES>, Error> {
        let table = self.shared.table.lock();
        let command = table.visible_command(caller.badge, pid)?;
        Bytes::from_slice(&command.path).ok_or(Error::TooLong)
    }

    fn command_line(&mut self, caller: &Caller, pid: u64, offset: u32) -> Result<Bytes<STAGE_BYTES>, Error> {
        let table = self.shared.table.lock();
        let command = table.visible_command(caller.badge, pid)?;
        Bytes::from_slice(command.part(offset as usize, STAGE_BYTES)).ok_or(Error::TooLong)
    }

    fn niceness(&mut self, caller: &Caller, scope: u8, who: u64) -> Result<i32, Error> {
        self.shared.table.lock().niceness(caller.badge, scope, who)
    }

    fn set_niceness(&mut self, caller: &Caller, scope: u8, who: u64, value: i32) -> Result<(), Error> {
        self.shared.table.lock().set_niceness(caller.badge, scope, who, value)
    }

    fn set_command_line(&mut self, caller: &Caller, line: Bytes<STAGE_BYTES>) -> Result<(), Error> {
        let own = pid_of(caller.badge).ok_or(Error::NotAProcess)?;
        self.shared.table.lock().rename(own, line.as_slice())
    }

    fn pledge(&mut self, caller: &Caller, own: Option<u32>, programs: Option<u32>) -> Result<(), Error> {
        self.change_identity(caller, |table, pid| {
            let now = table.pledge_of(badge_of(pid))?;
            let chosen = |bits: Option<u32>, known: Promises| match bits {
                Some(bits) => Promises::from_bits(bits).ok_or(Error::BadArguments),
                None => Ok(known),
            };
            let wanted = Pledge {
                own: chosen(own, now.own)?,
                programs: chosen(programs, now.programs)?,
            };
            table.pledge(pid, wanted)
        })
    }

    fn fork_begin(&mut self, caller: &Caller) -> Result<(u64, Cap, Cap, Option<Cap>), Error> {
        let own = pid_of(caller.badge).ok_or(Error::NotAProcess)?;
        let names =
            |pid: u64, credentials: &Credentials, promises: Promises| self.names_for(pid, credentials, promises);
        let midwife = Midwife {
            parent: &self.shared.parent,
            names: &names,
            files_rights: FILES_RIGHTS,
        };
        let nursery = self.shared.table.lock().conceive(own, &midwife)?;
        Ok((
            nursery.pid,
            Cap::Slot(nursery.cspace),
            Cap::Slot(nursery.vspace),
            nursery.root.map(Cap::Slot),
        ))
    }

    fn fork_memory(&mut self, caller: &Caller, size_bits: u8) -> Result<Cap, Error> {
        let own = pid_of(caller.badge).ok_or(Error::NotAProcess)?;
        let mut table = self.shared.table.lock();
        table.grant_embryo_memory(own, size_bits).map(Cap::Slot)
    }

    fn fork_start(
        &mut self,
        caller: &Caller,
        entry: u64,
        stack: u64,
        argument: u64,
        thread_pointer: u64,
    ) -> Result<(), Error> {
        let own = pid_of(caller.badge).ok_or(Error::NotAProcess)?;
        let at = Resume {
            entry: entry as usize,
            stack: stack as usize,
            argument: argument as usize,
            thread_pointer: thread_pointer as usize,
        };
        self.shared.table.lock().give_birth(own, &at)
    }

    fn fork_abandon(&mut self, caller: &Caller) -> Result<(), Error> {
        let own = pid_of(caller.badge).ok_or(Error::NotAProcess)?;
        self.shared.table.lock().miscarry(own);
        Ok(())
    }

    fn report_child_stops(&mut self, caller: &Caller, report: bool) -> Result<(), Error> {
        let own = pid_of(caller.badge).ok_or(Error::NotAProcess)?;
        self.shared.table.lock().report_child_stops(own, report)
    }

    fn discard_children(&mut self, caller: &Caller, discard: bool) -> Result<(), Error> {
        let own = pid_of(caller.badge).ok_or(Error::NotAProcess)?;
        self.shared.table.lock().discard_children(own, discard)
    }

    fn stage_inheritance(
        &mut self,
        caller: &Caller,
        ignored_signals: u64,
        blocked_signals: u64,
        umask: u16,
    ) -> Result<(), Error> {
        let unstoppable = signal::bit(signal::SIGKILL) | signal::bit(signal::SIGSTOP);
        let numbers = (1..=signal::LAST).fold(0, |all, n| all | signal::bit(n));
        let wanted = |set: u64| set & !numbers == 0;
        if umask & !UMASK_BITS != 0 || !wanted(ignored_signals) || !wanted(blocked_signals) {
            return Err(Error::BadArguments);
        }
        let inheritance = Inheritance {
            ignored_signals: ignored_signals & !unstoppable,
            blocked_signals: blocked_signals & !unstoppable,
            umask: u64::from(umask),
            limits: Limits::NONE,
        };
        self.shared.table.lock().stage_inheritance(caller.badge, inheritance);
        Ok(())
    }

    fn stage_limits(
        &mut self,
        caller: &Caller,
        descriptors: u64,
        descriptor_ceiling: u64,
        cores: u64,
        core_ceiling: u64,
    ) -> Result<(), Error> {
        let limits = Limits {
            descriptors: Limit {
                current: descriptors,
                ceiling: descriptor_ceiling,
            },
            cores: Limit {
                current: cores,
                ceiling: core_ceiling,
            },
        };
        if !limits.descriptors.is_valid() || !limits.cores.is_valid() {
            return Err(Error::BadArguments);
        }
        self.shared.table.lock().stage_limits(caller.badge, limits);
        Ok(())
    }

    fn stage_directory(&mut self, caller: &Caller, directory: Cap) -> Result<(), Error> {
        let Cap::Slot(slot) = directory else {
            return Err(Error::BadArguments);
        };
        if session_of_badge(caller.badge).is_some() {
            let _ = space::destroy(slot);
            return Err(Error::BadArguments);
        }
        self.shared.table.lock().stage_directory(caller.badge, slot);
        Ok(())
    }

    fn stage_program(&mut self, caller: &Caller, program: Cap) -> Result<(), Error> {
        let Cap::Slot(slot) = program else {
            return Err(Error::BadArguments);
        };
        let program = OpenProgram::new(slot);
        if session_of_badge(caller.badge).is_some() {
            return Err(Error::BadArguments);
        }
        self.shared.table.lock().stage_program(caller.badge, program);
        Ok(())
    }

    fn spawn_io(
        &mut self,
        caller: &Caller,
        path: Bytes<PATH_BYTES>,
        args: Bytes<ARGS_BYTES>,
        stdio: [Option<Cap>; 3],
    ) -> Result<u64, Error> {
        self.launch_with(caller, arguments(&path, &args), stdio, None, None)
    }

    fn spawn_job(
        &mut self,
        caller: &Caller,
        path: Bytes<PATH_BYTES>,
        args: Bytes<ARGS_BYTES>,
        stdio: [Option<Cap>; 3],
        group: u64,
    ) -> Result<u64, Error> {
        self.launch_with(caller, arguments(&path, &args), stdio, None, Some(group))
    }

    fn wait(&mut self, caller: &Caller, pid: u64) -> Result<Option<Exit>, Error> {
        let wanted = self.wanted(caller, pid, false)?;
        self.collect(caller, wanted)
    }

    fn wait_group(&mut self, caller: &Caller, group: u64) -> Result<Option<Exit>, Error> {
        let wanted = self.wanted(caller, group, true)?;
        self.collect(caller, wanted)
    }

    fn wait_event(&mut self, caller: &Caller, pid: u64, group: bool, report: u8) -> Result<Option<Exit>, Error> {
        let wanted = self.wanted(caller, pid, group)?;
        if let Some(exit) = self.collect(caller, wanted)? {
            return Ok(Some(exit));
        }
        Ok(self.shared.table.lock().take_change(caller.badge, wanted, report))
    }

    fn report_child(
        &mut self,
        caller: &Caller,
        pid: u64,
        group: bool,
        report: u8,
        keep: bool,
    ) -> Result<Option<ChildReport>, Error> {
        let wanted = self.wanted(caller, pid, group)?;
        let mut table = self.shared.table.lock();
        if !table.has_children(caller.badge, wanted) {
            return Err(Error::NoChild);
        }
        let found = table.report_child(caller.badge, wanted, report, keep);
        self.wake_if_finished(&table);
        Ok(found)
    }

    fn children_usage(&mut self, caller: &Caller) -> Result<u64, Error> {
        let own = pid_of(caller.badge).ok_or(Error::NotAProcess)?;
        let table = self.shared.table.lock();
        table.children_usage(own).ok_or(Error::NotAProcess)
    }

    fn report_stop(&mut self, caller: &Caller, number: u8) -> Result<(), Error> {
        let own = pid_of(caller.badge).ok_or(Error::NotAProcess)?;
        self.shared.table.lock().report_stop(own, number)
    }

    fn set_group(&mut self, caller: &Caller, pid: u64, group: u64) -> Result<(), Error> {
        let own = pid_of(caller.badge).ok_or(Error::NotAProcess)?;
        let target = if pid == SELF { own } else { pid };
        self.shared.table.lock().set_group(own, target, group)
    }

    fn group_of(&mut self, caller: &Caller, pid: u64) -> Result<u64, Error> {
        Ok(self.membership(caller, pid)?.group)
    }

    fn session_of(&mut self, caller: &Caller, pid: u64) -> Result<u64, Error> {
        Ok(self.membership(caller, pid)?.session)
    }

    fn new_session(&mut self, caller: &Caller) -> Result<u64, Error> {
        let own = pid_of(caller.badge).ok_or(Error::NotAProcess)?;
        self.shared.table.lock().new_session(own)
    }

    fn signal_group(&mut self, caller: &Caller, group: u64, number: u8) -> Result<(), Error> {
        if number != 0 && !signal::is_valid(number) {
            return Err(Error::BadSignal);
        }
        let (group, session, skip) = match (pid_of(caller.badge), session_of_badge(caller.badge)) {
            (Some(pid), _) => {
                let own = self.membership(caller, SELF)?;
                (if group == SELF { own.group } else { group }, own.session, Some(pid))
            }
            (None, Some(session)) if group != SELF => (group, session, None),
            _ => return Err(Error::NotAProcess),
        };
        let mut table = self.shared.table.lock();
        let members = table.members(group);
        if members.is_empty() {
            return Err(Error::NoChild);
        }
        if members.iter().any(|(_, m)| m.session != session) {
            return Err(Error::NotPermitted);
        }
        let sender = skip.and_then(|pid| table.get(pid)).map(|p| p.credentials);
        let origin = origin_of(skip, sender);
        let may = |pid: u64| {
            Some(pid) == skip
                || table
                    .get(pid)
                    .is_some_and(|p| sender.is_none_or(|s| s.may_signal(&p.credentials)))
        };
        let permitted: Vec<u64> = members.iter().map(|&(pid, _)| pid).filter(|&pid| may(pid)).collect();
        if permitted.is_empty() {
            return Err(Error::NotPermitted);
        }
        if number != 0 {
            for pid in permitted.into_iter().filter(|&pid| Some(pid) != skip) {
                let _ = match number {
                    signal::SIGKILL => table.kill(pid),
                    _ => table.deliver(pid, number, origin),
                };
            }
        }
        self.wake_if_finished(&table);
        Ok(())
    }

    fn credentials(&mut self, caller: &Caller) -> Result<Credentials, Error> {
        let own = pid_of(caller.badge).ok_or(Error::NotAProcess)?;
        let table = self.shared.table.lock();
        table.get(own).map(|p| p.credentials).ok_or(Error::NotAProcess)
    }

    fn set_user_ids(&mut self, caller: &Caller, real: u32, effective: u32, saved: u32) -> Result<(), Error> {
        self.change_identity(caller, |table, own| table.set_ids(own, true, [real, effective, saved]))
    }

    fn set_group_ids(&mut self, caller: &Caller, real: u32, effective: u32, saved: u32) -> Result<(), Error> {
        self.change_identity(caller, |table, own| table.set_ids(own, false, [real, effective, saved]))
    }

    fn set_groups(&mut self, caller: &Caller, count: u8, groups: [u32; MAX_GROUPS]) -> Result<(), Error> {
        let listed = groups.get(..usize::from(count)).ok_or(Error::BadArguments)?;
        self.change_identity(caller, |table, own| table.set_groups(own, listed))
    }

    fn session_signaler(&mut self, caller: &Caller) -> Result<Cap, Error> {
        let own = pid_of(caller.badge).ok_or(Error::NotAProcess)?;
        if self.membership(caller, SELF)?.session != own {
            return Err(Error::NotPermitted);
        }
        let service = self.shared.parent.service;
        let minted = self.shared.table.lock().signaler(own, || {
            Ok(service.mint(SIGNALER_RIGHTS, SESSION_BADGE | own as usize)?.0)
        });
        minted.map(Cap::Slot).map_err(|_| Error::NoMemory)
    }

    fn session_terminal(&mut self, caller: &Caller) -> Result<Option<u32>, Error> {
        let session = self.membership(caller, SELF)?.session;
        Ok(self.shared.table.lock().terminal_of(session))
    }

    fn set_session_terminal(&mut self, caller: &Caller, number: u32) -> Result<(), Error> {
        let own = pid_of(caller.badge).ok_or(Error::NotAProcess)?;
        if self.membership(caller, SELF)?.session != own {
            return Err(Error::NotPermitted);
        }
        self.shared.table.lock().give_terminal(own, number);
        Ok(())
    }

    fn notify(&mut self, caller: &Caller, signal: Cap) -> Result<(), Error> {
        let Cap::Slot(signal) = signal else {
            return Err(Error::BadArguments);
        };
        let mut table = self.shared.table.lock();
        if caller.badge == ORPHAN || session_of_badge(caller.badge).is_some() {
            let _ = space::destroy(signal);
            return Err(Error::BadArguments);
        }
        table.watch(caller.badge, signal);
        Ok(())
    }

    fn kill(&mut self, caller: &Caller, pid: u64) -> Result<(), Error> {
        let mut table = self.shared.table.lock();
        let alive = table
            .get(pid)
            .is_some_and(|p| p.owner == caller.badge && matches!(p.life, Life::Running(_)));
        if !alive {
            return Err(Error::NoChild);
        }
        table.kill(pid).map_err(|_| Error::NoMemory)
    }

    fn signal(&mut self, caller: &Caller, pid: u64, number: u8) -> Result<(), Error> {
        self.send_signal(caller, pid, number, None)
    }

    fn watch_exit(
        &mut self,
        caller: &Caller,
        pid: u64,
        waiter: u64,
        signal: Option<Cap>,
    ) -> Result<Option<Exit>, Error> {
        let signal = match signal {
            Some(Cap::Slot(slot)) => Some(slot),
            Some(Cap::Badge(_)) => return Err(Error::BadArguments),
            None => None,
        };
        let Some(own) = pid_of(caller.badge) else {
            if let Some(signal) = signal {
                let _ = space::destroy(signal);
            }
            return Err(Error::NotAProcess);
        };
        self.shared.table.lock().watch_exit(pid, own, waiter, signal)
    }

    fn queue_signal(&mut self, caller: &Caller, pid: u64, number: u8, value: i64) -> Result<(), Error> {
        self.send_signal(caller, pid, number, Some(value))
    }

    fn host_name(&mut self, _: &Caller) -> Result<HostName, Error> {
        Ok(*self.shared.host_name.lock())
    }

    fn set_clock(&mut self, caller: &Caller, realtime_at_zero: i64) -> Result<(), Error> {
        self.superuser(caller)?;
        let control = hxrt::lookup(CLOCK).ok_or(Error::Unsupported)?;
        time::Client::connect(Endpoint(control))
            .map_err(|_| Error::Unsupported)?
            .set(realtime_at_zero)
            .map_err(|_| Error::Unsupported)
    }

    fn set_host_name(&mut self, caller: &Caller, name: HostName) -> Result<(), Error> {
        self.superuser(caller)?;
        if name.as_slice().is_empty() || name.as_slice().iter().any(|b| !b.is_ascii_graphic()) {
            return Err(Error::BadArguments);
        }
        *self.shared.host_name.lock() = name;
        Ok(())
    }

    fn signal_all(&mut self, caller: &Caller, number: u8) -> Result<(), Error> {
        if number != 0 && !signal::is_valid(number) {
            return Err(Error::BadSignal);
        }
        let own = pid_of(caller.badge).ok_or(Error::NotAProcess)?;
        let mut table = self.shared.table.lock();
        let sender = table.get(own).ok_or(Error::NotAProcess)?.credentials;
        let origin = Origin::sender(own, sender.uid);
        let targets: Vec<u64> = table
            .running()
            .filter(|&(pid, p)| pid != own && pid != INIT_PID && sender.may_signal(&p.credentials))
            .map(|(pid, _)| pid)
            .collect();
        if targets.is_empty() {
            return Err(Error::NoChild);
        }
        for pid in targets {
            let _ = match number {
                0 => Ok(()),
                signal::SIGKILL => table.kill(pid),
                _ => table.deliver(pid, number, origin),
            };
        }
        self.wake_if_finished(&table);
        Ok(())
    }

    fn receive_signals(&mut self, caller: &Caller, signal: Cap) -> Result<(), Error> {
        let Cap::Slot(signal) = signal else {
            return Err(Error::BadArguments);
        };
        let registered = pid_of(caller.badge).is_some_and(|pid| self.shared.table.lock().receive_signals(pid, signal));
        if !registered {
            let _ = space::destroy(signal);
            return Err(Error::NotAProcess);
        }
        Ok(())
    }

    fn take_signals(&mut self, caller: &Caller) -> Result<u64, Error> {
        let pid = pid_of(caller.badge).ok_or(Error::NotAProcess)?;
        Ok(self.shared.table.lock().take_signals(pid))
    }

    fn take_signal(&mut self, caller: &Caller) -> Result<Option<ReceivedSignal>, Error> {
        let pid = pid_of(caller.badge).ok_or(Error::NotAProcess)?;
        Ok(self.shared.table.lock().take_signal(pid))
    }

    fn terminate(&mut self, caller: &Caller, number: u8) -> Result<(), Error> {
        if !signal::is_valid(number) {
            return Err(Error::BadSignal);
        }
        let pid = pid_of(caller.badge).ok_or(Error::NotAProcess)?;
        let mut table = self.shared.table.lock();
        let ended = table.terminate(pid, number);
        self.wake_if_finished(&table);
        ended.map_err(|_| Error::NoMemory)
    }

    fn getpid(&mut self, caller: &Caller) -> Result<u64, Error> {
        pid_of(caller.badge).ok_or(Error::NotAProcess)
    }

    fn system(&mut self, _: &Caller) -> Result<System, Error> {
        let table = self.shared.table.lock();
        let usage = table.memory.system_usage().unwrap_or_default();
        let processor = table.memory.processor().unwrap_or_default();
        Ok(System {
            model: processor.model,
            cpus: processor.cpus.max(1),
            memory_total: usage.limit,
            memory_used: usage.used,
            processes: table.process_count() as u32,
            uptime_ns: hxrt::time::monotonic_ns(),
        })
    }

    fn process(&mut self, _: &Caller, index: u32) -> Result<Option<ProcessInfo>, Error> {
        Ok(self.shared.table.lock().describe(index as usize))
    }

    fn server(&mut self, _: &Caller, index: u32) -> Result<Option<hxproto::root::ServerInfo>, Error> {
        Ok(self.shared.table.lock().memory.server(index))
    }

    fn load_average(&mut self, _: &Caller) -> Result<LoadAverage, Error> {
        Ok(self.shared.load.average())
    }

    fn cpu_load(&mut self, _: &Caller, cpu: u32) -> Result<Option<CpuLoad>, Error> {
        let Some(control) = space::sched_control(cpu as usize) else {
            return Ok(None);
        };
        let cpu = sys::invoke::sched_control_cpu_use(control).map_err(|_| Error::Unsupported)?;
        let idle = cpu.idle_us.min(cpu.uptime_us) as u64;
        Ok(Some(CpuLoad {
            busy_us: cpu.uptime_us as u64 - idle,
            idle_us: idle,
        }))
    }

    fn energy(&mut self, _: &Caller) -> Result<Option<u64>, Error> {
        Ok(self.shared.energy.microjoules())
    }

    fn getppid(&mut self, caller: &Caller) -> Result<u64, Error> {
        let pid = pid_of(caller.badge).ok_or(Error::NotAProcess)?;
        let table = self.shared.table.lock();
        let owner = table.get(pid).ok_or(Error::NotAProcess)?.owner;
        Ok(pid_of(owner).unwrap_or(0))
    }
}
