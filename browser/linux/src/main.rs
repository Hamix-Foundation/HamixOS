mod roles;
mod training;

use std::path::PathBuf;
use std::process::{Command, ExitCode};

use nook_browser_wayland::{Helper, Host};

fn page() -> Command {
    let mut program = Command::new(roles::OWN_PROGRAM);
    program.arg(roles::PAGE).env_clear();
    program
}

fn helper(helper: Helper) -> Option<PathBuf> {
    let (name, variable) = match helper {
        Helper::Media => ("hxweb-media", "HXWEB_MEDIA"),
        Helper::Gpu => ("hxweb-gpu", "HXWEB_GPU"),
    };
    let beside = || Some(std::env::current_exe().ok()?.with_file_name(name));
    let path = std::env::var_os(variable).map(PathBuf::from).or_else(beside)?;
    path.is_file().then_some(path)
}

fn run() -> std::io::Result<()> {
    let host = Host {
        faces: roles::faces().ok_or(std::io::ErrorKind::InvalidData)?,
        connections: "rustls with AWS-LC",
        page,
        helper,
        opener: "xdg-open",
        look: None,
    };
    nook_browser_wayland::run(host, std::env::args().nth(1).as_deref())
}

fn main() -> ExitCode {
    if let Some(code) = roles::run() {
        return code;
    }
    match run() {
        Ok(()) => ExitCode::SUCCESS,
        Err(e) => {
            eprintln!("nook-browser: {e}");
            ExitCode::FAILURE
        }
    }
}
