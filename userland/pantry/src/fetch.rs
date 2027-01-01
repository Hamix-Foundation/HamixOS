use std::env::current_exe;
use std::io::{self, Read, Write};
use std::process::{Command, ExitCode, Stdio};

use hxposix::{Errno, confine, user};

use crate::http::{self, HttpError, Url};

pub const MODE: &str = "--fetch";
const DOWNLOADER: &str = "_pantry";
const PROMISES: &str = "stdio rpath inet dns";
const STATUS_WORD: &str = "status ";
const LONGEST_FAILURE: usize = 1024;
const SUPERUSER: u32 = 0;

fn give_up_privileges() -> Result<(), String> {
    let describe = |e: Errno| format!("cannot give up privileges: {}", e.describe());
    let downloader = match user::euid() {
        SUPERUSER => Some(user::by_name(DOWNLOADER).ok_or(format!("there is no user {DOWNLOADER}"))?),
        _ => None,
    };
    if let Some(downloader) = downloader {
        user::become_user(&downloader).map_err(describe)?;
    }
    confine::see_only_network_files().map_err(describe)?;
    confine::pledge(PROMISES).map_err(describe)
}

fn download(url: &str, limit: &str) -> Result<Vec<u8>, String> {
    give_up_privileges()?;
    let limit = limit.parse().map_err(|_| format!("{limit}: not a size"))?;
    let body = Url::parse(url).and_then(|url| http::get(&url, limit));
    body.map_err(|e| match e {
        HttpError::Status(code) => format!("{STATUS_WORD}{code}"),
        other => other.to_string(),
    })
}

pub fn serve(url: &str, limit: &str) -> ExitCode {
    let (answer, code) = match download(url, limit) {
        Ok(body) => (body, ExitCode::SUCCESS),
        Err(message) => (message.into_bytes(), ExitCode::FAILURE),
    };
    match io::stdout().write_all(&answer) {
        Ok(()) => code,
        Err(_) => ExitCode::FAILURE,
    }
}

fn failure(answer: &[u8]) -> HttpError {
    let text = String::from_utf8_lossy(&answer[..answer.len().min(LONGEST_FAILURE)]);
    let status = text.strip_prefix(STATUS_WORD).and_then(|code| code.parse().ok());
    match status {
        Some(code) => HttpError::Status(code),
        None => HttpError::Downloader(text.chars().filter(|c| !c.is_control()).collect()),
    }
}

pub fn get(url: &Url, limit: u64) -> Result<Vec<u8>, HttpError> {
    let mut child = Command::new(current_exe()?)
        .args([MODE, &url.to_string(), &limit.to_string()])
        .env_clear()
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .spawn()?;
    let mut answer = Vec::new();
    let read = match child.stdout.take() {
        Some(output) => output.take(limit.saturating_add(1)).read_to_end(&mut answer),
        None => Ok(0),
    };
    let is_too_large = answer.len() as u64 > limit;
    if read.is_err() || is_too_large {
        let _ = child.kill();
    }
    let status = child.wait()?;
    read?;
    match (is_too_large, status.success()) {
        (true, _) => Err(HttpError::TooLarge(limit)),
        (false, true) => Ok(answer),
        (false, false) => Err(failure(&answer)),
    }
}
