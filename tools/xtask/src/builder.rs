use std::collections::BTreeMap;
use std::io::{BufRead, IsTerminal, Write};
use std::path::{Path, PathBuf};
use std::process::Command;

use hxvault::{PASSWORD_LEAST, PASSWORD_MOST};

use crate::board::Board;
use crate::cpio::{self, Record};
use crate::image::{self, Firmware, Layout, MIB, Selection};
use crate::release::{self, Menu, Tree, Update};
use crate::software::{self, DESKTOP, Software};
use crate::volume::{self, System};
use crate::{Arch, Boot, IsoStart, Medium, Options, pantry, root, userland};

const ARCHES: [Arch; 2] = [Arch::X86_64, Arch::Aarch64];
const DEFAULT_IMAGE_MIB: u64 = 2048;
const LEAST_IMAGE_MIB: u64 = 256;
const ACCOUNT_PASSWORD_LEAST: usize = 6;
const NAME_MOST: usize = 31;
const FIRST_UID: u32 = 1000;
const HOME_MODE: u32 = 0o700;
const MARK_MODE: u32 = 0o600;
const LIVE_CONSOLE: &str = "/bin/getty -a live";
const CONSOLE: &str = "/bin/getty -s";
const SETUP_MARK: &str = "etc/setup-pending";
const FIRMWARE_FILE: &str = "u-boot-sunxi-with-spl.bin";
const FIRMWARE_MAGIC: &[u8] = b"eGON.BT0";
const FIRMWARE_MAGIC_AT: usize = 4;
const RESERVED_NAMES: [&str; 5] = ["root", "daemon", "wheel", "operator", "live"];

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Product {
    Live,
    Installed,
}

impl Product {
    const ALL: [Self; 2] = [Self::Live, Self::Installed];

    const fn key(self) -> &'static str {
        match self {
            Self::Live => "live",
            Self::Installed => "installed",
        }
    }

    const fn title(self) -> &'static str {
        match self {
            Self::Live => "Live ISO (starts from a USB stick, keeps nothing)",
            Self::Installed => "Installed system (.img.xz, write it to a disk or a card)",
        }
    }
}

pub struct Account {
    pub name: String,
    pub password: String,
}

impl Account {
    fn check(&self) -> Result<(), String> {
        check_name(&self.name)?;
        check_password(&self.password)
    }
}

pub struct Plan {
    pub arch: Arch,
    pub board: Board,
    pub product: Product,
    pub software: Software,
    pub account: Option<Account>,
    pub autologin: bool,
    pub disk_password: Option<String>,
    pub mebibytes: u64,
    pub firmware: Option<PathBuf>,
    pub repository: Option<String>,
}

impl Plan {
    pub fn new(arch: Arch, board: Board, product: Product) -> Self {
        let mut software = Software::defaults(arch);
        if board != Board::Generic {
            let _ = software.set("audio", false);
        }
        Self {
            arch,
            board,
            product,
            software,
            account: None,
            autologin: false,
            disk_password: None,
            mebibytes: DEFAULT_IMAGE_MIB,
            firmware: None,
            repository: None,
        }
    }

    fn check(&self) -> Result<(), String> {
        self.repository.as_deref().map_or(Ok(()), pantry::check_url)?;
        if !Board::on(self.arch).contains(&self.board) {
            return Err(format!("{} is not {} hardware", self.board.key(), self.arch.name()));
        }
        if self.product == Product::Live {
            return match self.board {
                Board::Generic => Ok(()),
                _ => Err("boards start from an installed image, not from a live ISO".into()),
            };
        }
        self.account.as_ref().map_or(Ok(()), Account::check)?;
        if self.autologin && self.account.is_none() {
            return Err("--autologin needs an account: --user <name> --password-file <file>".into());
        }
        self.disk_password.as_deref().map_or(Ok(()), check_disk_password)?;
        if self.mebibytes < LEAST_IMAGE_MIB {
            return Err(format!("the image must be at least {LEAST_IMAGE_MIB} MiB"));
        }
        self.board_firmware().map(drop)
    }

    fn firmware_path(&self) -> PathBuf {
        self.firmware.clone().unwrap_or_else(|| {
            root()
                .join("target/firmware")
                .join(self.board.key())
                .join(FIRMWARE_FILE)
        })
    }

    fn board_firmware(&self) -> Result<Option<Firmware>, String> {
        let Some(offset) = self.board.firmware_offset() else {
            return Ok(None);
        };
        let path = self.firmware_path();
        let bytes = std::fs::read(&path).map_err(|e| {
            format!(
                "{}: {e}\nThe board needs U-Boot: build mainline U-Boot with orangepi_zero2w_defconfig and TF-A, \
                 then pass --firmware <{FIRMWARE_FILE}>",
                path.display()
            )
        })?;
        match bytes.get(FIRMWARE_MAGIC_AT..FIRMWARE_MAGIC_AT + FIRMWARE_MAGIC.len()) {
            Some(FIRMWARE_MAGIC) => Ok(Some(Firmware { offset, bytes })),
            _ => Err(format!(
                "{} is not an Allwinner boot image (no eGON.BT0)",
                path.display()
            )),
        }
    }

    fn file_name(&self) -> String {
        let board = match self.board {
            Board::Generic => String::new(),
            board => format!("-{}", board.key()),
        };
        format!("hamixos-{}-{}{board}", env!("CARGO_PKG_VERSION"), self.arch.name())
    }

    fn init_config(&self) -> String {
        let console = userland::SYSTEM_INIT_CONFIG;
        match (&self.account, self.product) {
            (Some(account), Product::Installed) if self.autologin && self.software.has(DESKTOP) => {
                let desktop = userland::DESKTOP_INIT_CONFIG.replace("user live", &format!("user {}", account.name));
                format!("{}{desktop}", console.replace(LIVE_CONSOLE, CONSOLE))
            }
            (_, Product::Installed) => {
                format!("{}{}", console.replace(LIVE_CONSOLE, CONSOLE), self.login_config())
            }
            (_, Product::Live) => match self.software.has(DESKTOP) {
                true => format!("{console}{}", userland::DESKTOP_INIT_CONFIG),
                false => console.to_string(),
            },
        }
    }

    fn login_config(&self) -> &'static str {
        match self.software.has(DESKTOP) {
            true => userland::LOGIN_INIT_CONFIG,
            false => "",
        }
    }

    fn replaced(&self) -> Result<BTreeMap<&'static str, Vec<u8>>, String> {
        let mut files = BTreeMap::from([(userland::INIT_CONFIG_PATH, self.init_config().into_bytes())]);
        if let Some(url) = &self.repository {
            files.insert(pantry::REPOSITORIES_PATH, pantry::repository_list(url).into_bytes());
        }
        if self.product == Product::Live {
            return Ok(files);
        }
        let Some(account) = &self.account else {
            for (path, text) in system_accounts()? {
                files.insert(path, text.into_bytes());
            }
            return Ok(files);
        };
        let hash = hxcrypt::hash(account.password.as_bytes(), hxcrypt::COST_DEFAULT, volume::new_uuid()?)
            .map_err(|e| format!("cannot hash the password: {e:?}"))?;
        for (path, text) in account_files(&account.name, hash.as_str())? {
            files.insert(path, text.into_bytes());
        }
        Ok(files)
    }
}

fn without_people(text: &str) -> impl Iterator<Item = &str> {
    text.lines()
        .filter(|line| !line.starts_with("user:") && !line.starts_with("live:"))
}

fn system_accounts() -> Result<[(&'static str, String); 3], String> {
    let kept = |text: &str| without_people(text).map(|line| format!("{line}\n")).collect::<String>();
    Ok([
        ("etc/passwd", kept(userland::PASSWD)),
        ("etc/master.passwd", kept(userland::MASTER_PASSWD)),
        ("etc/group", kept(&administrators(&[])?)),
    ])
}

fn administrators(people: &[&str]) -> Result<String, String> {
    let shipped = "wheel:*:0:root,live";
    let group = userland::GROUP;
    if !group.lines().any(|line| line == shipped) {
        return Err(format!("etc/group has no `{shipped}`"));
    }
    let members = [&["root"], people].concat().join(",");
    Ok(group.replace(shipped, &format!("wheel:*:0:{members}")))
}

fn account_files(name: &str, hash: &str) -> Result<[(&'static str, String); 3], String> {
    let with = |text: &str, line: String| {
        without_people(text)
            .map(String::from)
            .chain([line])
            .map(|line| format!("{line}\n"))
            .collect::<String>()
    };
    let group = administrators(&[name])?;
    Ok([
        (
            "etc/passwd",
            with(
                userland::PASSWD,
                format!("{name}:*:{FIRST_UID}:{FIRST_UID}:{name}:/home/{name}:/bin/hxsh"),
            ),
        ),
        (
            "etc/master.passwd",
            with(
                userland::MASTER_PASSWD,
                format!("{name}:{hash}:{FIRST_UID}:{FIRST_UID}::0:0:{name}:/home/{name}:/bin/hxsh"),
            ),
        ),
        ("etc/group", with(&group, format!("{name}:*:{FIRST_UID}:"))),
    ])
}

fn check_name(name: &str) -> Result<(), String> {
    let is_plain = |c: char| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '_' || c == '-';
    let starts_well = name.starts_with(|c: char| c.is_ascii_lowercase() || c == '_');
    if !starts_well || !name.chars().all(is_plain) || name.len() > NAME_MOST {
        return Err("a user name has up to 31 of a-z, 0-9, _ and -, and starts with a letter".into());
    }
    match RESERVED_NAMES.contains(&name) {
        true => Err(format!("{name} is a system name")),
        false => Ok(()),
    }
}

fn check_password(password: &str) -> Result<(), String> {
    match password.chars().count() < ACCOUNT_PASSWORD_LEAST {
        true => Err(format!(
            "the password needs at least {ACCOUNT_PASSWORD_LEAST} characters"
        )),
        false => Ok(()),
    }
}

fn check_disk_password(password: &str) -> Result<(), String> {
    hxvault::check_password(password).map_err(|_| {
        format!(
            "the disk password is typed before the system starts: use {PASSWORD_LEAST} to {PASSWORD_MOST} English letters, digits and signs"
        )
    })
}

fn build_options(plan: &Plan, base: &Options) -> Options {
    Options {
        arch: plan.arch,
        board: plan.board,
        boot: match plan.product {
            Product::Live => Boot::Iso(IsoStart {
                firmware: crate::Firmware::Uefi,
                medium: Medium::Disc,
            }),
            Product::Installed => Boot::Hxboot,
        },
        menu_timeout: crate::ISO_MENU_SECONDS,
        cmdline: String::new(),
        system: true,
        desktop: true,
        ..base.clone()
    }
}

fn live(plan: &Plan, base: &Options) -> Result<PathBuf, String> {
    let mut opts = build_options(plan, base);
    opts.cmdline = plan.software.cmdline();
    let kernel = crate::build_kernel(&opts)?;
    let archive = system_archive(&opts)?;
    let records = cpio::records(&archive)?;
    let selection = Selection {
        is_wanted: &|path| plan.software.includes(path),
        replaced: plan.replaced()?,
    };
    let initrd = root().join("target/images").join(format!("{}.cpio", plan.file_name()));
    let mut wanted = selection.apply(&records);
    let installer = Installer::new(plan, base, &kernel, &records)?;
    wanted.extend(installer.records());
    write(&initrd, &cpio::rebuild(&wanted)?)?;
    let iso = crate::prepare_iso(&opts, &kernel, Some(&initrd));
    let _ = std::fs::remove_file(&initrd);
    iso
}

const INSTALLER: &str = "usr/share/install";
const INSTALLER_INODES: u32 = 1 << 28;
const DIRECTORY_MODE: u32 = 0o755;
const FILE_MODE: u32 = 0o644;

struct Installer(Vec<(String, Vec<u8>)>);

impl Installer {
    fn new(live: &Plan, base: &Options, kernel: &Path, records: &[Record]) -> Result<Self, String> {
        let read = |path: &Path| std::fs::read(path).map_err(|e| format!("{}: {e}", path.display()));
        let mut software = Software::defaults(live.arch);
        for (component, chosen) in &live.software.components {
            software.set(&component.key, *chosen)?;
        }
        let plan = Plan {
            software,
            ..Plan::new(live.arch, live.board, Product::Installed)
        };
        let version = release::version();
        let replaced = plan.replaced()?;
        let system = selected(&plan, records, &replaced);
        let cmdline = menu_line(&plan, base, version)?;
        let initrd = image::boot_archive(&system, &cmdline)?;
        let menu = Menu {
            version,
            cmdline: &cmdline,
            initrd_bytes: initrd.len(),
        };
        let release = release::describe(version, plan.arch, plan.board, plan.software.is_whole(plan.arch));
        let opts = build_options(live, base);
        let mut files = vec![
            ("menu", menu.template().into_bytes()),
            ("release", release.render().into_bytes()),
            ("live-only", release::LIVE_ONLY.join("\n").into_bytes()),
            ("skeleton", Tree::installed(&system, &system, &release).skeleton()?),
            ("microhx", read(kernel)?),
            ("loader.name", plan.arch.efi_name().into()),
            ("loader.efi", read(&crate::build_hxboot(&opts)?)?),
        ];
        if plan.arch == Arch::X86_64 {
            files.push(("loader.bios", read(&crate::build_hxboot_bios(&opts)?)?));
        }
        files.push(("initrd", initrd));
        let named = files
            .into_iter()
            .map(|(name, data)| (format!("{INSTALLER}/{name}"), data));
        Ok(Self(
            [(INSTALLER.to_string(), Vec::new())].into_iter().chain(named).collect(),
        ))
    }

    fn records(&self) -> impl Iterator<Item = Record<'_>> {
        (INSTALLER_INODES..).zip(&self.0).map(|(inode, (name, data))| Record {
            inode,
            name,
            mode: match name == INSTALLER {
                true => cpio::DIRECTORY | DIRECTORY_MODE,
                false => cpio::REGULAR | FILE_MODE,
            },
            uid: 0,
            gid: 0,
            data,
        })
    }
}

pub fn with_installer(opts: &Options, kernel: &Path, initrd: &Path) -> Result<PathBuf, String> {
    let archive = std::fs::read(initrd).map_err(|e| format!("{}: {e}", initrd.display()))?;
    let mut records = cpio::records(&archive)?;
    let base = Options {
        cmdline: String::new(),
        ..opts.clone()
    };
    let installer = Installer::new(
        &Plan::new(opts.arch, opts.board, Product::Live),
        &base,
        kernel,
        &records,
    )?;
    records.extend(installer.records());
    let path = root()
        .join("target/images")
        .join(format!("live-{}.cpio", opts.arch.name()));
    write(&path, &cpio::rebuild(&records)?)?;
    Ok(path)
}

fn system_archive(opts: &Options) -> Result<Vec<u8>, String> {
    let path = crate::selftest_initrd(opts)?;
    std::fs::read(&path).map_err(|e| format!("{}: {e}", path.display()))
}

fn write(path: &Path, bytes: &[u8]) -> Result<(), String> {
    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent).map_err(|e| format!("{}: {e}", parent.display()))?;
    }
    std::fs::write(path, bytes).map_err(|e| format!("{}: {e}", path.display()))
}

struct Built {
    kernel: Vec<u8>,
    loader: PathBuf,
    archive: Vec<u8>,
}

impl Built {
    fn new(plan: &Plan, base: &Options) -> Result<Self, String> {
        let opts = build_options(plan, base);
        let kernel = crate::build_kernel(&opts)?;
        Ok(Self {
            kernel: std::fs::read(&kernel).map_err(|e| format!("{}: {e}", kernel.display()))?,
            loader: crate::build_hxboot(&opts)?,
            archive: system_archive(&opts)?,
        })
    }
}

fn selected<'a>(plan: &Plan, records: &[Record<'a>], replaced: &'a BTreeMap<&str, Vec<u8>>) -> Vec<Record<'a>> {
    let homes = userland::HOMES.map(|(path, ..)| path);
    records
        .iter()
        .filter(|record| plan.software.includes(record.name))
        .filter(|record| !homes.contains(&record.name) && !release::LIVE_ONLY.contains(&record.name))
        .map(|record| Record {
            data: replaced.get(record.name).map_or(record.data, Vec::as_slice),
            ..*record
        })
        .collect()
}

fn shipped(plan: &Plan) -> Plan {
    let mut software = Software::defaults(plan.arch);
    for (component, chosen) in &plan.software.components {
        let _ = software.set(&component.key, *chosen);
    }
    Plan {
        software,
        ..Plan::new(plan.arch, plan.board, Product::Installed)
    }
}

fn menu_line(plan: &Plan, base: &Options, version: &str) -> Result<String, String> {
    let cmdline = software::on_volume(&plan.software.cmdline(), release::VOLUME_MARK, version)?;
    Ok(format!("{cmdline} {}", base.cmdline).trim().to_string())
}

pub fn installed(plan: &Plan, base: &Options, out: &Path) -> Result<(), String> {
    plan.check()?;
    let built = Built::new(plan, base)?;
    let records = cpio::records(&built.archive)?;
    let replaced = plan.replaced()?;
    let home = plan.account.as_ref().map(|account| format!("home/{}", account.name));
    let mut system = selected(plan, &records, &replaced);
    system.extend(home.as_deref().map(|name| Record {
        inode: u32::MAX,
        name,
        mode: cpio::DIRECTORY | HOME_MODE,
        uid: FIRST_UID,
        gid: FIRST_UID,
        data: &[],
    }));
    system.extend(plan.account.is_none().then_some(Record {
        inode: u32::MAX - 1,
        name: SETUP_MARK,
        mode: cpio::REGULAR | MARK_MODE,
        uid: 0,
        gid: 0,
        data: &[],
    }));
    let factory = shipped(plan);
    let factory_files = factory.replaced()?;
    let defaults = selected(&factory, &records, &factory_files);
    let uuid = volume::new_uuid()?;
    let digits: String = uuid.iter().map(|byte| format!("{byte:02x}")).collect();
    let version = release::version();
    let cmdline = menu_line(plan, base, version)?;
    let initrd = image::boot_archive(&system, &cmdline)?;
    let files = root().join("target/images").join(format!("{}-boot", plan.file_name()));
    crate::fresh_dir(&files)?;
    let menu = Menu {
        version,
        cmdline: &cmdline,
        initrd_bytes: initrd.len(),
    };
    release::write_slots(&files, &menu, &digits, &built.kernel, &initrd)?;
    let efi = files.join("EFI/BOOT");
    std::fs::create_dir_all(&efi).map_err(|e| format!("{}: {e}", efi.display()))?;
    crate::copy(&built.loader, &efi.join(plan.arch.efi_name()))?;
    let boot = crate::fat_image(&files)?;
    let layout = Layout {
        firmware: plan.board_firmware()?,
        boot: &boot,
        total: plan.mebibytes * MIB,
    };
    let tree = Tree::installed(
        &system,
        &defaults,
        &release::describe(version, plan.arch, plan.board, plan.software.is_whole(plan.arch)),
    );
    let written = image::write(
        out,
        layout,
        &System {
            uuid,
            disk_password: plan.disk_password.as_deref(),
            records: &tree.records(),
        },
    );
    let _ = std::fs::remove_file(&boot);
    let _ = std::fs::remove_dir_all(&files);
    written
}

pub fn update(version: &str, board: Board, base: &Options) -> Result<Vec<u8>, String> {
    let arch = base.arch;
    let plan = Plan::new(arch, board, Product::Installed);
    let built = Built::new(&plan, base)?;
    let records = cpio::records(&built.archive)?;
    let replaced = plan.replaced()?;
    let system = selected(&plan, &records, &replaced);
    let cmdline = menu_line(&plan, base, version)?;
    let initrd = image::boot_archive(&system, &cmdline)?;
    let update = Update {
        system: &system,
        menu: Menu {
            version,
            cmdline: &cmdline,
            initrd_bytes: initrd.len(),
        },
        kernel: &built.kernel,
        initrd: &initrd,
    };
    release::archive(&update, &release::describe(version, arch, board, true))
}

fn compress(image: &Path) -> Result<PathBuf, String> {
    crate::run_tool(
        Command::new("xz")
            .args(["--force", "--threads=2", "--check=sha256"])
            .arg(image),
    )?;
    let mut name = image.as_os_str().to_owned();
    name.push(".xz");
    Ok(name.into())
}

struct Console;

impl Console {
    fn ask(&self, prompt: &str) -> Result<String, String> {
        print!("{prompt}");
        std::io::stdout().flush().map_err(|e| e.to_string())?;
        let mut line = String::new();
        match std::io::stdin().lock().read_line(&mut line) {
            Ok(0) => Err("cancelled".into()),
            Ok(_) => Ok(line.trim().to_string()),
            Err(e) => Err(e.to_string()),
        }
    }

    fn choose<T: Copy>(&self, title: &str, options: &[T], name: impl Fn(T) -> &'static str) -> Result<T, String> {
        println!("\n{title}");
        for (number, &option) in (1..).zip(options) {
            println!("  {number}) {}", name(option));
        }
        loop {
            let answer = self.ask("Choice [1]: ")?;
            let number = if answer.is_empty() {
                Ok(1)
            } else {
                answer.parse::<usize>()
            };
            match number.ok().and_then(|n| options.get(n.checked_sub(1)?)) {
                Some(&option) => return Ok(option),
                None => println!("Enter a number from 1 to {}.", options.len()),
            }
        }
    }

    fn confirm(&self, question: &str, default: bool) -> Result<bool, String> {
        let hint = if default { "[Y/n]" } else { "[y/N]" };
        loop {
            match self.ask(&format!("{question} {hint} "))?.to_ascii_lowercase().as_str() {
                "" => return Ok(default),
                "y" | "yes" => return Ok(true),
                "n" | "no" => return Ok(false),
                _ => println!("Answer y or n."),
            }
        }
    }

    fn valid(&self, prompt: &str, check: impl Fn(&str) -> Result<(), String>) -> Result<String, String> {
        loop {
            let answer = self.ask(prompt)?;
            match check(&answer) {
                Ok(()) => return Ok(answer),
                Err(e) => println!("{e}"),
            }
        }
    }

    fn secret(&self, prompt: &str) -> Result<String, String> {
        let echo = |mode: &str| Command::new("stty").arg(mode).status().is_ok_and(|s| s.success());
        if !echo("-echo") {
            return Err("cannot hide the password: stty failed".into());
        }
        let answer = self.ask(prompt);
        echo("echo");
        println!();
        answer
    }

    fn password(&self, check: impl Fn(&str) -> Result<(), String>) -> Result<String, String> {
        loop {
            let first = self.secret("Password: ")?;
            if let Err(e) = check(&first) {
                println!("{e}");
                continue;
            }
            if self.secret("Repeat the password: ")? == first {
                return Ok(first);
            }
            println!("The passwords differ.");
        }
    }

    fn software(&self, software: &mut Software) -> Result<(), String> {
        loop {
            println!("\nSoftware (the base system, shell and utilities are always included)");
            for (number, (component, chosen)) in (1..).zip(&software.components) {
                let mark = if *chosen { 'x' } else { ' ' };
                println!("  {number:2}) [{mark}] {}", component.title);
            }
            let answer = self.ask("Numbers to switch, or Enter to continue: ")?;
            if answer.is_empty() {
                return Ok(());
            }
            for word in answer.split([' ', ',']).filter(|word| !word.is_empty()) {
                let found = word
                    .parse::<usize>()
                    .ok()
                    .and_then(|n| software.components.get(n.checked_sub(1)?));
                match found.map(|(component, chosen)| (component.key.clone(), !chosen)) {
                    Some((key, wanted)) => software.set(&key, wanted)?,
                    None => println!("There is no number {word}."),
                }
            }
        }
    }

    fn plan(&self) -> Result<Plan, String> {
        println!("HamixOS builder {}", env!("CARGO_PKG_VERSION"));
        let arch = self.choose("Architecture", &ARCHES, Arch::name)?;
        let board = match Board::on(arch) {
            [only] => *only,
            boards => self.choose("Target hardware", boards, Board::title)?,
        };
        let product = match board {
            Board::Generic => self.choose("Result", &Product::ALL, Product::title)?,
            _ => Product::Installed,
        };
        let mut plan = Plan::new(arch, board, product);
        self.software(&mut plan.software)?;
        if product == Product::Live {
            return Ok(plan);
        }
        println!("\nAccount (it may run administrator commands through doas; root stays locked)");
        if self.confirm(
            "Create it now? Otherwise the system asks on its first start",
            board == Board::Generic,
        )? {
            let name = self.valid("User name: ", check_name)?;
            let password = self.password(check_password)?;
            plan.account = Some(Account { name, password });
        }
        if plan.account.is_some() && plan.software.has(DESKTOP) {
            plan.autologin = self.confirm("Start the desktop without asking for the password?", false)?;
        }
        println!("\nDisk encryption (without the password nobody can read the disk, and it cannot be recovered)");
        if self.confirm("Encrypt the system disk? It asks for a password on every start", false)? {
            plan.disk_password = Some(self.password(check_disk_password)?);
        }
        let size = self.valid(
            &format!("Image size in MiB [{DEFAULT_IMAGE_MIB}]: "),
            |answer| match answer {
                "" => Ok(()),
                text if text.parse::<u64>().is_ok_and(|n| n >= LEAST_IMAGE_MIB) => Ok(()),
                _ => Err(format!("Enter a number of MiB, at least {LEAST_IMAGE_MIB}.")),
            },
        )?;
        plan.mebibytes = size.parse().unwrap_or(DEFAULT_IMAGE_MIB);
        if plan.software.has("pantry") {
            let url = self.valid(&format!("Package repository [{}]: ", pantry::DEFAULT_URL), |answer| {
                if answer.is_empty() {
                    Ok(())
                } else {
                    pantry::check_url(answer)
                }
            })?;
            plan.repository = (!url.is_empty()).then_some(url);
        }
        while let Err(e) = plan.board_firmware() {
            println!("\n{e}");
            plan.firmware = Some(self.ask(&format!("Path to {FIRMWARE_FILE}: "))?.into());
        }
        Ok(plan)
    }
}

fn summary(plan: &Plan) {
    println!("\nArchitecture  {}", plan.arch.name());
    println!("Hardware      {}", plan.board.title());
    println!("Result        {}", plan.product.title());
    let chosen: Vec<&str> = plan
        .software
        .components
        .iter()
        .filter(|(_, chosen)| *chosen)
        .map(|(component, _)| component.key.as_str())
        .collect();
    println!("Software      {}", chosen.join(", "));
    if plan.product == Product::Installed {
        let account = plan.account.as_ref().map_or("created on the first start", |a| &a.name);
        println!("Account       {account}");
        let encryption = if plan.disk_password.is_some() {
            "password on every start"
        } else {
            "none"
        };
        println!("Encryption    {encryption}");
        println!("Size          {} MiB", plan.mebibytes);
    }
}

fn read_password(path: &str) -> Result<String, String> {
    let text = std::fs::read_to_string(path).map_err(|e| format!("{path}: {e}"))?;
    Ok(text.lines().next().unwrap_or_default().to_string())
}

pub const USAGE: &str = "\
usage: cargo xtask builder [options]

Without options the builder asks about everything.

  --arch <x86_64|aarch64>           target architecture
  --board <skip|orangepi-zero2w>    target hardware (aarch64), default skip
  --result <live|installed>         live ISO or installed .img.xz, default installed
  --with <a,b> / --without <a,b>    add or leave out software
  --user <name>                     account of the installed system; without it the first start asks for one
  --password-file <file>            file with its password on the first line
  --autologin                       start the desktop without asking for the password
  --disk-password-file <file>       encrypt the system disk with the password on the first line of the file
  --size <MiB>                      size of the installed image, default 2048
  --firmware <file>                 board boot loader, default target/firmware/<board>/u-boot-sunxi-with-spl.bin
  --repository <url>                pantry repository of the system, for example http://192.168.1.10:5000/hamixos/pantry
  --list                            list the software that can be chosen
  --debug                           build without optimisation";

struct Given {
    values: BTreeMap<String, String>,
}

impl Given {
    const VALUES: [&'static str; 11] = [
        "--arch",
        "--board",
        "--result",
        "--with",
        "--without",
        "--user",
        "--password-file",
        "--disk-password-file",
        "--size",
        "--firmware",
        "--repository",
    ];
    const FLAGS: [&'static str; 3] = ["--autologin", "--list", "--debug"];

    fn parse(args: &[String]) -> Result<Self, String> {
        let mut values = BTreeMap::new();
        let mut args = args.iter();
        while let Some(arg) = args.next() {
            let value = match arg.as_str() {
                a if Self::FLAGS.contains(&a) => String::new(),
                a if Self::VALUES.contains(&a) => args.next().ok_or_else(|| format!("{a} needs a value"))?.clone(),
                _ => return Err(USAGE.into()),
            };
            values.insert(arg.clone(), value);
        }
        Ok(Self { values })
    }

    fn get(&self, name: &str) -> Option<&str> {
        self.values.get(name).map(String::as_str)
    }

    fn has(&self, name: &str) -> bool {
        self.values.contains_key(name)
    }

    fn arch(&self) -> Result<Arch, String> {
        let name = self.get("--arch").ok_or("--arch is required")?;
        Arch::parse(name)
            .filter(|arch| ARCHES.contains(arch))
            .ok_or_else(|| format!("unsupported architecture `{name}`"))
    }

    fn plan(&self) -> Result<Plan, String> {
        let arch = self.arch()?;
        let board = match self.get("--board") {
            None => Board::Generic,
            Some(key) => *Board::on(arch)
                .iter()
                .find(|board| board.key() == key)
                .ok_or_else(|| format!("unknown {} hardware `{key}`", arch.name()))?,
        };
        let product = match self.get("--result") {
            None => Product::Installed,
            Some(key) => Product::ALL
                .into_iter()
                .find(|product| product.key() == key)
                .ok_or_else(|| format!("unknown result `{key}`"))?,
        };
        let mut plan = Plan::new(arch, board, product);
        for (option, wanted) in [("--with", true), ("--without", false)] {
            let keys = self.get(option).unwrap_or_default().split(',');
            keys.filter(|key| !key.is_empty())
                .try_for_each(|key| plan.software.set(key, wanted))?;
        }
        if let Some(name) = self.get("--user") {
            let file = self.get("--password-file").ok_or("--user needs --password-file")?;
            plan.account = Some(Account {
                name: name.into(),
                password: read_password(file)?,
            });
        }
        plan.disk_password = self.get("--disk-password-file").map(read_password).transpose()?;
        if let Some(size) = self.get("--size") {
            plan.mebibytes = size.parse().map_err(|_| "--size must be a number of MiB")?;
        }
        plan.firmware = self.get("--firmware").map(PathBuf::from);
        plan.repository = self.get("--repository").map(String::from);
        plan.autologin = self.has("--autologin");
        Ok(plan)
    }
}

fn list(arch: Arch) {
    for component in software::available(arch) {
        let default = if component.is_default { "default" } else { "" };
        println!("{:16} {:8} {}", component.key, default, component.title);
    }
}

pub fn command(args: &[String], base: &Options) -> Result<(), String> {
    let given = Given::parse(args)?;
    if given.has("--list") {
        list(given.arch().unwrap_or(Arch::X86_64));
        return Ok(());
    }
    let is_interactive = given.values.keys().all(|name| name == "--debug");
    let plan = match is_interactive {
        true if !std::io::stdin().is_terminal() => return Err(USAGE.into()),
        true => Console.plan()?,
        false => given.plan()?,
    };
    plan.check()?;
    summary(&plan);
    if is_interactive && !Console.confirm("\nBuild it?", true)? {
        return Err("cancelled".into());
    }
    let base = Options {
        release: !given.has("--debug"),
        ..base.clone()
    };
    let result = match plan.product {
        Product::Live => live(&plan, &base)?,
        Product::Installed => {
            let image = root().join("target/images").join(format!("{}.img", plan.file_name()));
            installed(&plan, &base, &image)?;
            compress(&image)?
        }
    };
    println!("\n{}", result.display());
    if plan.product == Product::Installed {
        println!(
            "Write it to a card or a disk (this erases it):\n  xz -dc {} | sudo dd of=/dev/<device> bs=4M conv=fsync",
            result.display()
        );
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn an_installed_system_has_one_person_and_no_empty_password() {
        let [(_, passwd), (_, master), (_, group)] = account_files("oleh", "$2b$10$hash").unwrap();
        assert!(passwd.contains("oleh:*:1000:1000:oleh:/home/oleh:/bin/hxsh\n"));
        assert!(!passwd.contains("live") && !master.contains("live") && !group.contains("live"));
        assert!(group.contains("wheel:*:0:root,oleh\n") && group.contains("oleh:*:1000:\n"));
        for line in master.lines() {
            assert_ne!(line.split(':').nth(1), Some(""), "{line}");
            assert_eq!(line.split(':').count(), 10, "{line}");
        }
    }

    #[test]
    fn the_console_of_an_installed_system_asks_for_a_password() {
        let mut plan = Plan::new(Arch::X86_64, Board::Generic, Product::Installed);
        plan.account = Some(Account {
            name: "oleh".into(),
            password: "long enough".into(),
        });
        let config = plan.init_config();
        assert!(config.contains("command /bin/getty -s\n"));
        assert!(!config.contains("live") && !config.contains("nook"));
        plan.autologin = true;
        let config = plan.init_config();
        assert!(config.contains("user oleh") && !config.contains("live"));
    }

    #[test]
    fn refuses_unsafe_names_and_passwords() {
        for name in ["", "root", "live", "a:b", "A", "1st", "x\ny", &"a".repeat(32)] {
            assert!(check_name(name).is_err(), "{name:?}");
        }
        assert!(check_name("oleh_2").is_ok());
        assert!(check_password("short").is_err());
        for password in ["short", "7 chars", "пароль на диск", &"a".repeat(PASSWORD_MOST + 1)] {
            assert!(check_disk_password(password).is_err(), "{password:?}");
        }
        assert!(check_disk_password("correct horse, 42").is_ok());
    }

    #[test]
    fn a_board_image_never_goes_to_another_architecture() {
        let plan = Plan::new(Arch::X86_64, Board::OrangePiZero2W, Product::Installed);
        assert!(plan.check().is_err());
        let live = Plan::new(Arch::Aarch64, Board::OrangePiZero2W, Product::Live);
        assert!(live.check().is_err());
        assert!(live.software.has(DESKTOP) && !live.software.has("audio"));
    }
}
