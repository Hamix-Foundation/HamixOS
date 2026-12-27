#[cfg(target_os = "linux")]
mod filter {
    use std::ffi::{c_int, c_long, c_ulong, c_ushort, c_void};
    use std::fs::File;
    use std::io;
    use std::os::fd::{AsRawFd, FromRawFd, OwnedFd};

    #[repr(C)]
    struct Instruction {
        code: u16,
        yes: u8,
        no: u8,
        value: u32,
    }

    #[repr(C)]
    struct Program {
        length: c_ushort,
        code: *const Instruction,
    }

    unsafe extern "C" {
        fn prctl(option: c_int, ...) -> c_int;
        fn syscall(number: c_long, ...) -> c_long;
    }

    const PR_SET_NO_NEW_PRIVS: c_int = 38;
    const PR_SET_DUMPABLE: c_int = 4;
    const SET_MODE_FILTER: c_ulong = 1;
    const ALL_THREADS: c_ulong = 1;
    const LOAD: u16 = 0x20;
    const EQUAL: u16 = 0x15;
    const AT_LEAST: u16 = 0x35;
    const ANY_BIT: u16 = 0x45;
    const RETURN: u16 = 0x06;
    const ALLOW: u32 = 0x7fff_0000;
    const REFUSE: u32 = 0x0005_0000 | 1;
    const KILL: u32 = 0x8000_0000;
    const NUMBER: u32 = 0;
    const MACHINE: u32 = 4;
    const ARGUMENTS: u32 = 16;
    const CLONE_THREAD: u32 = 0x10000;
    const WRITES: u32 = 0o3 | 0o100 | 0o1000 | 0o2000;

    #[cfg(target_arch = "x86_64")]
    mod numbers {
        pub const MACHINE: u32 = 0xc000_003e;
        pub const SECCOMP: i64 = 317;
        pub const CLONE: u32 = 56;
        pub const CLONE3: u32 = 435;
        pub const OPENAT: u32 = 257;
        pub const OPEN: Option<u32> = Some(2);
        pub const FIRST_FOREIGN: u32 = 0x4000_0000;
        pub const REFUSED: &[u32] = &[
            41, 42, 43, 49, 50, 53, 57, 58, 59, 62, 76, 82, 83, 84, 85, 86, 87, 88, 90, 92, 94, 101, 133, 155, 161,
            165, 166, 169, 175, 176, 188, 189, 200, 234, 246, 248, 249, 250, 258, 259, 260, 263, 264, 265, 266, 268,
            272, 288, 298, 304, 308, 310, 311, 312, 313, 316, 320, 321, 322, 323, 424, 425, 426, 427, 428, 429, 430,
            431, 432, 433, 434, 437, 438, 442, 452,
        ];
    }

    #[cfg(target_arch = "aarch64")]
    mod numbers {
        pub const MACHINE: u32 = 0xc000_00b7;
        pub const SECCOMP: i64 = 277;
        pub const CLONE: u32 = 220;
        pub const CLONE3: u32 = 435;
        pub const OPENAT: u32 = 56;
        pub const OPEN: Option<u32> = None;
        pub const FIRST_FOREIGN: u32 = 0x4000_0000;
        pub const REFUSED: &[u32] = &[
            5, 6, 7, 14, 15, 16, 33, 34, 35, 36, 37, 38, 39, 40, 41, 45, 51, 52, 53, 54, 55, 97, 104, 105, 106, 117,
            129, 130, 131, 142, 198, 199, 200, 201, 202, 203, 217, 218, 219, 221, 224, 225, 240, 241, 242, 268, 270,
            271, 272, 273, 276, 280, 281, 282, 424, 425, 426, 427, 428, 429, 430, 431, 432, 433, 434, 437, 438, 442,
            452,
        ];
    }

    #[repr(C)]
    struct Handled {
        files: u64,
    }

    #[repr(C, packed)]
    struct Beneath {
        allowed: u64,
        folder: c_int,
    }

    const CREATE_RULESET: c_long = 444;
    const ADD_RULE: c_long = 445;
    const RESTRICT_SELF: c_long = 446;
    const PATH_BENEATH: c_int = 1;
    const READ: u64 = 1 << 2 | 1 << 3;
    const WRITE: u64 = 1 << 1;
    const ALL_FILES: u64 = (1 << 13) - 1;
    const READABLE: [&str; 7] = ["/usr", "/lib", "/lib64", "/etc", "/sys", "/proc", "/run"];
    const DEVICES: [&str; 8] = [
        "/dev/dri",
        "/dev/null",
        "/dev/urandom",
        "/dev/shm",
        "/dev/nvidia0",
        "/dev/nvidiactl",
        "/dev/nvidia-modeset",
        "/dev/nvidia-uvm",
    ];

    pub fn hide_files() -> io::Result<()> {
        let handled = Handled { files: ALL_FILES };
        let size = size_of::<Handled>();
        let created = unsafe { syscall(CREATE_RULESET, &raw const handled, size, 0) };
        if created < 0 {
            return Ok(());
        }
        let rules = unsafe { OwnedFd::from_raw_fd(created as c_int) };
        let readable = READABLE.map(|p| (p, READ));
        let devices = DEVICES.map(|p| (p, READ | WRITE));
        for (path, allowed) in readable.into_iter().chain(devices) {
            let Ok(folder) = File::open(path) else {
                continue;
            };
            let allowed = match folder.metadata()?.is_dir() {
                true => allowed,
                false => allowed & !(1 << 3),
            };
            let beneath = Beneath {
                allowed,
                folder: folder.as_raw_fd(),
            };
            unsafe { syscall(ADD_RULE, rules.as_raw_fd(), PATH_BENEATH, &raw const beneath, 0) };
        }
        let (on, off): (c_ulong, c_ulong) = (1, 0);
        let result = unsafe {
            prctl(PR_SET_NO_NEW_PRIVS, on, off, off, off);
            syscall(RESTRICT_SELF, rules.as_raw_fd(), 0)
        };
        match result {
            0 => Ok(()),
            _ => Err(io::Error::last_os_error()),
        }
    }

    const fn step(code: u16, value: u32) -> Instruction {
        Instruction {
            code,
            yes: 0,
            no: 0,
            value,
        }
    }

    const fn unless(code: u16, value: u32, skipped: u8) -> Instruction {
        Instruction {
            code,
            yes: 0,
            no: skipped,
            value,
        }
    }

    fn rules() -> Vec<Instruction> {
        let mut rules = vec![
            step(LOAD, MACHINE),
            Instruction {
                code: EQUAL,
                yes: 1,
                no: 0,
                value: numbers::MACHINE,
            },
            step(RETURN, KILL),
            step(LOAD, NUMBER),
            unless(AT_LEAST, numbers::FIRST_FOREIGN, 1),
            step(RETURN, KILL),
            unless(EQUAL, numbers::CLONE3, 1),
            step(RETURN, 0x0005_0000 | 38),
            unless(EQUAL, numbers::CLONE, 4),
            step(LOAD, ARGUMENTS),
            unless(ANY_BIT, CLONE_THREAD, 1),
            step(RETURN, ALLOW),
            step(RETURN, REFUSE),
        ];
        let opens = [Some((numbers::OPENAT, 2)), numbers::OPEN.map(|n| (n, 1))];
        for (number, flags) in opens.into_iter().flatten() {
            rules.extend([
                unless(EQUAL, number, 4),
                step(LOAD, ARGUMENTS + 8 * flags),
                unless(ANY_BIT, WRITES, 1),
                step(RETURN, REFUSE),
                step(RETURN, ALLOW),
            ]);
        }
        for number in numbers::REFUSED {
            rules.extend([unless(EQUAL, *number, 1), step(RETURN, REFUSE)]);
        }
        rules.push(step(RETURN, ALLOW));
        rules
    }

    pub fn confine() -> io::Result<()> {
        let rules = rules();
        let program = Program {
            length: rules.len() as c_ushort,
            code: rules.as_ptr(),
        };
        let (on, off): (c_ulong, c_ulong) = (1, 0);
        let pointer: *const Program = &raw const program;
        let result = unsafe {
            prctl(PR_SET_DUMPABLE, off, off, off, off);
            prctl(PR_SET_NO_NEW_PRIVS, on, off, off, off);
            syscall(numbers::SECCOMP, SET_MODE_FILTER, ALL_THREADS, pointer.cast::<c_void>())
        };
        match result {
            0 => Ok(()),
            _ => Err(io::Error::last_os_error()),
        }
    }
}

#[cfg(target_os = "linux")]
pub use filter::{confine, hide_files};

#[cfg(not(target_os = "linux"))]
pub fn confine() -> std::io::Result<()> {
    hxposix::confine::pledge("stdio audio").map_err(|e| std::io::Error::from_raw_os_error(e.0))
}

#[cfg(not(target_os = "linux"))]
pub const fn hide_files() -> std::io::Result<()> {
    Ok(())
}
