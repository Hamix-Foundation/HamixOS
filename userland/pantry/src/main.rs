use hxlibc_link as _;

mod etc;
mod fetch;
mod http;
mod keys;
mod ops;
mod repo;
mod store;
mod system;

use std::fmt::Display;
use std::process::ExitCode;

use hxpantry::compare_versions;

use crate::repo::Loaded;
use crate::store::{Installed, Lock};
use crate::system::SystemError;

const USAGE: &str = "usage: pantry <command> [arguments]

  update               download and verify the package lists
  search <words>       search names and summaries
  info <package>       details of a package
  install <package>... install packages and what they need
  remove <package>...  remove packages and dependencies nothing needs any more
  upgrade              upgrade the system and every installed package
  system               version of the system and what is offered
  system upgrade [--all-software]   upgrade only the system
  system rollback      return to the previous system at the next start
  list [--available]   installed packages (or everything available)
  files <package>      files a package installed
  owner <path>         which package a file belongs to
  repos                configured repositories
  repos set <name> <url>   add a repository or change its address
  repos remove <name>      forget a repository";

type Outcome = Result<(), String>;

fn text<E: Display>(e: E) -> String {
    e.to_string()
}

fn human(bytes: u64) -> String {
    const UNITS: [&str; 4] = ["B", "KiB", "MiB", "GiB"];
    let mut value = bytes as f64;
    let mut unit = 0;
    while value >= 1024.0 && unit + 1 < UNITS.len() {
        value /= 1024.0;
        unit += 1;
    }
    match unit {
        0 => format!("{bytes} B"),
        _ => format!("{value:.1} {}", UNITS[unit]),
    }
}

fn update() -> Outcome {
    let _lock = Lock::take().map_err(text)?;
    let mut failed = false;
    for repository in repo::repositories().map_err(text)? {
        match repo::update(&repository) {
            Ok(index) => {
                println!(
                    "{}: {} packages (serial {}, signature verified)",
                    repository.name,
                    index.packages.len(),
                    index.serial
                );
                if let Some(days) = repo::days_since_signed(&index) {
                    eprintln!(
                        "pantry: {}: the index was signed {days} days ago, newer packages may be withheld from you",
                        repository.name
                    );
                }
            }
            Err(e) => {
                eprintln!("pantry: {e}");
                failed = true;
            }
        }
    }
    match failed {
        true => Err("some repositories were not updated".into()),
        false => Ok(()),
    }
}

fn installed() -> Result<Vec<Installed>, String> {
    store::installed().map_err(text)
}

fn search(words: &[String]) -> Outcome {
    let loaded = repo::load().map_err(text)?;
    let words: Vec<String> = words.iter().map(|w| w.to_lowercase()).collect();
    for l in &loaded {
        for p in &l.index.packages {
            let haystack = format!("{} {}", p.name, p.summary).to_lowercase();
            if words.iter().all(|w| haystack.contains(w)) {
                println!("{} {} - {}", p.name, p.version, p.summary);
            }
        }
    }
    Ok(())
}

fn info(name: &str) -> Outcome {
    let loaded = repo::load().map_err(text)?;
    let (l, p) = repo::find(&loaded, name, None).ok_or_else(|| format!("no package named {name}"))?;
    let state = installed()?
        .into_iter()
        .find(|i| i.name == name)
        .map_or("not installed".to_string(), |i| format!("installed {}", i.version));
    println!("name:        {}", p.name);
    println!("version:     {}", p.version);
    println!("summary:     {}", p.summary);
    println!("license:     {}", p.license);
    println!(
        "depends:     {}",
        if p.depends.is_empty() {
            "-".to_string()
        } else {
            p.depends.join(" ")
        }
    );
    println!("repository:  {}", l.repository.name);
    println!("download:    {}", human(p.size));
    println!("installed:   {}", human(p.installed_size));
    println!("state:       {state}");
    Ok(())
}

fn apply(loaded: &[Loaded], wanted: &[String], explicit: bool) -> Outcome {
    let mut current = installed()?;
    let plan = ops::plan(loaded, wanted, &current).map_err(text)?;
    if plan.is_empty() {
        println!("nothing to do");
        return Ok(());
    }
    let total: u64 = plan.iter().map(|(_, p)| p.size).sum();
    println!(
        "installing {} ({} to download)",
        plan.iter()
            .map(|(_, p)| format!("{} {}", p.name, p.version))
            .collect::<Vec<_>>()
            .join(", "),
        human(total)
    );
    for (l, p) in plan {
        let asked = explicit && wanted.contains(&p.name);
        let record = ops::install(l, p, asked, &current).map_err(text)?;
        println!(
            "installed {} {} ({} files)",
            record.name,
            record.version,
            record.files.len()
        );
        current.retain(|i| i.name != record.name);
        current.push(record);
    }
    Ok(())
}

fn install(names: &[String]) -> Outcome {
    if names.is_empty() {
        return Err("install what?".into());
    }
    let _lock = Lock::take().map_err(text)?;
    let loaded = repo::load().map_err(text)?;
    apply(&loaded, names, true)
}

fn show_system() -> Outcome {
    let running = system::running().map_err(text)?;
    println!("running:     HamixOS {} ({})", running.version, running.package);
    if let Ok(next) = system::next_version()
        && next != running.version
    {
        println!("next start:  HamixOS {next}");
    }
    let loaded = repo::load().map_err(text)?;
    match system::offered(&loaded, &running) {
        Some((l, p)) => println!(
            "offered:     HamixOS {} from {} ({})",
            p.version,
            l.repository.name,
            human(p.size)
        ),
        None => println!("offered:     nothing newer"),
    }
    Ok(())
}

fn upgrade_system(loaded: &[Loaded], accepts_all: bool) -> Result<bool, SystemError> {
    let running = system::running()?;
    let Some((l, p)) = system::offered(loaded, &running) else {
        return Ok(false);
    };
    println!(
        "upgrading HamixOS {} to {} ({} to download)",
        running.version,
        p.version,
        human(p.size)
    );
    for path in system::upgrade(l, p, &running, accepts_all)? {
        println!("kept your {}", path.display());
    }
    println!("HamixOS {} is ready, restart to use it", p.version);
    Ok(true)
}

fn system_only(accepts_all: bool) -> Outcome {
    let _lock = Lock::take().map_err(text)?;
    let loaded = repo::load().map_err(text)?;
    if !upgrade_system(&loaded, accepts_all).map_err(text)? {
        println!("the system is up to date");
    }
    Ok(())
}

fn roll_back() -> Outcome {
    let _lock = Lock::take().map_err(text)?;
    let version = system::rollback().map_err(text)?;
    println!("the next start uses HamixOS {version}");
    Ok(())
}

fn upgrade() -> Outcome {
    let _lock = Lock::take().map_err(text)?;
    let loaded = repo::load().map_err(text)?;
    let renewed = match upgrade_system(&loaded, false) {
        Err(SystemError::NotInstalled) => false,
        Err(e @ (SystemError::Chosen | SystemError::RestartFirst(_))) => {
            eprintln!("pantry: {e}");
            false
        }
        done => done.map_err(text)?,
    };
    let stale: Vec<String> = installed()?
        .into_iter()
        .filter(|i| {
            repo::find(&loaded, &i.name, Some(&i.repository))
                .is_some_and(|(_, p)| compare_versions(&p.version, &i.version).is_gt())
        })
        .map(|i| i.name)
        .collect();
    match stale.is_empty() {
        true => {
            if !renewed {
                println!("everything is up to date");
            }
            Ok(())
        }
        false => apply(&loaded, &stale, false),
    }
}

fn remove(names: &[String]) -> Outcome {
    if names.is_empty() {
        return Err("remove what?".into());
    }
    let _lock = Lock::take().map_err(text)?;
    let mut current = installed()?;
    for name in names {
        if !current.iter().any(|i| &i.name == name) {
            return Err(ops::OpError::NotInstalled(name.clone()).to_string());
        }
    }
    current.retain(|i| !names.contains(&i.name));
    if let Some(user) = names.iter().find_map(|n| ops::dependents(n, &current).map(|u| (n, u))) {
        return Err(ops::OpError::Needed(user.0.clone(), user.1.name.clone()).to_string());
    }
    let mut doomed: Vec<Installed> = installed()?.into_iter().filter(|i| names.contains(&i.name)).collect();
    doomed.extend(ops::orphans(&current));
    for record in doomed {
        ops::uninstall(&record).map_err(text)?;
        println!("removed {} {}", record.name, record.version);
    }
    Ok(())
}

fn list(available: bool) -> Outcome {
    let current = installed()?;
    if !available {
        for i in &current {
            println!(
                "{} {}{}",
                i.name,
                i.version,
                if i.explicit { "" } else { " (dependency)" }
            );
        }
        return Ok(());
    }
    for l in repo::load().map_err(text)? {
        for p in &l.index.packages {
            let mark = match current.iter().find(|i| i.name == p.name) {
                Some(i) if i.version == p.version => " [installed]".to_string(),
                Some(i) => format!(" [installed {}]", i.version),
                None => String::new(),
            };
            println!("{} {} ({}){mark}", p.name, p.version, l.repository.name);
        }
    }
    Ok(())
}

fn files(name: &str) -> Outcome {
    let record = installed()?
        .into_iter()
        .find(|i| i.name == name)
        .ok_or_else(|| format!("{name} is not installed"))?;
    for file in record.files {
        println!("/{file}");
    }
    Ok(())
}

fn owner(path: &str) -> Outcome {
    let relative = path.trim_start_matches('/');
    match installed()?.into_iter().find(|i| i.files.iter().any(|f| f == relative)) {
        Some(i) => {
            println!("/{relative} belongs to {} {}", i.name, i.version);
            Ok(())
        }
        None => Err(format!("no package owns /{relative}")),
    }
}

fn repos() -> Outcome {
    for r in repo::repositories().map_err(text)? {
        println!("{} {} ({})", r.name, r.url, repo::ARCH);
    }
    Ok(())
}

fn point_repository(name: &str, url: &str) -> Outcome {
    let _lock = Lock::take().map_err(text)?;
    let url = repo::point(name, url).map_err(text)?;
    println!("{name} is at {url} now, run `pantry update`");
    Ok(())
}

fn drop_repository(name: &str) -> Outcome {
    let _lock = Lock::take().map_err(text)?;
    repo::drop_repository(name).map_err(text)?;
    println!("forgot {name}");
    Ok(())
}

fn run(args: &[String]) -> Outcome {
    let rest = args.get(1..).unwrap_or_default();
    match (args.first().map(String::as_str), rest) {
        (Some("update"), []) => update(),
        (Some("search"), words) if !words.is_empty() => search(words),
        (Some("info"), [name]) => info(name),
        (Some("install"), names) => install(names),
        (Some("remove"), names) => remove(names),
        (Some("upgrade"), []) => upgrade(),
        (Some("system"), []) => show_system(),
        (Some("system"), [verb]) if verb == "upgrade" => system_only(false),
        (Some("system"), [verb, flag]) if verb == "upgrade" && flag == "--all-software" => system_only(true),
        (Some("system"), [verb]) if verb == "rollback" => roll_back(),
        (Some("list"), []) => list(false),
        (Some("list"), [flag]) if flag == "--available" => list(true),
        (Some("files"), [name]) => files(name),
        (Some("owner"), [path]) => owner(path),
        (Some("repos"), []) => repos(),
        (Some("repos"), [verb, name, url]) if verb == "set" => point_repository(name, url),
        (Some("repos"), [verb, name]) if verb == "remove" => drop_repository(name),
        _ => Err(USAGE.into()),
    }
}

fn main() -> ExitCode {
    let args: Vec<String> = std::env::args().skip(1).collect();
    if let [mode, url, limit] = args.as_slice()
        && mode == fetch::MODE
    {
        return fetch::serve(url, limit);
    }
    match run(&args) {
        Ok(()) => ExitCode::SUCCESS,
        Err(message) => {
            eprintln!("pantry: {message}");
            ExitCode::FAILURE
        }
    }
}
