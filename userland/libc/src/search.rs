use core::ffi::{CStr, c_char, c_int, c_void};
use core::ptr::{self, null_mut};

use crate::errno::{self, EINVAL, ENOMEM, ESRCH, Errno};
use crate::malloc::{calloc, free, malloc};

type Compare = extern "C" fn(*const c_void, *const c_void) -> c_int;
type Visit = extern "C" fn(*const c_void, c_int, c_int);
type VisitWith = extern "C" fn(*const c_void, c_int, *mut c_void);
type Release = extern "C" fn(*mut c_void);

const PREORDER: c_int = 0;
const POSTORDER: c_int = 1;
const ENDORDER: c_int = 2;
const LEAF: c_int = 3;

#[repr(C)]
pub struct Node {
    key: *const c_void,
    children: [*mut Node; 2],
    height: c_int,
}

const LEFT: usize = 0;
const RIGHT: usize = 1;

fn height(node: *mut Node) -> c_int {
    unsafe { node.as_ref() }.map_or(0, |n| n.height)
}

unsafe fn measure(node: *mut Node) {
    unsafe {
        let [left, right] = (*node).children;
        (*node).height = 1 + height(left).max(height(right));
    }
}

unsafe fn rotate(link: *mut *mut Node, down: usize) {
    unsafe {
        let old = *link;
        let raised = (*old).children[1 - down];
        (*old).children[1 - down] = (*raised).children[down];
        (*raised).children[down] = old;
        measure(old);
        measure(raised);
        *link = raised;
    }
}

unsafe fn balance(link: *mut *mut Node) {
    unsafe {
        let node = *link;
        if node.is_null() {
            return;
        }
        measure(node);
        let [left, right] = (*node).children;
        let heavy = match height(left) - height(right) {
            2 => LEFT,
            -2 => RIGHT,
            _ => return,
        };
        let child = (*node).children[heavy];
        if height((*child).children[1 - heavy]) > height((*child).children[heavy]) {
            rotate(&raw mut (*node).children[heavy], heavy);
        }
        rotate(link, 1 - heavy);
    }
}

fn side(order: c_int) -> usize {
    if order < 0 { LEFT } else { RIGHT }
}

unsafe fn insert(link: *mut *mut Node, key: *const c_void, compare: Compare) -> *mut Node {
    unsafe {
        let node = *link;
        if node.is_null() {
            let fresh = malloc(size_of::<Node>()).cast::<Node>();
            if !fresh.is_null() {
                fresh.write(Node {
                    key,
                    children: [null_mut(); 2],
                    height: 1,
                });
                *link = fresh;
            }
            return fresh;
        }
        let order = compare(key, (*node).key);
        if order == 0 {
            return node;
        }
        let found = insert(&raw mut (*node).children[side(order)], key, compare);
        balance(link);
        found
    }
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn tsearch(key: *const c_void, root: *mut *mut Node, compare: Compare) -> *mut Node {
    if root.is_null() {
        return null_mut();
    }
    unsafe { insert(root, key, compare) }
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn tfind(key: *const c_void, root: *const *mut Node, compare: Compare) -> *mut Node {
    if root.is_null() {
        return null_mut();
    }
    let mut node = unsafe { *root };
    while let Some(n) = unsafe { node.as_ref() } {
        match compare(key, n.key) {
            0 => return node,
            order => node = n.children[side(order)],
        }
    }
    null_mut()
}

unsafe fn detach_first(link: *mut *mut Node) -> *mut Node {
    unsafe {
        let node = *link;
        if (*node).children[LEFT].is_null() {
            *link = (*node).children[RIGHT];
            return node;
        }
        let first = detach_first(&raw mut (*node).children[LEFT]);
        balance(link);
        first
    }
}

unsafe fn remove(link: *mut *mut Node, key: *const c_void, compare: Compare) -> bool {
    unsafe {
        let node = *link;
        if node.is_null() {
            return false;
        }
        let order = compare(key, (*node).key);
        if order != 0 {
            let removed = remove(&raw mut (*node).children[side(order)], key, compare);
            balance(link);
            return removed;
        }
        let [left, right] = (*node).children;
        *link = match (left.is_null(), right.is_null()) {
            (_, true) => left,
            (true, false) => right,
            (false, false) => {
                let successor = detach_first(&raw mut (*node).children[RIGHT]);
                (*successor).children = (*node).children;
                successor
            }
        };
        balance(link);
        free(node.cast());
        true
    }
}

unsafe fn parent_of(root: *mut *mut Node, key: *const c_void, compare: Compare) -> *mut Node {
    let mut parent = root.cast::<Node>();
    let mut node = unsafe { *root };
    while let Some(n) = unsafe { node.as_ref() } {
        match compare(key, n.key) {
            0 => return parent,
            order => {
                parent = node;
                node = n.children[side(order)];
            }
        }
    }
    null_mut()
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn tdelete(key: *const c_void, root: *mut *mut Node, compare: Compare) -> *mut Node {
    if root.is_null() {
        return null_mut();
    }
    unsafe {
        let parent = parent_of(root, key, compare);
        remove(root, key, compare);
        parent
    }
}

unsafe fn walk(node: *const Node, visit: &mut impl FnMut(*const c_void, c_int, c_int), level: c_int) {
    let Some(n) = (unsafe { node.as_ref() }) else {
        return;
    };
    let at = node.cast::<c_void>();
    if n.children == [null_mut(); 2] {
        return visit(at, LEAF, level);
    }
    visit(at, PREORDER, level);
    unsafe { walk(n.children[LEFT], visit, level + 1) };
    visit(at, POSTORDER, level);
    unsafe { walk(n.children[RIGHT], visit, level + 1) };
    visit(at, ENDORDER, level);
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn twalk(root: *const Node, visit: Visit) {
    unsafe { walk(root, &mut |at, order, level| visit(at, order, level), 0) }
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn twalk_r(root: *const Node, visit: VisitWith, context: *mut c_void) {
    unsafe { walk(root, &mut |at, order, _| visit(at, order, context), 0) }
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn tdestroy(root: *mut Node, release: Release) {
    if root.is_null() {
        return;
    }
    unsafe {
        let [left, right] = (*root).children;
        tdestroy(left, release);
        tdestroy(right, release);
        release((*root).key.cast_mut());
        free(root.cast());
    }
}

unsafe fn linear(key: *const c_void, base: *const c_void, count: usize, width: usize, compare: Compare) -> *mut c_void {
    (0..count)
        .map(|i| base.wrapping_byte_add(i * width))
        .find(|&element| compare(key, element) == 0)
        .map_or(null_mut(), <*const c_void>::cast_mut)
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn lfind(
    key: *const c_void,
    base: *const c_void,
    count: *const usize,
    width: usize,
    compare: Compare,
) -> *mut c_void {
    unsafe { linear(key, base, *count, width, compare) }
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn lsearch(
    key: *const c_void,
    base: *mut c_void,
    count: *mut usize,
    width: usize,
    compare: Compare,
) -> *mut c_void {
    unsafe {
        let found = linear(key, base, *count, width, compare);
        if !found.is_null() {
            return found;
        }
        let end = base.byte_add(*count * width);
        ptr::copy_nonoverlapping(key.cast::<u8>(), end.cast::<u8>(), width);
        *count += 1;
        end
    }
}

#[repr(C)]
pub struct Queued {
    next: *mut Queued,
    previous: *mut Queued,
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn insque(element: *mut Queued, after: *mut Queued) {
    unsafe {
        let next = match after.is_null() {
            true => null_mut(),
            false => core::mem::replace(&mut (*after).next, element),
        };
        element.write(Queued { next, previous: after });
        if !next.is_null() {
            (*next).previous = element;
        }
    }
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn remque(element: *mut Queued) {
    unsafe {
        let Queued { next, previous } = element.read();
        if !next.is_null() {
            (*next).previous = previous;
        }
        if !previous.is_null() {
            (*previous).next = next;
        }
    }
}

#[repr(C)]
#[derive(Clone, Copy)]
pub struct Entry {
    key: *mut c_char,
    data: *mut c_void,
}

#[repr(C)]
pub struct HashTable {
    entries: *mut Entry,
    capacity: usize,
    used: usize,
}

const FIND: c_int = 0;
const ENTER: c_int = 1;
const SMALLEST_TABLE: usize = 16;
const FNV_OFFSET: usize = 0xcbf2_9ce4_8422_2325;
const FNV_PRIME: usize = 0x100_0000_01b3;

fn hash(key: &CStr) -> usize {
    key.to_bytes()
        .iter()
        .fold(FNV_OFFSET, |h, &b| (h ^ usize::from(b)).wrapping_mul(FNV_PRIME))
}

fn allocate(capacity: usize) -> Result<*mut Entry, Errno> {
    let entries = calloc(capacity, size_of::<Entry>()).cast::<Entry>();
    match entries.is_null() {
        true => Err(Errno(ENOMEM)),
        false => Ok(entries),
    }
}

impl HashTable {
    fn slot(&self, key: &CStr) -> *mut Entry {
        let mask = self.capacity - 1;
        let mut index = hash(key) & mask;
        loop {
            let entry = unsafe { self.entries.add(index) };
            let present = unsafe { (*entry).key };
            if present.is_null() || unsafe { CStr::from_ptr(present) } == key {
                return entry;
            }
            index = (index + 1) & mask;
        }
    }

    fn grow(&mut self) -> Result<(), Errno> {
        let larger = Self {
            entries: allocate(self.capacity * 2)?,
            capacity: self.capacity * 2,
            used: self.used,
        };
        for i in 0..self.capacity {
            let entry = unsafe { self.entries.add(i).read() };
            if !entry.key.is_null() {
                unsafe { larger.slot(CStr::from_ptr(entry.key)).write(entry) };
            }
        }
        unsafe { free(self.entries.cast()) };
        *self = larger;
        Ok(())
    }

    fn search(&mut self, item: Entry, action: c_int) -> Result<*mut Entry, Errno> {
        if self.entries.is_null() || item.key.is_null() || !matches!(action, FIND | ENTER) {
            return Err(Errno(EINVAL));
        }
        let key = unsafe { CStr::from_ptr(item.key) };
        let found = self.slot(key);
        if unsafe { !(*found).key.is_null() } {
            return Ok(found);
        }
        if action == FIND {
            return Err(Errno(ESRCH));
        }
        if (self.used + 1) * 4 > self.capacity * 3 {
            self.grow()?;
        }
        let place = self.slot(key);
        unsafe { place.write(item) };
        self.used += 1;
        Ok(place)
    }
}

static mut TABLE: HashTable = HashTable {
    entries: null_mut(),
    capacity: 0,
    used: 0,
};

#[unsafe(no_mangle)]
pub unsafe extern "C" fn hcreate_r(count: usize, table: *mut HashTable) -> c_int {
    let made = match unsafe { table.as_mut() } {
        Some(t) if t.entries.is_null() => count
            .checked_mul(4)
            .and_then(|n| (n / 3 + 1).max(SMALLEST_TABLE).checked_next_power_of_two())
            .ok_or(Errno(ENOMEM))
            .and_then(|capacity| Ok((allocate(capacity)?, capacity)))
            .map(|(entries, capacity)| {
                *t = HashTable {
                    entries,
                    capacity,
                    used: 0,
                };
            }),
        _ => Err(Errno(EINVAL)),
    };
    made.map_or_else(
        |e| {
            errno::set(e);
            0
        },
        |()| 1,
    )
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn hdestroy_r(table: *mut HashTable) {
    if let Some(t) = unsafe { table.as_mut() } {
        unsafe { free(t.entries.cast()) };
        *t = HashTable {
            entries: null_mut(),
            capacity: 0,
            used: 0,
        };
    }
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn hsearch_r(item: Entry, action: c_int, found: *mut *mut Entry, table: *mut HashTable) -> c_int {
    let searched = match unsafe { table.as_mut() } {
        Some(t) => t.search(item, action),
        None => Err(Errno(EINVAL)),
    };
    let (entry, ok) = match searched {
        Ok(entry) => (entry, 1),
        Err(e) => {
            errno::set(e);
            (null_mut(), 0)
        }
    };
    if !found.is_null() {
        unsafe { found.write(entry) };
    }
    ok
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn hcreate(count: usize) -> c_int {
    unsafe { hcreate_r(count, &raw mut TABLE) }
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn hdestroy() {
    unsafe { hdestroy_r(&raw mut TABLE) }
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn hsearch(item: Entry, action: c_int) -> *mut Entry {
    let mut found = null_mut();
    unsafe { hsearch_r(item, action, &raw mut found, &raw mut TABLE) };
    found
}
