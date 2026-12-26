use std::io::{BufRead, Write};
use std::os::unix::fs::OpenOptionsExt;
use std::path::Path;
use std::time::{Duration, Instant};

use hxposix::wireless::{self, Activity, Failure, Known, MASTER_BYTES, NAME_BYTES, Network, Security};
use hxposix::{ENODEV, fd, terminal};

use crate::util::{Status, Tool};

const USAGE: &str = "[status | scan | join name | leave | forget name | keep]";
const STORE: &str = "/etc/wireless.keys";
const FRESH_STORE: &str = "/etc/wireless.keys.new";
const STORE_MODE: u32 = 0o600;
const OPEN: &str = "open";
const PATIENCE: Duration = Duration::from_secs(20);
const POLL: Duration = Duration::from_millis(100);

type Outcome = Result<(), String>;

fn shown(name: &[u8]) -> String {
    String::from_utf8_lossy(name)
        .chars()
        .map(|c| if c.is_control() { '?' } else { c })
        .collect()
}

fn failure_text(failure: Failure) -> &'static str {
    match failure {
        Failure::NotFound => "the network is not in range",
        Failure::NeedsPassphrase => "the network needs a password",
        Failure::Unsupported => "the network uses a protection that is not supported",
        Failure::Refused => "the network refused the connection",
        Failure::NoAnswer => "the network does not answer",
        Failure::WrongPassphrase => "the password is wrong",
    }
}

fn describe(e: hxposix::Errno) -> String {
    match e {
        ENODEV => "no wireless adapter".into(),
        e => e.describe(),
    }
}

fn status() -> Outcome {
    let state = wireless::state().map_err(describe)?;
    let name = shown(&state.name);
    match state.activity {
        Activity::Connected => println!("connected to {name}"),
        Activity::Joining => println!("joining {name}"),
        Activity::Scanning => println!("searching"),
        Activity::Idle => println!("not connected"),
    }
    if let Some(failure) = state.failure {
        println!("last attempt: {}", failure_text(failure));
    }
    Ok(())
}

fn settled() -> Result<wireless::State, String> {
    let started = Instant::now();
    loop {
        let state = wireless::state().map_err(describe)?;
        let is_busy = matches!(state.activity, Activity::Scanning | Activity::Joining);
        if !is_busy || started.elapsed() > PATIENCE {
            return Ok(state);
        }
        std::thread::sleep(POLL);
    }
}

fn row(network: &Network) {
    let security = match network.security {
        Security::Open => "open",
        Security::Wpa2 => "WPA2",
        Security::Wpa3 => "WPA3",
        Security::Unsupported => "unsupported",
    };
    let mark = if network.is_current { '*' } else { ' ' };
    let (name, channel, quality) = (shown(&network.name), network.channel, network.quality);
    println!("{mark} {name:<NAME_BYTES$} {channel:>7} {quality:>5}% {security}");
}

fn scan() -> Outcome {
    wireless::scan().map_err(describe)?;
    settled()?;
    let networks = wireless::networks().map_err(describe)?;
    println!("  {:<NAME_BYTES$} {:>7} {:>6} security", "network", "channel", "signal");
    networks.iter().for_each(row);
    Ok(())
}

fn ask_passphrase(name: &str) -> Option<String> {
    let saved = terminal::attributes(fd::STDIN).ok();
    if let Some(modes) = &saved {
        let _ = terminal::set_attributes_now(fd::STDIN, &terminal::without_echo(modes));
    }
    print!("Password for {name} (empty for a known or open network): ");
    let _ = std::io::stdout().flush();
    let mut line = String::new();
    let read = std::io::stdin().lock().read_line(&mut line);
    if let Some(modes) = &saved {
        let _ = terminal::set_attributes_now(fd::STDIN, modes);
    }
    println!();
    read.ok().map(|_| line.trim_end_matches(['\r', '\n']).to_string())
}

fn join(name: &str) -> Outcome {
    let passphrase = ask_passphrase(name).ok_or("no password given")?;
    wireless::join(name.as_bytes(), &passphrase).map_err(|e| match e {
        hxposix::EINVAL => "a password has 8 to 63 characters".into(),
        e => describe(e),
    })?;
    let started = Instant::now();
    loop {
        let state = wireless::state().map_err(describe)?;
        match (state.activity, state.failure) {
            (Activity::Connected, _) => {
                println!("connected to {name}");
                return Ok(());
            }
            (Activity::Idle, Some(failure)) => return Err(failure_text(failure).into()),
            _ if started.elapsed() > PATIENCE => return Err("no answer in time".into()),
            _ => std::thread::sleep(POLL),
        }
    }
}

fn hex(bytes: &[u8]) -> String {
    bytes.iter().map(|byte| format!("{byte:02x}")).collect()
}

fn bytes(text: &str) -> Option<Vec<u8>> {
    let is_plain = text.len().is_multiple_of(2) && text.bytes().all(|b| b.is_ascii_hexdigit());
    is_plain.then(|| {
        let pairs = (0..text.len()).step_by(2);
        pairs
            .filter_map(|at| u8::from_str_radix(&text[at..at + 2], 16).ok())
            .collect()
    })
}

fn parse(line: &str) -> Option<Known> {
    let (name, master) = line.split_once(' ')?;
    let name = bytes(name).filter(|name| (1..=NAME_BYTES).contains(&name.len()))?;
    let master = match master {
        OPEN => None,
        text => Some(<[u8; MASTER_BYTES]>::try_from(bytes(text)?).ok()?),
    };
    Some(Known { name, master })
}

fn save(known: &[Known]) -> std::io::Result<()> {
    let _ = std::fs::remove_file(FRESH_STORE);
    let mut file = std::fs::OpenOptions::new()
        .write(true)
        .create_new(true)
        .mode(STORE_MODE)
        .open(FRESH_STORE)?;
    for network in known {
        let master = network.master.map_or_else(|| OPEN.into(), |master| hex(&master));
        writeln!(file, "{} {master}", hex(&network.name))?;
    }
    file.sync_all()?;
    std::fs::rename(FRESH_STORE, STORE)
}

fn keep() -> Outcome {
    if wireless::state().is_err() {
        return Ok(());
    }
    if Path::new(STORE).exists() {
        let text = std::fs::read_to_string(STORE).map_err(|e| format!("{STORE}: {e}"))?;
        for (number, line) in text.lines().enumerate() {
            match parse(line) {
                Some(known) => wireless::remember(&known).map_err(describe)?,
                None => eprintln!("wlanctl: {STORE}:{}: not a network", number + 1),
            }
        }
    }
    let mut saved = wireless::known().map_err(describe)?;
    loop {
        wireless::wait_for_change().map_err(describe)?;
        let known = wireless::known().map_err(describe)?;
        if known != saved {
            save(&known).map_err(|e| format!("{STORE}: {e}"))?;
            saved = known;
        }
    }
}

pub fn wlanctl(tool: &mut Tool, args: &[String]) -> Status {
    let words: Vec<&str> = args.iter().map(String::as_str).collect();
    let outcome = match words[..] {
        [] | ["status"] => status(),
        ["scan"] => scan(),
        ["join", name] => join(name),
        ["leave"] => wireless::leave().map_err(describe),
        ["forget", name] => wireless::forget(name.as_bytes()).map_err(describe),
        ["keep"] => keep(),
        _ => return tool.usage(USAGE),
    };
    match outcome {
        Ok(()) => 0,
        Err(e) => {
            tool.warn(e);
            1
        }
    }
}
