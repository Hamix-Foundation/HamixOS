pub mod accounts;
pub mod database;
pub mod doas;
pub mod password;
pub mod session;
pub mod ticket;
pub mod tty;

pub fn program_name(argv0: &str) -> &str {
    argv0.rsplit('/').next().unwrap_or(argv0)
}

pub fn fail(program: &str, message: &str) -> ! {
    eprintln!("{program}: {message}");
    hxposix::process::exit_now(1)
}
