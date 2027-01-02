#![no_std]

extern crate alloc;

mod arrange;
mod editor;
mod listing;
mod plan;
mod plant;
mod wire;

pub use arrange::{Arrangement, Needs, arrange};
pub use editor::{Area, Editor, OWN_KINDS, usual_swap};
pub use listing::{DiskState, FoundDisk, Listing};
pub use plan::{Layout, NewPart, Person, Plan, PlanError, check_disk_password, check_host, check_name, check_password};
pub use plant::{Ownership, Place, PlantError, Planter};

pub const LISTING_FILE: &str = "/var/run/hxinstall.disks";
pub const PROGRESS_FILE: &str = "/var/run/hxinstall.progress";
pub const PROGRAM: &str = "/bin/hxinstall";
pub const PAYLOAD: &str = "/usr/share/install";
pub const MEBIBYTE: u64 = (1 << 20) / hxparts::SECTOR as u64;
