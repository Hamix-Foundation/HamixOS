pub mod accounts;
pub mod attempt;
pub mod database;
pub mod doas;
pub mod greeter;
pub mod home;
pub mod mode;
pub mod password;
mod private;
pub mod session;
pub mod setup;
pub mod ticket;
pub mod tty;

pub fn program_name(argv0: &str) -> &str {
    argv0.rsplit('/').next().unwrap_or(argv0)
}

pub fn fail(program: &str, message: &str) -> ! {
    eprintln!("{program}: {message}");
    hxposix::process::exit_now(1)
}
