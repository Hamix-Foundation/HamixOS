use std::collections::BTreeMap;
use std::ffi::c_int;
use std::time::{SystemTime, UNIX_EPOCH};

use hxauth::database::{Account, Database, NEVER};
use hxfs_volume::{BLOCK, Disk, Identity, LABEL_BYTES, Time, Volume};
use hxinstall_plan::{Arrangement, Ownership, Plan, Planter, arrange};
use hxpantry::cpio::{self, Entry, Kind};
use hxpantry::release::{SLOT_MARK, VOLUME_MARK};
use hxparts::{Range, SECTOR, SECTORS_PER_BLOCK, Scheme, Table, write_sectors};
use hxposix::{random, setup, user};
use hxslots::{Slots, format::format as format_boot};
use hxvault::{Keyhole, Lock, Locked, TYPICAL_COST, write_lock};

use crate::disk::{self, Drive};
use crate::fault::Fault;
use crate::payload::Payload;
use crate::progress::{Progress, WHOLE};
use crate::tree::Tree;

const LABEL: &str = "hamixos";
const FIRST_PERSON: u32 = 1000;
const ADMINISTRATORS: &str = "wheel";
const SHELL: &str = "/bin/hxsh";
const HOME_MODE: u16 = 0o700;
const PRIVATE_MODE: u16 = 0o600;
const PUBLIC_MODE: u16 = 0o644;
const SETUP_MARK: &str = "etc/setup-pending";
const MASTER: &str = "etc/master.passwd";
const PUBLIC: &str = "etc/passwd";
const GROUPS: &str = "etc/group";
const HOST_NAME: &str = "etc/hostname";
const QUIET_DETECTION: &str = "autodetect off";
const OTHER_SYSTEMS: &str = "autodetect on";
const BIOS_STAGE: u64 = 2048;
const BIOS_CODE: usize = 440;
const BIOS_STAGE_AT: usize = 432;
const BIOS_SHIFT_AT: usize = 436;
const CLEARED: u64 = (1 << 20) / BLOCK as u64;
const COPY_FROM: u64 = 50;
const COPY_TO: u64 = 850;

type Uuid = [u8; 16];

fn now() -> Time {
    let since = SystemTime::now().duration_since(UNIX_EPOCH).unwrap_or_default();
    Time {
        seconds: since.as_secs().cast_signed(),
        nanos: since.subsec_nanos(),
    }
}

fn account_files(plan: &Plan, skeleton: &[Entry]) -> Result<BTreeMap<&'static str, (Vec<u8>, u16)>, Fault> {
    let text = |path: &'static str| {
        let entry = skeleton.iter().find(|entry| entry.path == path);
        entry
            .and_then(|entry| std::str::from_utf8(entry.data).ok())
            .ok_or(Fault::Incomplete(path))
    };
    let mut database = Database::parse(text(MASTER)?, text(GROUPS)?)?;
    let name = &plan.person.name;
    let hash = user::new_password_hash(&plan.person.password)?;
    let gid = database.add_login_group(name, FIRST_PERSON)?;
    database.add_account(Account {
        name: name.clone(),
        password: hash,
        uid: FIRST_PERSON,
        gid,
        class: String::new(),
        change: NEVER.to_string(),
        expire: NEVER.to_string(),
        gecos: name.clone(),
        home: format!("/home/{name}"),
        shell: SHELL.to_string(),
    })?;
    database.set_extra_groups(name, &[ADMINISTRATORS.to_string()])?;
    Ok(BTreeMap::from([
        (MASTER, (database.master_text().into_bytes(), PRIVATE_MODE)),
        (PUBLIC, (database.public_text().into_bytes(), PUBLIC_MODE)),
        (GROUPS, (database.group_text().into_bytes(), PUBLIC_MODE)),
        (HOST_NAME, (format!("{}\n", plan.host).into_bytes(), PUBLIC_MODE)),
    ]))
}

fn plant_skeleton(
    planter: &mut Planter<impl Disk>,
    skeleton: &[Entry],
    replaced: &BTreeMap<&'static str, (Vec<u8>, u16)>,
) -> Result<(), Fault> {
    let entries = skeleton
        .iter()
        .filter(|entry| entry.path != SETUP_MARK && !replaced.contains_key(entry.path));
    for entry in entries {
        let owned = Ownership {
            mode: entry.mode as u16,
            uid: entry.uid,
            gid: entry.gid,
        };
        match entry.kind {
            Kind::Directory => planter.directory(entry.path, owned)?,
            Kind::Symlink => planter.symlink(entry.path, entry.data, owned)?,
            Kind::File => {
                let place = planter.file(entry.path, owned, Some((u64::MAX, entry.inode.into())))?;
                planter.write(place.node, 0, entry.data)?;
            }
        }
    }
    for (path, (data, mode)) in replaced {
        let owned = Ownership {
            mode: *mode,
            uid: 0,
            gid: 0,
        };
        planter.whole_file(path, owned, data)?;
    }
    Ok(())
}

struct Source<'a> {
    tree: Tree,
    skeleton: Vec<Entry<'a>>,
    replaced: BTreeMap<&'static str, (Vec<u8>, u16)>,
}

fn fill(disk: impl Disk, uuid: Uuid, plan: &Plan, source: &Source, progress: &mut Progress) -> Result<(), Fault> {
    let mut label = [0; LABEL_BYTES];
    label[..LABEL.len()].copy_from_slice(LABEL.as_bytes());
    let identity = Identity {
        uuid,
        hash_key: random::bytes()?,
        label,
    };
    let mut planter = Planter::new(Volume::format(disk, identity, now())?);
    plant_skeleton(&mut planter, &source.skeleton, &source.replaced)?;
    let home = Ownership {
        mode: HOME_MODE,
        uid: FIRST_PERSON,
        gid: FIRST_PERSON,
    };
    planter.directory(&format!("home/{}", plan.person.name), home)?;
    let whole = source.tree.bytes.max(1);
    source.tree.plant(&mut planter, |done| {
        let permille = COPY_FROM + done * (COPY_TO - COPY_FROM) / whole;
        progress.advance(permille, "Copying the system");
    })?;
    progress.show(COPY_TO, "Checking the system partition");
    planter.finish()?;
    Ok(())
}

fn write_system(
    mut disk: Drive,
    uuid: Uuid,
    plan: &Plan,
    source: &Source,
    progress: &mut Progress,
) -> Result<(), Fault> {
    let Some(password) = &plan.disk_password else {
        return fill(disk, uuid, plan, source, progress);
    };
    progress.show(30, "Encrypting the system partition");
    let master = random::bytes()?;
    let lock =
        Lock::create(uuid, &master, password.as_bytes(), &random::bytes()?, TYPICAL_COST).map_err(|_| Fault::Lock)?;
    write_lock(&mut disk, Keyhole::Password, &lock)?;
    fill(Locked::new(disk, &master), uuid, plan, source, progress)
}

fn menu(template: &str, uuid: Uuid, is_whole: bool) -> Result<Vec<u8>, Fault> {
    let digits: String = uuid.iter().map(|byte| format!("{byte:02x}")).collect();
    let text = template.replace(SLOT_MARK, "a").replace(VOLUME_MARK, &digits);
    let text = match is_whole {
        true => text,
        false => text.replace(QUIET_DETECTION, OTHER_SYSTEMS),
    };
    let mut menu = Payload::blank_menu();
    let place = menu
        .get_mut(..text.len())
        .ok_or(Fault::Incomplete("fitting boot menu"))?;
    place.copy_from_slice(text.as_bytes());
    Ok(menu)
}

fn write_bios_loader(drive: &mut Drive, table: &mut Table, boot: Range, loader: &[u8]) -> Result<(), Fault> {
    let (first, rest) = loader
        .split_at_checked(SECTOR)
        .ok_or(Fault::Incomplete("BIOS loader"))?;
    let room = (boot.start - BIOS_STAGE) * SECTOR as u64;
    if rest.len() as u64 > room {
        return Err(Fault::Incomplete("fitting BIOS loader"));
    }
    let mut code = first[..BIOS_CODE].to_vec();
    code[BIOS_STAGE_AT..BIOS_STAGE_AT + 4].copy_from_slice(&(BIOS_STAGE as u32).to_le_bytes());
    code[BIOS_SHIFT_AT] = 0;
    let mut stage = rest.to_vec();
    stage.resize(stage.len().next_multiple_of(SECTOR), 0);
    write_sectors(drive, BIOS_STAGE, &stage)?;
    table.set_boot_code(&code)?;
    Ok(())
}

fn prepare_disk(drive: &mut Drive, arrangement: &mut Arrangement, payload: &Payload) -> Result<(), Fault> {
    if arrangement.is_whole {
        let blocks = drive.blocks();
        drive.clear(0, CLEARED)?;
        drive.clear(blocks.saturating_sub(CLEARED), CLEARED)?;
        if let Some(loader) = payload
            .bios
            .as_deref()
            .filter(|_| arrangement.table.scheme() == Scheme::Classic)
        {
            write_bios_loader(drive, &mut arrangement.table, arrangement.boot, loader)?;
        }
    }
    let ranges = [arrangement.boot, arrangement.system];
    for range in ranges.into_iter().chain(arrangement.swap) {
        drive.part(range).clear(0, CLEARED)?;
    }
    if let Some(range) = arrangement.swap {
        let mut header = [0; BLOCK];
        header[..hxswap_store::partition::MAGIC.len()].copy_from_slice(hxswap_store::partition::MAGIC);
        drive.write(range.start / SECTORS_PER_BLOCK, &header)?;
    }
    drive.flush()?;
    arrangement.table.write(drive)?;
    Ok(())
}

fn write_boot(drive: &mut Drive, boot: Range, menu: &[u8], payload: &Payload) -> Result<(), Fault> {
    let blank = Payload::blank_menu();
    let id = u32::from_le_bytes(random::bytes()?);
    format_boot(drive, boot, id, &payload.boot_items(menu, &blank))?;
    Slots::find(drive.clone())?;
    Ok(())
}

pub fn install(plan: &Plan, progress: &mut Progress) -> Result<(), Fault> {
    plan.check()?;
    progress.show(0, "Reading the system");
    let payload = Payload::load()?;
    let skeleton = cpio::entries(&payload.skeleton).collect::<Result<Vec<_>, _>>()?;
    let source = Source {
        tree: Tree::of_running_system(&payload.release.version, &payload.live_only)?,
        replaced: account_files(plan, &skeleton)?,
        skeleton,
    };
    let number = plan.disk as c_int;
    let target = setup::target(number)?;
    if !disk::look(number)?.state.is_usable() {
        return Err(Fault::UnusableDisk);
    }
    let mut drive = Drive::whole(number, &target);
    let found = Table::read(&mut drive).ok().flatten();
    let needs = payload.needs(source.tree.bytes);
    let ids: [Uuid; 4] = [random::bytes()?, random::bytes()?, random::bytes()?, random::bytes()?];
    let mut ids = ids.into_iter();
    let mut arrangement = arrange(&plan.layout, found, &drive, &needs, || ids.next().unwrap_or_default())?;
    let uuid = random::bytes()?;
    let menu = menu(&payload.menu, uuid, arrangement.is_whole)?;

    progress.show(20, "Preparing the disk");
    setup::claim(number).map_err(|e| match e {
        hxposix::EBUSY => Fault::DiskInUse,
        e => Fault::System(e),
    })?;
    prepare_disk(&mut drive, &mut arrangement, &payload)?;
    write_system(drive.part(arrangement.system), uuid, plan, &source, progress)?;
    progress.show(900, "Writing the boot partition");
    write_boot(&mut drive, arrangement.boot, &menu, &payload)?;
    progress.show(WHOLE, "HamixOS is installed");
    Ok(())
}

pub fn list() -> Result<hxinstall_plan::Listing, Fault> {
    let payload = Payload::load()?;
    let tree = Tree::of_running_system(&payload.release.version, &payload.live_only)?;
    let needs = payload.needs(tree.bytes);
    let disks = (0..setup::disks()?).map(disk::look).collect::<Result<_, _>>()?;
    Ok(hxinstall_plan::Listing {
        boot_least: needs.boot,
        system_least: needs.system,
        disks,
    })
}
