use std::fmt;
use std::io;
use std::path::{Path, PathBuf};

use hxauth::database;
use hxfs_volume::{DiskError, FsError};
use hxinstall_plan::{PlanError, PlantError};
use hxpantry::cpio::CpioError;
use hxparts::PartError;
use hxposix::Errno;
use hxslots::SlotError;
use hxslots::fat::FatError;

pub enum Fault {
    NotLive,
    NotPermitted,
    AlreadyRunning,
    DiskInUse,
    UnusableDisk,
    Plan(PlanError),
    Account(database::Fault),
    Payload(CpioError),
    Incomplete(&'static str),
    Io(PathBuf, io::Error),
    System(Errno),
    Disk,
    Volume(FsError),
    Boot(FatError),
    Unbootable,
    Lock,
}

impl fmt::Display for Fault {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::NotLive => f.write_str("HamixOS can be installed only from its live medium"),
            Self::NotPermitted => f.write_str("only an administrator can install the system"),
            Self::AlreadyRunning => f.write_str("another installation is running"),
            Self::DiskInUse => f.write_str("the disk is in use, restart the computer and install first"),
            Self::UnusableDisk => f.write_str("the system cannot be installed on this disk"),
            Self::Plan(e) => write!(f, "{e}"),
            Self::Account(e) => write!(f, "{e}"),
            Self::Payload(e) => write!(f, "the installation files are damaged ({e:?})"),
            Self::Incomplete(what) => write!(f, "the installation files have no {what}"),
            Self::Io(path, e) => write!(f, "{}: {e}", path.display()),
            Self::System(e) => write!(f, "{}", e.describe()),
            Self::Disk | Self::Volume(FsError::Disk(_)) | Self::Boot(FatError::Disk(_)) => {
                f.write_str("the disk cannot be read or written")
            }
            Self::Volume(FsError::NoSpace | FsError::TooSmall) | Self::Boot(FatError::OutOfRange) => {
                f.write_str("the partition is too small")
            }
            Self::Volume(e) => write!(f, "the system partition: {e:?}"),
            Self::Boot(e) => write!(f, "the boot partition: {e:?}"),
            Self::Unbootable => f.write_str("the boot partition cannot be read back"),
            Self::Lock => f.write_str("the disk password cannot be set"),
        }
    }
}

impl From<PlanError> for Fault {
    fn from(e: PlanError) -> Self {
        Self::Plan(e)
    }
}

impl From<PartError> for Fault {
    fn from(e: PartError) -> Self {
        Self::Plan(e.into())
    }
}

impl From<database::Fault> for Fault {
    fn from(e: database::Fault) -> Self {
        Self::Account(e)
    }
}

impl From<CpioError> for Fault {
    fn from(e: CpioError) -> Self {
        Self::Payload(e)
    }
}

impl From<Errno> for Fault {
    fn from(e: Errno) -> Self {
        Self::System(e)
    }
}

impl From<DiskError> for Fault {
    fn from(_: DiskError) -> Self {
        Self::Disk
    }
}

impl From<FsError> for Fault {
    fn from(e: FsError) -> Self {
        Self::Volume(e)
    }
}

impl From<PlantError> for Fault {
    fn from(e: PlantError) -> Self {
        match e {
            PlantError::Volume(e) => Self::Volume(e),
            PlantError::Path => Self::Payload(CpioError::Name),
        }
    }
}

impl From<FatError> for Fault {
    fn from(e: FatError) -> Self {
        Self::Boot(e)
    }
}

impl From<SlotError> for Fault {
    fn from(_: SlotError) -> Self {
        Self::Unbootable
    }
}

pub fn at(path: &Path) -> impl FnOnce(io::Error) -> Fault + '_ {
    move |e| Fault::Io(path.to_path_buf(), e)
}
