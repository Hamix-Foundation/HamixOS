use std::path::Path;

const KEPT: [&str; 7] = ["firmware", "fw-tools", "images", "pantry", "ports", "std-src", "tmp"];
const BYTES_PER_MIB: u64 = 1 << 20;

fn size_of(path: &Path) -> u64 {
    let Ok(meta) = path.symlink_metadata() else {
        return 0;
    };
    match meta.is_dir() {
        true => path
            .read_dir()
            .map(|entries| entries.flatten().map(|entry| size_of(&entry.path())).sum())
            .unwrap_or(0),
        false => meta.len(),
    }
}

pub fn build_outputs(target: &Path) -> Result<(), String> {
    let entries = target
        .read_dir()
        .map_err(|e| format!("clean: {}: {e}", target.display()))?;
    let mut freed = 0;
    for entry in entries.flatten() {
        let path = entry.path();
        let is_directory = entry.file_type().is_ok_and(|kind| kind.is_dir());
        if !is_directory || KEPT.iter().any(|&kept| entry.file_name() == kept) {
            continue;
        }
        let size = size_of(&path);
        std::fs::remove_dir_all(&path).map_err(|e| format!("clean: {}: {e}", path.display()))?;
        println!("removed {} ({} MiB)", path.display(), size / BYTES_PER_MIB);
        freed += size;
    }
    println!("freed {} MiB, kept {}", freed / BYTES_PER_MIB, KEPT.join(", "));
    Ok(())
}
