use core::ffi::c_int;

pub const EPERM: c_int = 1;
pub const ENOENT: c_int = 2;
pub const ESRCH: c_int = 3;
pub const EINTR: c_int = 4;
pub const EIO: c_int = 5;
pub const ENXIO: c_int = 6;
pub const E2BIG: c_int = 7;
pub const ENOEXEC: c_int = 8;
pub const EBADF: c_int = 9;
pub const ECHILD: c_int = 10;
pub const EDEADLK: c_int = 11;
pub const ENOMEM: c_int = 12;
pub const EACCES: c_int = 13;
pub const EFAULT: c_int = 14;
pub const ENOTBLK: c_int = 15;
pub const EBUSY: c_int = 16;
pub const EEXIST: c_int = 17;
pub const EXDEV: c_int = 18;
pub const ENODEV: c_int = 19;
pub const ENOTDIR: c_int = 20;
pub const EISDIR: c_int = 21;
pub const EINVAL: c_int = 22;
pub const ENFILE: c_int = 23;
pub const EMFILE: c_int = 24;
pub const ENOTTY: c_int = 25;
pub const ETXTBSY: c_int = 26;
pub const EFBIG: c_int = 27;
pub const ENOSPC: c_int = 28;
pub const ESPIPE: c_int = 29;
pub const EROFS: c_int = 30;
pub const EMLINK: c_int = 31;
pub const EPIPE: c_int = 32;
pub const EDOM: c_int = 33;
pub const ERANGE: c_int = 34;
pub const EAGAIN: c_int = 35;
pub const EINPROGRESS: c_int = 36;
pub const EALREADY: c_int = 37;
pub const ENOTSOCK: c_int = 38;
pub const EDESTADDRREQ: c_int = 39;
pub const EMSGSIZE: c_int = 40;
pub const EPROTOTYPE: c_int = 41;
pub const ENOPROTOOPT: c_int = 42;
pub const EPROTONOSUPPORT: c_int = 43;
pub const ESOCKTNOSUPPORT: c_int = 44;
pub const ENOTSUP: c_int = 45;
pub const EPFNOSUPPORT: c_int = 46;
pub const EAFNOSUPPORT: c_int = 47;
pub const EADDRINUSE: c_int = 48;
pub const EADDRNOTAVAIL: c_int = 49;
pub const ENETDOWN: c_int = 50;
pub const ENETUNREACH: c_int = 51;
pub const ENETRESET: c_int = 52;
pub const ECONNABORTED: c_int = 53;
pub const ECONNRESET: c_int = 54;
pub const ENOBUFS: c_int = 55;
pub const EISCONN: c_int = 56;
pub const ENOTCONN: c_int = 57;
pub const ESHUTDOWN: c_int = 58;
pub const ETOOMANYREFS: c_int = 59;
pub const ETIMEDOUT: c_int = 60;
pub const ECONNREFUSED: c_int = 61;
pub const ELOOP: c_int = 62;
pub const ENAMETOOLONG: c_int = 63;
pub const EHOSTDOWN: c_int = 64;
pub const EHOSTUNREACH: c_int = 65;
pub const ENOTEMPTY: c_int = 66;
pub const EPROCLIM: c_int = 67;
pub const EUSERS: c_int = 68;
pub const EDQUOT: c_int = 69;
pub const ESTALE: c_int = 70;
pub const EREMOTE: c_int = 71;
pub const EBADRPC: c_int = 72;
pub const ERPCMISMATCH: c_int = 73;
pub const EPROGUNAVAIL: c_int = 74;
pub const EPROGMISMATCH: c_int = 75;
pub const EPROCUNAVAIL: c_int = 76;
pub const ENOLCK: c_int = 77;
pub const ENOSYS: c_int = 78;
pub const EFTYPE: c_int = 79;
pub const EAUTH: c_int = 80;
pub const ENEEDAUTH: c_int = 81;
pub const EIDRM: c_int = 82;
pub const ENOMSG: c_int = 83;
pub const EOVERFLOW: c_int = 84;
pub const ECANCELED: c_int = 85;
pub const EILSEQ: c_int = 86;
pub const ENOATTR: c_int = 87;
pub const EDOOFUS: c_int = 88;
pub const EBADMSG: c_int = 89;
pub const EMULTIHOP: c_int = 90;
pub const ENOLINK: c_int = 91;
pub const EPROTO: c_int = 92;
pub const ENOTCAPABLE: c_int = 93;
pub const ECAPMODE: c_int = 94;
pub const ENOTRECOVERABLE: c_int = 95;
pub const EOWNERDEAD: c_int = 96;
pub const EINTEGRITY: c_int = 97;
pub const EOPNOTSUPP: c_int = ENOTSUP;
pub const EWOULDBLOCK: c_int = EAGAIN;
pub const ELAST: c_int = 97;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Errno(pub c_int);

#[thread_local]
static mut ERRNO: c_int = 0;

#[unsafe(no_mangle)]
pub extern "C" fn __error() -> *mut c_int {
    &raw mut ERRNO
}

pub fn set(e: Errno) {
    unsafe { *__error() = e.0 }
}

pub fn get() -> c_int {
    unsafe { *__error() }
}

pub fn status(r: Result<c_int, Errno>) -> c_int {
    r.unwrap_or_else(|e| {
        set(e);
        -1
    })
}

pub fn size(r: Result<isize, Errno>) -> isize {
    r.unwrap_or_else(|e| {
        set(e);
        -1
    })
}

impl From<hxproto::vfs::Error> for Errno {
    fn from(e: hxproto::vfs::Error) -> Self {
        use hxproto::vfs::Error;
        Self(match e {
            Error::NotFound => ENOENT,
            Error::Exists => EEXIST,
            Error::NotDirectory => ENOTDIR,
            Error::IsDirectory => EISDIR,
            Error::NotEmpty => ENOTEMPTY,
            Error::ReadOnly => EROFS,
            Error::BadHandle | Error::NoAccess => EBADF,
            Error::NoSpace => ENOSPC,
            Error::NameTooLong => ENAMETOOLONG,
            Error::Invalid => EINVAL,
            Error::CrossDevice => EXDEV,
            Error::Busy => EBUSY,
            Error::TooManyHandles => ENFILE,
            Error::Io | Error::Protocol(_) => EIO,
            Error::NoMemory => ENOMEM,
            Error::BrokenPipe => EPIPE,
            Error::NotSeekable => ESPIPE,
            Error::NotTerminal => ENOTTY,
            Error::NotPermitted => EPERM,
            Error::PermissionDenied => EACCES,
            Error::WouldBlock => EAGAIN,
            Error::NotMappable => ENODEV,
            Error::BeyondEnd => ENXIO,
            Error::NotSocket => ENOTSOCK,
            Error::NotConnected => ENOTCONN,
            Error::AlreadyConnected => EISCONN,
            Error::ConnectionRefused => ECONNREFUSED,
            Error::AddressInUse => EADDRINUSE,
            Error::Loop => ELOOP,
            Error::ConnectionReset => ECONNRESET,
            Error::TimedOut => ETIMEDOUT,
            Error::NetworkUnreachable => ENETUNREACH,
            Error::HostUnreachable => EHOSTUNREACH,
            Error::AddressNotAvailable => EADDRNOTAVAIL,
            Error::Unsupported => EOPNOTSUPP,
            Error::InProgress => EINPROGRESS,
            Error::NetworkDown => ENETDOWN,
            Error::MessageTooLong => EMSGSIZE,
            Error::Deadlock => EDEADLK,
            Error::NoLocks => ENOLCK,
            Error::WrongSocketType => EPROTOTYPE,
        })
    }
}

impl From<hxproto::audio::Error> for Errno {
    fn from(e: hxproto::audio::Error) -> Self {
        use hxproto::audio::Error;
        Self(match e {
            Error::NotFound => ENODEV,
            Error::BadHandle => EBADF,
            Error::Invalid => EINVAL,
            Error::Busy => EBUSY,
            Error::TooManyHandles => ENFILE,
            Error::Io | Error::Protocol(_) => EIO,
            Error::NoMemory => ENOMEM,
            Error::WouldBlock => EAGAIN,
            Error::BeyondEnd => ENOSPC,
            Error::Unsupported => EOPNOTSUPP,
        })
    }
}

impl From<hxproto::net::Error> for Errno {
    fn from(e: hxproto::net::Error) -> Self {
        use hxproto::net::Error;
        Self(match e {
            Error::NotFound => ENOENT,
            Error::BadHandle => EBADF,
            Error::Invalid => EINVAL,
            Error::Busy => EBUSY,
            Error::TooManyHandles => ENFILE,
            Error::Io | Error::Protocol(_) => EIO,
            Error::NoMemory => ENOBUFS,
            Error::BrokenPipe => EPIPE,
            Error::NotSeekable => ESPIPE,
            Error::NotPermitted => EACCES,
            Error::WouldBlock => EAGAIN,
            Error::NotSocket => ENOTSOCK,
            Error::NotConnected => ENOTCONN,
            Error::AlreadyConnected => EISCONN,
            Error::ConnectionRefused => ECONNREFUSED,
            Error::AddressInUse => EADDRINUSE,
            Error::ConnectionReset => ECONNRESET,
            Error::TimedOut => ETIMEDOUT,
            Error::NetworkUnreachable => ENETUNREACH,
            Error::HostUnreachable => EHOSTUNREACH,
            Error::AddressNotAvailable => EADDRNOTAVAIL,
            Error::Unsupported => EOPNOTSUPP,
            Error::InProgress => EINPROGRESS,
            Error::NetworkDown => ENETDOWN,
            Error::MessageTooLong => EMSGSIZE,
        })
    }
}

impl From<hxproto::proc::Error> for Errno {
    fn from(e: hxproto::proc::Error) -> Self {
        use hxproto::proc::Error;
        Self(match e {
            Error::NotFound => ENOENT,
            Error::BadImage => ENOEXEC,
            Error::NoMemory => ENOMEM,
            Error::NoChild => ECHILD,
            Error::NotAProcess => ESRCH,
            Error::BadArguments => EINVAL,
            Error::TooLong => E2BIG,
            Error::TooManyProcesses => EAGAIN,
            Error::BadSignal => EINVAL,
            Error::Unsupported => ENOTSUP,
            Error::NotPermitted => EPERM,
            Error::NoAccess => EACCES,
            Error::Protocol(_) => EIO,
        })
    }
}
