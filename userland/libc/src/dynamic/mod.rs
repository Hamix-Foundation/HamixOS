mod elf;
mod object;
mod program;
mod threads;

use core::cell::{Cell, UnsafeCell};
use core::ffi::{CStr, c_char, c_int, c_void};
use core::ptr;
use core::sync::atomic::AtomicPtr;

use alloc::ffi::CString;
use alloc::vec::Vec;

use hxrt::sync::Mutex;

use elf::Definition;
use object::{LoadError, Object};
use threads::{FIRST_LOADED_MODULE, MAX_MODULE, Template};

use crate::image::PhdrInfo;

pub(crate) use threads::release as release_thread;

pub const RTLD_LAZY: c_int = 0x1;
pub const RTLD_NOW: c_int = 0x2;
pub const RTLD_GLOBAL: c_int = 0x100;
pub const RTLD_LOCAL: c_int = 0;

const MODES: c_int = RTLD_LAZY | RTLD_NOW | RTLD_GLOBAL;
const THREAD_ADDRESS: &[u8] = b"__tls_get_addr";
const DEFAULT_HANDLE: usize = usize::MAX - 1;
const HANDLE_BASE: usize = 0x1000;
const HANDLE_STEP: usize = 16;
const MESSAGE_BYTES: usize = 256;
const SEARCH_PATH: [&str; 3] = ["/usr/local/lib", "/usr/lib", "/lib"];
const PROVIDED: [&[u8]; 8] = [
    b"libc.so",
    b"libm.so",
    b"libpthread.so",
    b"libdl.so",
    b"librt.so",
    b"libutil.so",
    b"libthr.so",
    b"libexecinfo.so",
];

static PROGRAM: u8 = 0;

#[thread_local]
static PENDING: Cell<bool> = Cell::new(false);

#[thread_local]
static MESSAGE: UnsafeCell<[u8; MESSAGE_BYTES]> = UnsafeCell::new([0; MESSAGE_BYTES]);

fn fail<T>(parts: &[&[u8]], empty: T) -> T {
    let message = unsafe { &mut *MESSAGE.get() };
    let mut length = 0;
    for byte in parts.iter().flat_map(|p| p.iter().copied()).filter(|&b| b != 0) {
        if length + 1 >= MESSAGE_BYTES {
            break;
        }
        message[length] = byte;
        length += 1;
    }
    message[length] = 0;
    PENDING.set(true);
    empty
}

fn describe(e: &LoadError) -> (&'static [u8], &[u8]) {
    match e {
        LoadError::Open => (b"cannot open the file", b""),
        LoadError::Read => (b"cannot read the file", b""),
        LoadError::Memory => (b"out of memory", b""),
        LoadError::Format(problem) => (problem.text().as_bytes(), b""),
        LoadError::Undefined(name) => (b"undefined symbol ", name),
        LoadError::UnsupportedSymbol(name) => (b"unsupported symbol type (IFUNC) for ", name),
        LoadError::UnsupportedRelocation(_) => (b"unsupported relocation type", b""),
    }
}

struct Loaded {
    object: Object,
    dependencies: Vec<usize>,
    references: usize,
    global: bool,
    started: bool,
}

struct Registry {
    loaded: Vec<Loaded>,
    finalizers_armed: bool,
}

static REGISTRY: AtomicPtr<Mutex<Registry>> = AtomicPtr::new(ptr::null_mut());

fn registry() -> Option<&'static Mutex<Registry>> {
    crate::state::lazy(&REGISTRY, || Registry {
        loaded: Vec::new(),
        finalizers_armed: false,
    })
    .ok()
}

fn program() -> *mut c_void {
    (&raw const PROGRAM).cast_mut().cast()
}

fn handle_of(index: usize) -> *mut c_void {
    (HANDLE_BASE + index * HANDLE_STEP) as *mut c_void
}

fn index_of(handle: *mut c_void) -> Option<usize> {
    let raw = (handle as usize).checked_sub(HANDLE_BASE)?;
    raw.is_multiple_of(HANDLE_STEP).then_some(raw / HANDLE_STEP)
}

fn provided_by_program(name: &[u8]) -> bool {
    PROVIDED.iter().any(|lib| {
        name.strip_prefix(*lib)
            .is_some_and(|rest| rest.is_empty() || rest[0] == b'.')
    })
}

fn candidates(name: &[u8]) -> Vec<CString> {
    if name.contains(&b'/') {
        return CString::new(name).into_iter().collect();
    }
    let mut directories: Vec<Vec<u8>> = Vec::new();
    if crate::cred::issetugid() == 0
        && let Some(list) = crate::env::value(b"LD_LIBRARY_PATH")
    {
        directories.extend(list.split(|&b| b == b':').filter(|d| !d.is_empty()).map(<[u8]>::to_vec));
    }
    directories.extend(SEARCH_PATH.iter().map(|d| d.as_bytes().to_vec()));
    directories
        .into_iter()
        .filter_map(|mut d| {
            d.push(b'/');
            d.extend_from_slice(name);
            CString::new(d).ok()
        })
        .collect()
}

impl Registry {
    fn find(&self, path: &[u8], name: &[u8]) -> Option<usize> {
        self.loaded.iter().position(|l| {
            let soname = l.object.dynamic.soname.and_then(|s| l.object.string(s));
            l.object.path.strip_suffix(&[0]) == Some(path) || soname == Some(name)
        })
    }

    fn open(&mut self, name: &[u8], fresh: &mut Vec<usize>) -> Result<usize, (LoadError, Vec<u8>)> {
        for path in candidates(name) {
            if let Some(index) = self.find(path.as_bytes(), name) {
                return Ok(index);
            }
            match Object::load(&path) {
                Ok(object) => return self.adopt(object, fresh),
                Err(LoadError::Open) => continue,
                Err(e) => return Err((e, path.into_bytes())),
            }
        }
        Err((LoadError::Open, name.to_vec()))
    }

    fn adopt(&mut self, object: Object, fresh: &mut Vec<usize>) -> Result<usize, (LoadError, Vec<u8>)> {
        let needed: Vec<Vec<u8>> = object
            .dynamic
            .needed
            .iter()
            .filter_map(|&n| object.string(n))
            .filter(|n| !provided_by_program(n))
            .map(<[u8]>::to_vec)
            .collect();
        let index = self.loaded.len();
        if index + FIRST_LOADED_MODULE > MAX_MODULE {
            object.unmap();
            return Err((LoadError::Memory, Vec::new()));
        }
        self.loaded.push(Loaded {
            object,
            dependencies: Vec::new(),
            references: 0,
            global: false,
            started: false,
        });
        fresh.push(index);
        for name in needed {
            let dependency = self.open(&name, fresh)?;
            self.loaded[index].dependencies.push(dependency);
        }
        Ok(index)
    }

    fn open_program(&mut self, path: &CStr, fresh: &mut Vec<usize>) -> Result<usize, (LoadError, Vec<u8>)> {
        let object = Object::load(path).map_err(|e| (e, path.to_bytes().to_vec()))?;
        self.adopt(object, fresh)
    }

    fn group(&self, root: usize) -> Vec<usize> {
        let mut order = alloc::vec![root];
        let mut at = 0;
        while at < order.len() {
            for &d in &self.loaded[order[at]].dependencies {
                if !order.contains(&d) {
                    order.push(d);
                }
            }
            at += 1;
        }
        order
    }

    fn definition_in(&self, index: usize, name: &[u8]) -> Option<Definition> {
        let symbols = &self.loaded[index].object.symbols;
        symbols
            .find(name)
            .map(|s| symbols.definition(&s, index + FIRST_LOADED_MODULE))
    }

    fn resolve(&self, scope: &[usize], name: &[u8]) -> Option<Definition> {
        let globals = (0..self.loaded.len()).filter(|&i| self.loaded[i].global);
        program::find(name)
            .or_else(|| {
                globals
                    .chain(scope.iter().copied())
                    .find_map(|i| self.definition_in(i, name))
            })
            .or_else(|| {
                (name == THREAD_ADDRESS).then_some(Definition::Address(threads::__tls_get_addr as *const () as usize))
            })
    }

    fn link(&self, fresh: &[usize]) -> Result<(), (LoadError, Vec<u8>)> {
        for &index in fresh {
            let scope = self.group(index);
            let object = &self.loaded[index].object;
            let resolve = |name: &[u8]| self.resolve(&scope, name);
            object
                .relocate(index + FIRST_LOADED_MODULE, &resolve)
                .and_then(|()| object.seal())
                .map_err(|e| (e, object.path.clone()))?;
        }
        Ok(())
    }

    fn forget(&mut self, fresh: &[usize]) {
        let first = fresh.iter().copied().min().unwrap_or(self.loaded.len());
        for loaded in self.loaded.drain(first..) {
            loaded.object.unmap();
        }
    }

    fn start_order(&mut self, root: usize) -> Vec<usize> {
        let mut order = Vec::new();
        let mut stack = alloc::vec![(root, false)];
        while let Some((index, expanded)) = stack.pop() {
            if expanded {
                order.push(index);
                continue;
            }
            if self.loaded[index].started {
                continue;
            }
            self.loaded[index].started = true;
            stack.push((index, true));
            stack.extend(self.loaded[index].dependencies.iter().rev().map(|&d| (d, false)));
        }
        order
    }
}

type Routine = extern "C" fn();

fn routine(address: usize) -> Option<Routine> {
    (address != 0 && address != usize::MAX).then(|| unsafe { core::mem::transmute::<usize, Routine>(address) })
}

fn array_routines(object: &Object, table: elf::Table) -> Vec<Routine> {
    table
        .entries(core::mem::size_of::<usize>())
        .filter_map(|at| object.region.word(at).and_then(|w| routine(w as usize)))
        .collect()
}

fn initializers(registry: &Registry, order: &[usize]) -> Vec<Routine> {
    let mut run = Vec::new();
    for &index in order {
        let object = &registry.loaded[index].object;
        run.extend(object.dynamic.init.and_then(routine));
        run.extend(array_routines(object, object.dynamic.init_array));
    }
    run
}

extern "C" fn run_finalizers() {
    let Some(lock) = registry() else {
        return;
    };
    let pending: Vec<Routine> = {
        let registry = lock.lock();
        registry
            .loaded
            .iter()
            .rev()
            .filter(|l| l.started)
            .flat_map(|l| {
                let object = &l.object;
                let mut run = array_routines(object, object.dynamic.fini_array);
                run.reverse();
                run.extend(object.dynamic.fini.and_then(routine));
                run
            })
            .collect()
    };
    for finish in pending {
        finish();
    }
}

fn open(name: &[u8], mode: c_int) -> Result<*mut c_void, (LoadError, Vec<u8>)> {
    let lock = registry().ok_or((LoadError::Memory, Vec::new()))?;
    let (root, starting) = {
        let mut registry = lock.lock();
        let mut fresh = Vec::new();
        let opened = registry.open(name, &mut fresh);
        let linked = opened.and_then(|root| registry.link(&fresh).map(|()| root));
        let root = match linked {
            Ok(root) => root,
            Err(e) => {
                registry.forget(&fresh);
                return Err(e);
            }
        };
        registry.loaded[root].references += 1;
        if mode & RTLD_GLOBAL != 0 {
            for index in registry.group(root) {
                registry.loaded[index].global = true;
            }
        }
        if !registry.finalizers_armed && !fresh.is_empty() {
            registry.finalizers_armed = crate::stdlib::atexit(run_finalizers) == 0;
        }
        let order = registry.start_order(root);
        (root, initializers(&registry, &order))
    };
    for start in starting {
        start();
    }
    Ok(handle_of(root))
}

struct Reserve {
    start: *mut u8,
    bytes: usize,
}

fn load_program(path: &CStr, reserve: Reserve) -> Result<usize, (LoadError, Vec<u8>)> {
    let shown = || path.to_bytes().to_vec();
    let lock = registry().ok_or_else(|| (LoadError::Memory, shown()))?;
    let (entry, starting) = {
        let mut registry = lock.lock();
        let mut fresh = Vec::new();
        let root = registry.open_program(path, &mut fresh)?;
        let thread_data = registry.loaded[root].object.thread_template.take();
        registry.link(&fresh)?;
        if let Some(template) = thread_data {
            unsafe { hxrt::tls::adopt_program_data(template.static_data(), reserve.start, reserve.bytes) }
                .map_err(|_| (LoadError::Format(elf::Problem::ThreadStorage), shown()))?;
        }
        let entry = registry.loaded[root]
            .object
            .entry
            .ok_or_else(|| (LoadError::Format(elf::Problem::NoEntry), shown()))?;
        for index in registry.group(root) {
            registry.loaded[index].global = true;
        }
        registry.finalizers_armed = crate::stdlib::atexit(run_finalizers) == 0;
        let order = registry.start_order(root);
        (entry, initializers(&registry, &order))
    };
    for start in starting {
        start();
    }
    Ok(entry)
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn __ld_hamix_load(path: *const c_char, reserve: *mut u8, bytes: usize) -> *const c_void {
    let path = unsafe { CStr::from_ptr(path) };
    match load_program(path, Reserve { start: reserve, bytes }) {
        Ok(entry) => entry as *const c_void,
        Err((e, at)) => {
            let (what, detail) = describe(&e);
            fail(&[&at, b": ", what, detail], ptr::null())
        }
    }
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn dlopen(path: *const c_char, mode: c_int) -> *mut c_void {
    if mode & !MODES != 0 || mode & (RTLD_LAZY | RTLD_NOW) == 0 {
        return fail(&[b"dlopen: invalid mode"], ptr::null_mut());
    }
    if path.is_null() {
        return program();
    }
    let name = unsafe { CStr::from_ptr(path) }.to_bytes();
    match open(name, mode) {
        Ok(handle) => handle,
        Err((e, at)) => {
            let (what, detail) = describe(&e);
            let shown = if at.is_empty() {
                name
            } else {
                at.strip_suffix(&[0]).unwrap_or(&at)
            };
            fail(&[b"dlopen: ", shown, b": ", what, detail], ptr::null_mut())
        }
    }
}

fn lookup(handle: *mut c_void, name: &[u8]) -> Option<Definition> {
    let registry = registry()?.lock();
    if handle == program() || handle as usize == DEFAULT_HANDLE {
        return registry.resolve(&[], name);
    }
    let index = index_of(handle).filter(|&i| i < registry.loaded.len())?;
    registry
        .group(index)
        .into_iter()
        .find_map(|i| registry.definition_in(i, name))
}

fn valid(handle: *mut c_void) -> bool {
    if handle == program() || handle as usize == DEFAULT_HANDLE {
        return true;
    }
    let count = registry().map_or(0, |r| r.lock().loaded.len());
    index_of(handle).is_some_and(|i| i < count)
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn dlsym(handle: *mut c_void, name: *const c_char) -> *mut c_void {
    if name.is_null() || !valid(handle) {
        return fail(&[b"dlsym: invalid handle or name"], ptr::null_mut());
    }
    let name = unsafe { CStr::from_ptr(name) }.to_bytes();
    match lookup(handle, name) {
        Some(Definition::Address(address)) => address as *mut c_void,
        Some(Definition::ThreadLocal(variable)) => variable.address() as *mut c_void,
        None => fail(&[b"dlsym: symbol not found: ", name], ptr::null_mut()),
    }
}

#[unsafe(no_mangle)]
pub extern "C" fn dlclose(handle: *mut c_void) -> c_int {
    if handle == program() {
        return 0;
    }
    let Some(lock) = registry() else {
        return fail(&[b"dlclose: invalid handle"], -1);
    };
    let mut registry = lock.lock();
    let loaded = index_of(handle).and_then(|i| registry.loaded.get_mut(i));
    match loaded {
        Some(l) if l.references > 0 => {
            l.references -= 1;
            0
        }
        _ => fail(&[b"dlclose: invalid handle"], -1),
    }
}

#[unsafe(no_mangle)]
pub extern "C" fn dlerror() -> *mut c_char {
    match PENDING.replace(false) {
        true => MESSAGE.get().cast(),
        false => ptr::null_mut(),
    }
}

#[repr(C)]
pub struct DlInfo {
    pub dli_fname: *const c_char,
    pub dli_fbase: *mut c_void,
    pub dli_sname: *const c_char,
    pub dli_saddr: *mut c_void,
}

fn nearest(symbols: &elf::Symbols, address: usize) -> Option<(usize, &'static [u8])> {
    (1..symbols.count())
        .filter_map(|i| symbols.symbol(i))
        .filter(|s| s.defined() && s.binding() != elf::STB_LOCAL && s.kind() != elf::STT_TLS)
        .map(|s| (symbols.address(&s), s.name))
        .filter(|&(at, _)| at <= address)
        .max_by_key(|&(at, _)| at)
        .and_then(|(at, name)| Some((at, symbols.name(name)?)))
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn dladdr(address: *const c_void, info: *mut DlInfo) -> c_int {
    if info.is_null() {
        return 0;
    }
    let address = address as usize;
    let found = registry().and_then(|lock| {
        let registry = lock.lock();
        registry
            .loaded
            .iter()
            .find(|l| l.object.contains(address))
            .map(|l| (l.object.path.as_ptr(), l.object.region.start, l.object.symbols))
    });
    let (name, base, symbols) = match found.or_else(|| program::describe(address)) {
        Some(found) => found,
        None => return fail(&[b"dladdr: the address belongs to no loaded object"], 0),
    };
    let symbol = nearest(&symbols, address);
    unsafe {
        *info = DlInfo {
            dli_fname: name.cast(),
            dli_fbase: base as *mut c_void,
            dli_sname: symbol.map_or(ptr::null(), |(_, n)| n.as_ptr().cast()),
            dli_saddr: symbol.map_or(ptr::null_mut(), |(at, _)| at as *mut c_void),
        };
    }
    1
}

fn thread_template(index: usize) -> Option<Template> {
    registry()?.lock().loaded.get(index)?.object.thread_template
}

pub(crate) fn loaded_images() -> Vec<PhdrInfo> {
    let Some(lock) = crate::state::created(&REGISTRY) else {
        return Vec::new();
    };
    let registry = lock.lock();
    let adds = 1 + registry.loaded.len() as u64;
    let info = |(index, l): (usize, &Loaded)| PhdrInfo {
        address: l.object.bias,
        name: l.object.path.as_ptr().cast(),
        headers: l.object.headers.as_ptr(),
        count: l.object.headers.len() as u16,
        adds,
        subs: 0,
        tls_module: l.object.thread_template.map_or(0, |_| index + FIRST_LOADED_MODULE),
        tls_data: ptr::null_mut(),
    };
    registry.loaded.iter().enumerate().map(info).collect()
}

pub(crate) fn is_quiet() -> bool {
    crate::state::created(&REGISTRY).is_none_or(Mutex::is_free)
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn dlfunc(handle: *mut c_void, name: *const c_char) -> *mut c_void {
    unsafe { dlsym(handle, name) }
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn dlvsym(handle: *mut c_void, name: *const c_char, _version: *const c_char) -> *mut c_void {
    unsafe { dlsym(handle, name) }
}
