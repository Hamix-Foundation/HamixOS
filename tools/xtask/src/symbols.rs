use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

fn without_comments(source: &str) -> String {
    let mut clean = String::new();
    let mut rest = source;
    while let Some((before, after)) = rest.split_once("/*") {
        clean += before;
        clean.push(' ');
        rest = after.split_once("*/").map_or("", |(_, tail)| tail);
    }
    clean + rest
}

fn without_directives(source: &str) -> String {
    let mut clean = String::new();
    let mut continued = false;
    for line in source.lines() {
        let directive = continued || line.trim_start().starts_with('#');
        continued = directive && line.ends_with('\\');
        if !directive {
            clean += line;
            clean.push('\n');
        }
    }
    clean
}

fn declarations(source: &str) -> Vec<String> {
    let clean = without_directives(&without_comments(source));
    let mut found = Vec::new();
    let (mut depth, mut statement) = (0usize, String::new());
    for c in clean.chars() {
        match c {
            '{' => depth += 1,
            '}' => {
                depth = depth.saturating_sub(1);
                if depth == 0 && statement.trim_end().ends_with(')') {
                    statement.clear();
                }
            }
            ';' if depth == 0 => found.push(std::mem::take(&mut statement)),
            c if depth == 0 => statement.push(c),
            _ => {}
        }
    }
    found
}

fn is_name(c: char) -> bool {
    c.is_ascii_alphanumeric() || c == '_'
}

fn function_name(declaration: &str) -> Option<String> {
    let words = ["__BEGIN_DECLS", "__END_DECLS"]
        .iter()
        .fold(declaration.to_string(), |text, word| text.replace(word, ""));
    let text = words.trim();
    let (before, after) = text.split_once('(')?;
    let ignored = ["typedef", "static", "__HX_"];
    if ignored.iter().any(|word| before.contains(word)) {
        return None;
    }
    let returned_pointer = after
        .trim_start()
        .strip_prefix('*')
        .and_then(|rest| rest.split_once('('));
    let name = returned_pointer.map_or(before, |(name, _)| name).trim_end();
    let start = name.rfind(|c| !is_name(c)).map_or(0, |at| at + 1);
    let name = &name[start..];
    (!name.is_empty() && !name.starts_with("__attribute")).then(|| name.into())
}

fn headers(directory: &Path, found: &mut Vec<PathBuf>) -> Result<(), String> {
    let entries = std::fs::read_dir(directory).map_err(|e| format!("{}: {e}", directory.display()))?;
    for entry in entries {
        let path = entry.map_err(|e| e.to_string())?.path();
        match path.is_dir() {
            true => headers(&path, found)?,
            false if path.extension().is_some_and(|e| e == "h") => found.push(path),
            false => {}
        }
    }
    Ok(())
}

fn declared(directory: &Path) -> Result<BTreeMap<String, PathBuf>, String> {
    let mut paths = Vec::new();
    headers(directory, &mut paths)?;
    paths.sort();
    let mut found = BTreeMap::new();
    for path in paths {
        let source = std::fs::read_to_string(&path).map_err(|e| format!("{}: {e}", path.display()))?;
        for name in declarations(&source).iter().filter_map(|d| function_name(d)) {
            found.insert(name, path.clone());
        }
    }
    Ok(found)
}

fn include() -> PathBuf {
    super::root().join("userland").join("libc").join("include")
}

fn snapshot() -> PathBuf {
    super::root().join("userland").join("libc").join("functions.snapshot")
}

pub fn check(update: bool) -> Result<(), String> {
    let directory = include();
    let current: Vec<String> = declared(&directory)?
        .into_iter()
        .map(|(name, header)| {
            format!(
                "{} {name}\n",
                header.strip_prefix(&directory).unwrap_or(&header).display()
            )
        })
        .collect();
    let path = snapshot();
    if update {
        return std::fs::write(&path, current.concat()).map_err(|e| format!("{}: {e}", path.display()));
    }
    let kept = std::fs::read_to_string(&path).map_err(|e| format!("{}: {e}", path.display()))?;
    let change = crate::snapshot::compare((0, 0), &kept, &current.concat());
    match change.is_empty() {
        true => Ok(()),
        false => Err(format!(
            "hxlibc declares {} functions less and {} more than functions.snapshot; `cargo xtask symbols --update` accepts it\n{}",
            change.removed, change.added, change.report
        )),
    }
}

pub fn verify(exports: &[&str]) -> Result<(), String> {
    let include = include();
    let missing: Vec<String> = declared(&include)?
        .into_iter()
        .filter(|(name, _)| !exports.contains(&name.as_str()))
        .map(|(name, header)| {
            format!(
                "{name} ({})",
                header.strip_prefix(&include).unwrap_or(&header).display()
            )
        })
        .collect();
    match missing.is_empty() {
        true => Ok(()),
        false => Err(format!(
            "declared in headers but not defined in hxlibc: {}",
            missing.join(", ")
        )),
    }
}

#[cfg(test)]
mod tests {
    use super::{declarations, function_name};

    fn names(source: &str) -> Vec<String> {
        declarations(source).iter().filter_map(|d| function_name(d)).collect()
    }

    #[test]
    fn finds_functions_only() {
        let source = "#include <x.h>\n#define A(x) \\\n  f(x);\n__BEGIN_DECLS\nint one(int a);\n\
             void (*two(int a, void (*b)(int)))(int);\ntypedef int (*three)(void);\n\
             struct four { int (*five)(void); };\nstatic inline int six(void) { return g(1); }\n\
             char *seven(const char *s) __attribute__((format(printf, 1, 2)));\nextern int eight;\n";
        assert_eq!(names(source), ["one", "two", "seven"]);
    }
}
