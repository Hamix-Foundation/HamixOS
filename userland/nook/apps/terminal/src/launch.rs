use alloc::string::String;
use alloc::vec::Vec;

const COMMAND_FLAG: &str = "-e";
const DEFAULT_SHELL: &str = "/bin/hxsh";
const SHELL: &str = "SHELL=";

fn arguments() -> Vec<String> {
    hxrt::args()
        .skip(1)
        .filter_map(|a| core::str::from_utf8(a).ok())
        .map(String::from)
        .collect()
}

pub fn base_name(path: &str) -> &str {
    path.rsplit('/').next().unwrap_or(path)
}

pub fn command(environment: &[String]) -> Vec<String> {
    let given = arguments();
    if given.first().map(String::as_str) == Some(COMMAND_FLAG) && given.len() > 1 {
        return given[1..].to_vec();
    }
    let shell = environment
        .iter()
        .find_map(|e| e.strip_prefix(SHELL))
        .filter(|s| !s.is_empty())
        .unwrap_or(DEFAULT_SHELL);
    alloc::vec![String::from(shell)]
}
