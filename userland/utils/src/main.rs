mod archive;
mod awk;
mod calendar;
mod columns;
mod conf;
mod confine;
mod copying;
mod data;
mod diff;
mod digest;
mod ends;
mod expr;
mod find;
mod fs;
mod network;
mod pager;
mod patch;
mod pieces;
mod printf;
mod ps;
mod regex;
mod sed;
mod sntp;
mod swap;
mod sys;
mod tar;
mod tasks;
mod text;
mod util;
mod vi;
mod whole;
mod wireless;

use util::{Status, Tool};

type Run = fn(&mut Tool, &[String]) -> Status;

const TOOL_COUNT: usize = 110;

const TOOLS: [(&str, Run); TOOL_COUNT] = [
    ("[", sys::test),
    ("awk", awk::awk),
    ("basename", sys::basename),
    ("cal", calendar::cal),
    ("cat", text::cat),
    ("chgrp", |t, a| fs::chown(t, a, true)),
    ("chmod", fs::chmod),
    ("chown", |t, a| fs::chown(t, a, false)),
    ("cksum", whole::cksum),
    ("clear", |_, _| {
        print!("\x1b[2J\x1b[H");
        0
    }),
    ("cmp", whole::cmp),
    ("comm", columns::comm),
    ("cp", fs::cp),
    ("csplit", pieces::csplit),
    ("cut", text::cut),
    ("date", sys::date),
    ("dd", copying::dd),
    ("df", sys::df),
    ("diff", diff::diff),
    ("dirname", sys::dirname),
    ("du", whole::du),
    ("echo", sys::echo),
    ("env", sys::env),
    ("ex", vi::ex),
    ("expand", columns::expand),
    ("expr", expr::expr),
    ("false", |_, _| 1),
    ("find", fs::find),
    ("fold", columns::fold),
    ("getconf", conf::getconf),
    ("grep", text::grep),
    ("groups", sys::groups),
    ("halt", |t, a| sys::power(t, a, "halt", hxposix::system::RB_HALT)),
    ("head", ends::head),
    ("hostname", sys::hostname),
    ("hxctl", sys::hxctl),
    ("id", sys::id),
    ("ifconfig", network::ifconfig),
    ("netstat", network::netstat),
    ("install", copying::install),
    ("join", columns::join),
    ("kill", sys::kill),
    ("link", copying::link),
    ("ln", fs::ln),
    ("logger", tasks::logger),
    ("ls", fs::ls),
    ("mkdir", fs::mkdir),
    ("mkfifo", tasks::mkfifo),
    ("mktemp", tasks::mktemp),
    ("more", pager::more),
    ("mount", sys::mount),
    ("mv", fs::mv),
    ("nice", sys::nice),
    ("nl", columns::nl),
    ("nohup", tasks::nohup),
    ("od", data::od),
    ("paste", columns::paste),
    ("patch", patch::patch),
    ("pathchk", conf::pathchk),
    ("ping", network::ping),
    ("poweroff", |t, a| {
        sys::power(t, a, "poweroff", hxposix::system::RB_POWEROFF)
    }),
    ("printenv", sys::printenv),
    ("printf", printf::printf),
    ("ps", ps::ps),
    ("pwd", sys::pwd),
    ("readlink", fs::readlink),
    ("realpath", tasks::realpath),
    ("reboot", |t, a| {
        sys::power(t, a, "reboot", hxposix::system::RB_AUTOBOOT)
    }),
    ("renice", sys::renice),
    ("rev", columns::rev),
    ("rm", fs::rm),
    ("rmdir", fs::rmdir),
    ("sed", sed::sed),
    ("seq", sys::seq),
    ("sha256", |t, a| digest::digest(t, a, digest::Kind::Sha256, false)),
    ("sha256sum", |t, a| digest::digest(t, a, digest::Kind::Sha256, true)),
    ("sha512", |t, a| digest::digest(t, a, digest::Kind::Sha512, false)),
    ("sha512sum", |t, a| digest::digest(t, a, digest::Kind::Sha512, true)),
    ("sleep", sys::sleep),
    ("sntp", sntp::sntp),
    ("sort", text::sort),
    ("split", whole::split),
    ("stat", fs::stat),
    ("strings", pieces::strings),
    ("sync", sys::sync),
    ("sysctl", sys::sysctl),
    ("swapctl", swap::swapctl),
    ("swapinfo", swap::swapinfo),
    ("tail", ends::tail),
    ("tar", tar::tar),
    ("tee", text::tee),
    ("test", sys::test),
    ("time", tasks::time),
    ("touch", fs::touch),
    ("tr", text::tr),
    ("true", |_, _| 0),
    ("tsort", whole::tsort),
    ("tty", sys::tty),
    ("uname", sys::uname),
    ("unexpand", columns::unexpand),
    ("uniq", text::uniq),
    ("unlink", copying::unlink),
    ("uptime", sys::uptime),
    ("vi", vi::vi),
    ("wc", text::wc),
    ("which", tasks::which),
    ("wlanctl", wireless::wlanctl),
    ("whoami", sys::whoami),
    ("xargs", data::xargs),
    ("yes", sys::yes),
];

pub const NAMES: [&str; TOOL_COUNT] = {
    let mut names = [""; TOOL_COUNT];
    let mut i = 0;
    while i < TOOLS.len() {
        names[i] = TOOLS[i].0;
        i += 1;
    }
    names
};

fn main() {
    let args: Vec<String> = hxposix::process::arguments();
    let invoked = args
        .first()
        .map(|a| a.rsplit('/').next().unwrap_or(a))
        .unwrap_or("hxutils");
    let (name, rest) = match TOOLS.iter().any(|(n, _)| *n == invoked) {
        true => (invoked, &args[1.min(args.len())..]),
        false => match args.get(1) {
            Some(name) => (name.as_str(), &args[2..]),
            None => {
                eprintln!("usage: hxutils <tool> [arguments]\ntools: {}", NAMES.join(" "));
                std::process::exit(2);
            }
        },
    };
    let Some(run) = TOOLS.iter().find(|(n, _)| *n == name).map(|(_, r)| *r) else {
        eprintln!("hxutils: {name}: no such tool");
        std::process::exit(127);
    };
    if confine::restrict(name, rest).is_err() {
        eprintln!("hxutils: {name}: cannot give up privileges");
        std::process::exit(126);
    }
    let mut tool = Tool { name, status: 0 };
    let status = run(&mut tool, rest);
    std::process::exit(status);
}
