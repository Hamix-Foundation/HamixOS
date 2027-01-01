use core::ffi::{c_char, c_int, c_long};

use hxrt::space::PAGE_SIZE;

use crate::errno::{self, EINVAL, Errno};
use crate::state;

const POSIX_VERSION: c_long = 200_809;
const NO_LIMIT: c_long = -1;
const GROUPS_MAX: c_long = 16;

const CHILD_MAX: c_int = 2;
const OPEN_MAX: c_int = 5;
const NPROCESSORS_CONF: c_int = 57;
const NPROCESSORS_ONLN: c_int = 58;
const PHYS_PAGES: c_int = 121;
const AVPHYS_PAGES: c_int = 122;

const FIXED: &[(c_int, c_long)] = &[
    (1, crate::spawn::ARG_MAX as c_long),
    (3, crate::resource::CLK_TCK as c_long),
    (4, GROUPS_MAX),
    (6, 1),
    (7, 1),
    (8, POSIX_VERSION),
    (9, 99),
    (10, 2048),
    (11, 99),
    (12, 1000),
    (13, 2),
    (14, 32),
    (15, 2048),
    (16, 255),
    (17, POSIX_VERSION),
    (18, POSIX_VERSION),
    (19, NO_LIMIT),
    (20, 1),
    (21, NO_LIMIT),
    (22, NO_LIMIT),
    (23, NO_LIMIT),
    (24, NO_LIMIT),
    (25, NO_LIMIT),
    (26, 256),
    (27, 255),
    (28, POSIX_VERSION),
    (29, POSIX_VERSION),
    (30, POSIX_VERSION),
    (31, POSIX_VERSION),
    (32, POSIX_VERSION),
    (33, POSIX_VERSION),
    (34, NO_LIMIT),
    (35, NO_LIMIT),
    (36, NO_LIMIT),
    (37, POSIX_VERSION),
    (38, POSIX_VERSION),
    (39, POSIX_VERSION),
    (40, POSIX_VERSION),
    (41, POSIX_VERSION),
    (42, 1024),
    (43, NO_LIMIT),
    (44, 0),
    (45, c_int::MAX as c_long),
    (46, NO_LIMIT),
    (47, PAGE_SIZE as c_long),
    (48, 0),
    (49, NO_LIMIT),
    (50, c_int::MAX as c_long),
    (51, 1),
    (52, crate::timer::TIMER_MAX as c_long),
    (56, 1024),
    (59, NO_LIMIT),
    (60, NO_LIMIT),
    (61, NO_LIMIT),
    (62, NO_LIMIT),
    (63, NO_LIMIT),
    (64, NO_LIMIT),
    (65, POSIX_VERSION),
    (66, POSIX_VERSION),
    (67, POSIX_VERSION),
    (68, POSIX_VERSION),
    (69, 1),
    (70, NO_LIMIT),
    (71, NO_LIMIT),
    (72, 255),
    (73, 33),
    (74, POSIX_VERSION),
    (75, crate::mqueue::MQ_PRIO_MAX as c_long),
    (76, POSIX_VERSION),
    (77, 1),
    (78, 1),
    (79, POSIX_VERSION),
    (80, POSIX_VERSION),
    (81, NO_LIMIT),
    (82, POSIX_VERSION),
    (83, POSIX_VERSION),
    (84, POSIX_VERSION),
    (85, 4),
    (86, crate::pthread::PTHREAD_KEYS_MAX as c_long),
    (87, NO_LIMIT),
    (88, NO_LIMIT),
    (89, NO_LIMIT),
    (90, POSIX_VERSION),
    (91, POSIX_VERSION),
    (92, NO_LIMIT),
    (93, 16384),
    (94, NO_LIMIT),
    (95, POSIX_VERSION),
    (96, POSIX_VERSION),
    (97, NO_LIMIT),
    (98, NO_LIMIT),
    (99, NO_LIMIT),
    (100, NO_LIMIT),
    (101, 32),
    (102, NO_LIMIT),
    (103, NO_LIMIT),
    (104, NO_LIMIT),
    (105, 1),
    (106, NO_LIMIT),
    (107, 32),
    (108, 1),
    (109, NO_LIMIT),
    (110, NO_LIMIT),
    (111, NO_LIMIT),
    (112, NO_LIMIT),
    (113, 1),
    (114, NO_LIMIT),
    (115, NO_LIMIT),
    (116, NO_LIMIT),
    (117, NO_LIMIT),
    (118, NO_LIMIT),
    (119, NO_LIMIT),
    (120, 32),
    (123, NO_LIMIT),
    (124, NO_LIMIT),
    (125, NO_LIMIT),
    (126, NO_LIMIT),
    (127, NO_LIMIT),
    (128, NO_LIMIT),
    (129, NO_LIMIT),
    (130, NO_LIMIT),
];

const PATH: c_int = 1;
const V7_ENVIRONMENT: c_int = 2;
const LP64_CFLAGS: c_int = 3;
const LP64_LDFLAGS: c_int = 4;
const LP64_LIBS: c_int = 5;
const WIDTH_RESTRICTED_ENVIRONMENTS: c_int = 6;
const OTHER_ENVIRONMENTS: core::ops::RangeInclusive<c_int> = 7..=17;

fn count(value: usize) -> c_long {
    c_long::try_from(value).unwrap_or(c_long::MAX)
}

fn memory_pages(unused_only: bool) -> Result<c_long, Errno> {
    let system = crate::sysctl::system()?;
    let bytes = match unused_only {
        false => system.memory_total,
        true => system.memory_total.saturating_sub(system.memory_used),
    };
    Ok(c_long::try_from(bytes / PAGE_SIZE as u64).unwrap_or(c_long::MAX))
}

fn value(name: c_int) -> Result<c_long, Errno> {
    match name {
        CHILD_MAX => Ok(crate::resource::process_limit()),
        OPEN_MAX => Ok(count(state::lock().map_or(state::OPEN_MAX, |s| s.open_limit))),
        NPROCESSORS_CONF | NPROCESSORS_ONLN => Ok(count(hxrt::space::cpus())),
        PHYS_PAGES => memory_pages(false),
        AVPHYS_PAGES => memory_pages(true),
        _ => {
            let at = FIXED.binary_search_by_key(&name, |&(known, _)| known);
            at.map(|at| FIXED[at].1).map_err(|_| Errno(EINVAL))
        }
    }
}

#[unsafe(no_mangle)]
pub extern "C" fn sysconf(name: c_int) -> c_long {
    value(name).unwrap_or_else(|e| {
        errno::set(e);
        NO_LIMIT
    })
}

fn text(name: c_int) -> Option<&'static [u8]> {
    match name {
        PATH => Some(b"/bin:/usr/bin"),
        V7_ENVIRONMENT => Some(b"POSIXLY_CORRECT=1"),
        LP64_CFLAGS | LP64_LDFLAGS | LP64_LIBS => Some(b""),
        _ if OTHER_ENVIRONMENTS.contains(&name) => Some(b""),
        WIDTH_RESTRICTED_ENVIRONMENTS => Some(b"POSIX_V7_LP64_OFF64"),
        _ => None,
    }
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn confstr(name: c_int, buf: *mut c_char, size: usize) -> usize {
    let Some(value) = text(name) else {
        errno::set(Errno(EINVAL));
        return 0;
    };
    if size > 0 && !buf.is_null() {
        let n = value.len().min(size - 1);
        unsafe {
            core::ptr::copy_nonoverlapping(value.as_ptr(), buf.cast::<u8>(), n);
            *buf.add(n) = 0;
        }
    }
    value.len() + 1
}
