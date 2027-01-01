use std::io::{Read, Write};
use std::os::unix::fs::OpenOptionsExt;
use std::path::{Path, PathBuf};
use std::time::{SystemTime, UNIX_EPOCH};

use hxpantry::{
    Index, KEY_NOTICE, KeyNotice, ListFiles, PACKAGE_LIST, Package, PublicKey, SYSTEM_LIST, SecretKey, Signature, tar,
};

use crate::board::Board;
use crate::{Arch, Options, builder, ports, release, root, userland};

pub const REPOSITORY: &str = hxpantry::SYSTEM_REPOSITORY;
pub const DEFAULT_URL: &str = "http://hamixfoundation.org/hamixos/pantry";
pub const REPOSITORIES_PATH: &str = "etc/pantry/repositories";
const KEY_VARIABLE: &str = "HAMIXOS_PANTRY_KEY";
const ROOT_KEY_VARIABLE: &str = "HAMIXOS_PANTRY_ROOT_KEY";
const ROOT_PUBLIC_KEY: &str = "ROOT.pub";
const SEED_BYTES: usize = 32;
const EXECUTABLE: u32 = 0o755;
const DATA: u32 = 0o644;
pub const IMAGE_DIRECTORIES: [&str; 7] = [
    "etc/pantry",
    "etc/pantry/keys",
    "etc/pantry/roots",
    "var/lib",
    "var/lib/pantry",
    "var/cache",
    "var/cache/pantry",
];

struct Recipe {
    name: String,
    version: String,
    summary: String,
    license: String,
    files: Vec<(String, PathBuf)>,
}

pub fn key_path() -> PathBuf {
    match std::env::var_os(KEY_VARIABLE) {
        Some(path) => PathBuf::from(path),
        None => {
            let home = std::env::var_os("HOME")
                .map(PathBuf::from)
                .unwrap_or_else(|| root().join("target"));
            home.join(".config/hamixos/pantry").join(format!("{REPOSITORY}.key"))
        }
    }
}

fn generate_seed(path: &Path) -> Result<[u8; SEED_BYTES], String> {
    let mut seed = [0u8; SEED_BYTES];
    std::fs::File::open("/dev/urandom")
        .and_then(|mut f| f.read_exact(&mut seed))
        .map_err(|e| format!("/dev/urandom: {e}"))?;
    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent).map_err(|e| format!("{}: {e}", parent.display()))?;
    }
    let mut hex = [0u8; 2 * SEED_BYTES];
    hxsign::to_hex(&seed, &mut hex).ok_or("hex")?;
    let mut file = std::fs::OpenOptions::new()
        .write(true)
        .create_new(true)
        .mode(0o600)
        .open(path)
        .map_err(|e| format!("{}: {e}", path.display()))?;
    file.write_all(&hex)
        .and_then(|()| file.write_all(b"\n"))
        .map_err(|e| format!("{}: {e}", path.display()))?;
    println!("pantry: created a new signing key at {}", path.display());
    Ok(seed)
}

fn root_key_path() -> PathBuf {
    match std::env::var_os(ROOT_KEY_VARIABLE) {
        Some(path) => PathBuf::from(path),
        None => key_path().with_file_name(format!("{REPOSITORY}.root.key")),
    }
}

fn notice_dir() -> PathBuf {
    key_path().with_file_name(format!("{REPOSITORY}.notice"))
}

struct Notice {
    notice: KeyNotice,
    root: PublicKey,
    files: Vec<(&'static str, String)>,
}

impl Notice {
    fn load(dir: &Path) -> Result<Self, String> {
        let text = |file: &str| {
            let path = dir.join(file);
            std::fs::read_to_string(&path).map_err(|e| format!("{}: {e}", path.display()))
        };
        let root = PublicKey::parse(&text(ROOT_PUBLIC_KEY)?).map_err(|e| format!("{ROOT_PUBLIC_KEY}: {e:?}"))?;
        let files = KEY_NOTICE
            .all()
            .into_iter()
            .map(|file| Ok((file, text(file)?)))
            .collect::<Result<Vec<_>, String>>()?;
        let notice = read_notice(dir, &root)?;
        Ok(Self { notice, root, files })
    }

    fn sign(dir: &Path, root: &SecretKey, generation: u64, key: PublicKey) -> Result<(), String> {
        let text = KeyNotice {
            repository: REPOSITORY.into(),
            generation,
            key,
        }
        .render();
        let signature = Signature::create(REPOSITORY, root, text.as_bytes()).render();
        std::fs::create_dir_all(dir).map_err(|e| format!("{}: {e}", dir.display()))?;
        write_text(dir, ROOT_PUBLIC_KEY, &root.public().render())?;
        write_text(dir, KEY_NOTICE.signature, &signature.classic)?;
        write_text(dir, KEY_NOTICE.lasting_signature, &signature.lasting)?;
        write_text(dir, KEY_NOTICE.index, &text)
    }

    fn current() -> Result<Self, String> {
        let dir = notice_dir();
        if !dir.join(KEY_NOTICE.index).exists() {
            let root = SecretKey::new(&seed_at(&root_key_path())?);
            Self::sign(&dir, &root, 1, SecretKey::new(&signing_seed()?).public())?;
            println!(
                "pantry: keep {} on a medium that is not connected to this computer",
                root_key_path().display()
            );
        }
        let notice = Self::load(&dir)?;
        match notice.notice.key == SecretKey::new(&signing_seed()?).public() {
            true => Ok(notice),
            false => Err(format!(
                "{} names another signing key than {}; `cargo xtask pantry-key` replaces the key",
                dir.display(),
                key_path().display()
            )),
        }
    }
}

fn write_text(dir: &Path, file: &str, text: &str) -> Result<(), String> {
    let path = dir.join(file);
    std::fs::write(&path, text).map_err(|e| format!("{}: {e}", path.display()))
}

pub fn read_notice(dir: &Path, root: &PublicKey) -> Result<KeyNotice, String> {
    let text = |file: &str| {
        let path = dir.join(file);
        std::fs::read_to_string(&path).map_err(|e| format!("{}: {e}", path.display()))
    };
    let signature = Signature::parse(&text(KEY_NOTICE.signature)?, Some(&text(KEY_NOTICE.lasting_signature)?))
        .map_err(|e| format!("{}: {e:?}", KEY_NOTICE.signature))?;
    KeyNotice::verified(REPOSITORY, &text(KEY_NOTICE.index)?, &signature, root)
        .map_err(|e| format!("{}: {e:?}", KEY_NOTICE.index))
}

pub fn root_public_key() -> Result<PublicKey, String> {
    Notice::current().map(|notice| notice.root)
}

pub fn replace_key() -> Result<(), String> {
    let (path, root_path) = (key_path(), root_key_path());
    if !root_path.exists() {
        return Err(format!(
            "{}: the root key is needed; connect its medium or set {ROOT_KEY_VARIABLE}",
            root_path.display()
        ));
    }
    let root = SecretKey::new(&seed_at(&root_path)?);
    let old = Notice::load(&notice_dir())?;
    if old.root != root.public() {
        return Err(format!("{}: not the root key of this repository", root_path.display()));
    }
    let generation = old.notice.generation + 1;
    let signs_now = path.exists() && SecretKey::new(&signing_seed()?).public() == old.notice.key;
    if signs_now {
        let retired = path.with_extension(format!("key.{}", old.notice.generation));
        if retired.exists() {
            return Err(format!("{}: already exists", retired.display()));
        }
        std::fs::rename(&path, &retired).map_err(|e| format!("{}: {e}", path.display()))?;
        println!("pantry: the old key is now {}", retired.display());
    }
    Notice::sign(
        &notice_dir(),
        &root,
        generation,
        SecretKey::new(&signing_seed()?).public(),
    )?;
    println!("pantry: key {generation} signs from now on; `cargo xtask publish` tells it to installed systems");
    Ok(())
}

fn signing_seed() -> Result<[u8; SEED_BYTES], String> {
    seed_at(&key_path())
}

fn seed_at(path: &Path) -> Result<[u8; SEED_BYTES], String> {
    match std::fs::read_to_string(path) {
        Ok(text) => {
            hxsign::from_hex(text.trim().as_bytes()).ok_or_else(|| format!("{}: not a hex key", path.display()))
        }
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => generate_seed(path),
        Err(e) => Err(format!("{}: {e}", path.display())),
    }
}

pub fn repository_list(url: &str) -> String {
    format!(
        "# <name> <url>, one repository on a line; the address holds <arch>/INDEX\n\
         # change it with: pantry repos set {REPOSITORY} http://192.168.1.10:5000/hamixos/pantry\n\
         {REPOSITORY} {url}\n"
    )
}

pub fn check_url(url: &str) -> Result<(), String> {
    let rest = url
        .strip_prefix("http://")
        .ok_or("the repository address starts with http://")?;
    match rest.is_empty() || rest.starts_with('/') || rest.contains(|c: char| c.is_whitespace() || c.is_control()) {
        true => Err(format!("{url:?} is not a repository address")),
        false => Ok(()),
    }
}

pub fn public_key_text() -> Result<String, String> {
    Ok(SecretKey::new(&signing_seed()?).public().render())
}

pub fn image_files() -> Result<Vec<(String, Vec<u8>)>, String> {
    let current = Notice::current()?;
    Ok(vec![
        (REPOSITORIES_PATH.to_string(), repository_list(DEFAULT_URL).into_bytes()),
        (
            format!("etc/pantry/roots/{REPOSITORY}.pub"),
            current.root.render().into_bytes(),
        ),
        (
            format!("etc/pantry/keys/{REPOSITORY}.key"),
            current.notice.render().into_bytes(),
        ),
    ])
}

fn clicker(programs: &Path) -> Recipe {
    let data = root().join("packages/clicker/data");
    Recipe {
        name: "clicker".into(),
        version: "1.0.0".into(),
        summary: "Spark, a small clicker game for Nook".into(),
        license: "GPL-3.0-or-later".into(),
        files: vec![
            ("usr/local/bin/clicker".into(), programs.join("clicker")),
            (
                "usr/local/share/applications/clicker.desktop".into(),
                data.join("clicker.desktop"),
            ),
            (
                "usr/local/share/icons/hicolor/scalable/apps/clicker.svg".into(),
                data.join("clicker.svg"),
            ),
        ],
    }
}

fn port_recipe(arch: Arch, port: &ports::Port, version: &str) -> Result<Recipe, String> {
    ports::build(arch, port.name)?;
    Ok(Recipe {
        name: port.name.into(),
        version: version.into(),
        summary: match port.name {
            "hello-wayland" => "The smallest Wayland client: a cat in a window".into(),
            other => format!("{other}, ported from Linux"),
        },
        license: port.license.into(),
        files: ports::files_under(&ports::package_root(arch, port.name)),
    })
}

fn directories_of(files: &[(String, PathBuf)]) -> Vec<String> {
    let mut directories: Vec<String> = Vec::new();
    for (path, _) in files {
        let mut prefix = String::new();
        for part in Path::new(path)
            .parent()
            .into_iter()
            .flat_map(|p| p.iter())
            .filter_map(|p| p.to_str())
        {
            if !prefix.is_empty() {
                prefix.push('/');
            }
            prefix.push_str(part);
            if hxpantry::install_path(&prefix).is_some() && !directories.contains(&prefix) {
                directories.push(prefix.clone());
            }
        }
    }
    directories.sort();
    directories
}

fn archive(recipe: &Recipe) -> Result<(Vec<u8>, u64), String> {
    let mut out = Vec::new();
    let mut installed = 0;
    let name = &recipe.name;
    for directory in directories_of(&recipe.files) {
        tar::append_directory(&mut out, &directory, EXECUTABLE).map_err(|e| format!("{name}: {directory}: {e:?}"))?;
    }
    let mut files = recipe.files.clone();
    files.sort();
    for (path, source) in files {
        if hxpantry::install_path(&path) != Some(path.as_str()) {
            return Err(format!("{name}: {path} is outside {}", hxpantry::INSTALL_PREFIX));
        }
        let data = std::fs::read(&source).map_err(|e| format!("{}: {e}", source.display()))?;
        let mode = if path.contains("/bin/") { EXECUTABLE } else { DATA };
        tar::append_file(&mut out, &path, mode, &data).map_err(|e| format!("{name}: {path}: {e:?}"))?;
        installed += data.len() as u64;
    }
    tar::finish(&mut out);
    Ok((out, installed))
}

fn stripped_programs(arch: Arch) -> Result<PathBuf, String> {
    userland::build(arch, crate::board::Board::Generic, &[], false)?;
    let built = userland::output_dir(arch, false);
    let out = built.join("packages");
    std::fs::create_dir_all(&out).map_err(|e| format!("{}: {e}", out.display()))?;
    for program in userland::PACKAGED_PROGRAMS {
        userland::strip_debug(&built.join(program), &out.join(program))?;
    }
    Ok(out)
}

pub fn default_output() -> PathBuf {
    root().join("target/pantry/repo")
}

pub fn build(base: &Options, version: &str, out: &Path) -> Result<PathBuf, String> {
    let (arch, with_ports) = (base.arch, base.ports);
    let key = SecretKey::new(&signing_seed()?);
    let programs = stripped_programs(arch)?;
    let mut recipes = vec![clicker(&programs)];
    if with_ports {
        for port in ports::packaged() {
            recipes.push(port_recipe(arch, port, port.package.unwrap_or_default())?);
        }
    }
    let dir = out.join(arch.name());
    if dir.exists() {
        std::fs::remove_dir_all(&dir).map_err(|e| format!("{}: {e}", dir.display()))?;
    }
    std::fs::create_dir_all(&dir).map_err(|e| format!("{}: {e}", dir.display()))?;
    for (file, text) in &Notice::current()?.files {
        write_text(&dir, file, text)?;
    }
    let mut packages = Vec::new();
    for recipe in &recipes {
        let (bytes, installed_size) = archive(recipe)?;
        packages.push(publish(&dir, recipe, arch, &bytes, installed_size)?);
    }
    write_index(&dir, arch, &key, PACKAGE_LIST, packages)?;
    let mut systems = Vec::new();
    for &board in Board::on(arch) {
        let bytes = builder::update(version, board, base)?;
        let recipe = Recipe {
            name: release::package_name(board),
            version: version.into(),
            summary: format!("HamixOS for {}", board.key()),
            license: "GPL-3.0-or-later".into(),
            files: Vec::new(),
        };
        systems.push(publish(&dir, &recipe, arch, &bytes, bytes.len() as u64)?);
    }
    write_index(&dir, arch, &key, SYSTEM_LIST, systems)?;
    println!("pantry: signed lists in {}", dir.display());
    Ok(dir)
}

fn publish(dir: &Path, recipe: &Recipe, arch: Arch, bytes: &[u8], installed_size: u64) -> Result<Package, String> {
    let file = hxpantry::archive_name(&recipe.name, &recipe.version, arch.name());
    std::fs::write(dir.join(&file), bytes).map_err(|e| format!("{file}: {e}"))?;
    println!(
        "pantry: {} {} for {} ({} bytes)",
        recipe.name,
        recipe.version,
        arch.name(),
        bytes.len()
    );
    Ok(Package {
        name: recipe.name.clone(),
        version: recipe.version.clone(),
        summary: recipe.summary.clone(),
        license: recipe.license.clone(),
        depends: Vec::new(),
        archive: file,
        size: bytes.len() as u64,
        installed_size,
        sha256: hxsign::sha256(bytes),
    })
}

fn write_index(
    dir: &Path,
    arch: Arch,
    key: &SecretKey,
    files: ListFiles,
    packages: Vec<Package>,
) -> Result<(), String> {
    let serial = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_err(|e| e.to_string())?
        .as_secs();
    let index = Index {
        repository: REPOSITORY.into(),
        arch: arch.name().into(),
        serial,
        packages,
    };
    let text = index.render();
    Index::parse(&text).map_err(|e| format!("generated index does not parse: {e:?}"))?;
    let signature = Signature::create(REPOSITORY, key, text.as_bytes()).render();
    files
        .all()
        .into_iter()
        .zip([text, signature.classic, signature.lasting])
        .try_for_each(|(file, data)| std::fs::write(dir.join(file), data).map_err(|e| format!("{file}: {e}")))
}
