use alloc::string::String;
use alloc::vec::Vec;

use hxweb_wire::{MAX_PICKED_BYTES, PickedFile};
use nook_browser_core::kind_of_name;
use nook_ui::app::{is_directory, join, list_dir, read_limited};

const MAX_FILES: usize = 4096;
const MAX_DEPTH: usize = 16;

struct Gathered {
    files: Vec<PickedFile>,
    room: usize,
}

impl Gathered {
    fn take(&mut self, path: &str, shown: String, depth: usize) -> Option<()> {
        if is_directory(path) {
            if depth < MAX_DEPTH {
                for name in list_dir(path) {
                    let inside = join(&shown, &name);
                    self.take(&join(path, &name), inside, depth + 1)?;
                }
            }
            return Some(());
        }
        if self.files.len() >= MAX_FILES {
            return None;
        }
        let bytes = read_limited(path, self.room)?;
        self.room -= bytes.len();
        let kind = String::from(kind_of_name(&shown));
        self.files.push(PickedFile {
            path: shown,
            kind,
            bytes,
        });
        Some(())
    }
}

pub fn gather(path: &str) -> Option<Vec<PickedFile>> {
    let name = path.trim_end_matches('/').rsplit('/').next().unwrap_or("");
    let mut gathered = Gathered {
        files: Vec::new(),
        room: MAX_PICKED_BYTES,
    };
    gathered.take(path, String::from(name), 0)?;
    Some(gathered.files)
}
