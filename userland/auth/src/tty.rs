use std::io::{BufRead, Write};

use hxposix::{fd, terminal};

pub fn ask(prompt: &str) -> Option<String> {
    print!("{prompt}");
    let _ = std::io::stdout().flush();
    let mut line = String::new();
    match std::io::stdin().lock().read_line(&mut line) {
        Ok(0) | Err(_) => None,
        Ok(_) => Some(line.trim_end_matches(['\r', '\n']).to_string()),
    }
}

pub fn ask_secret(prompt: &str) -> Option<String> {
    let saved = terminal::attributes(fd::STDIN).ok();
    if let Some(modes) = &saved {
        let _ = terminal::set_attributes_now(fd::STDIN, &terminal::without_echo(modes));
    }
    let answer = ask(prompt);
    if let Some(modes) = &saved {
        let _ = terminal::set_attributes_now(fd::STDIN, modes);
    }
    println!();
    answer
}
