use std::path::Path;

use crate::foreign::{self, Archive};

pub const FEATURE: &str = "hxlkpi/linux-sources";

const LICENSE_TAG: &str = "SPDX-License-Identifier:";
const MIT_GRANT: &str = "Permission is hereby granted, free of charge";
const HEADER_LINES: usize = 30;
const ACCEPTED: [&str; 5] = [
    "GPL-2.0-or-later",
    "GPL-2.0-or-later WITH Linux-syscall-note",
    "GPL-2.0 OR MIT",
    "MIT",
    "GPL-2.0-only OR MIT",
];

const SOURCES: Archive = Archive {
    tree: "linux",
    url: "https://cdn.kernel.org/pub/linux/kernel/v6.x/linux-6.18.71.tar.xz",
    sha256: "d11c81147c62c5e79497a5b21c53e157cc76ffca768b677f52d8433664896536",
    top: "linux-6.18.71",
    members: &[
        "lib/rbtree.c",
        "drivers/gpu/drm/drm_mm.c",
        "include/drm/drm_mm.h",
        "include/linux/interval_tree_generic.h",
        "include/linux/rbtree.h",
        "include/linux/rbtree_augmented.h",
        "include/linux/rbtree_types.h",
    ],
    excluded: &[],
};

#[derive(Debug, PartialEq, Eq)]
enum License {
    Accepted(String),
    Refused(String),
}

fn license_of(source: &str) -> License {
    let header: Vec<&str> = source.lines().take(HEADER_LINES).collect();
    let tag = header.iter().find_map(|line| line.split_once(LICENSE_TAG));
    if let Some((_, tag)) = tag {
        let name = tag.trim().trim_end_matches("*/").trim();
        return match ACCEPTED.contains(&name) {
            true => License::Accepted(name.into()),
            false => License::Refused(name.into()),
        };
    }
    if header.iter().any(|line| line.contains(MIT_GRANT)) {
        return License::Accepted("MIT".into());
    }
    let text = header
        .iter()
        .map(|line| line.trim_matches([' ', '*', '/', '\t']))
        .collect::<Vec<_>>()
        .join(" ");
    match text.contains("either version 2 of the License, or (at your option) any later version") {
        true => License::Accepted(ACCEPTED[0].into()),
        false => License::Refused("no licence in the header".into()),
    }
}

pub fn is_here() -> bool {
    foreign::is_unpacked(&SOURCES)
}

pub fn import() -> Result<(), String> {
    let tree = foreign::unpack(&SOURCES)?;
    let refused: Vec<String> = SOURCES
        .members
        .iter()
        .filter_map(|member| check(&tree, member).err())
        .collect();
    if refused.is_empty() {
        println!(
            "linux: {} files of {} in {}",
            SOURCES.members.len(),
            SOURCES.top,
            tree.display()
        );
        return Ok(());
    }
    std::fs::remove_dir_all(&tree).map_err(|e| format!("{}: {e}", tree.display()))?;
    Err(format!("these files cannot be imported:\n  {}", refused.join("\n  ")))
}

fn check(tree: &Path, member: &str) -> Result<(), String> {
    let source = std::fs::read_to_string(tree.join(member)).map_err(|e| format!("{member}: {e}"))?;
    match license_of(&source) {
        License::Accepted(name) => {
            println!("linux: {member}: {name}");
            Ok(())
        }
        License::Refused(name) => Err(format!("{member}: {name}")),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn licences_are_read_from_the_header() {
        let spdx = "// SPDX-License-Identifier: GPL-2.0-or-later\n#include <a.h>\n";
        assert_eq!(license_of(spdx), License::Accepted("GPL-2.0-or-later".into()));
        let boxed = "/* SPDX-License-Identifier: GPL-2.0 OR MIT */\n";
        assert_eq!(license_of(boxed), License::Accepted("GPL-2.0 OR MIT".into()));
        let mit = "/*\n * Permission is hereby granted, free of charge, to any person\n */\n";
        assert_eq!(license_of(mit), License::Accepted("MIT".into()));
        let older = "/*\n  Red Black Trees\n  This program is free software; under the terms of the License;\n  \
                     either version 2 of the License, or\n  (at your option) any later version.\n*/\n";
        assert_eq!(license_of(older), License::Accepted("GPL-2.0-or-later".into()));
    }

    #[test]
    fn other_licences_are_refused() {
        let only = "/* SPDX-License-Identifier: GPL-2.0-only */\n";
        assert_eq!(license_of(only), License::Refused("GPL-2.0-only".into()));
        assert!(matches!(license_of("int main(void);\n"), License::Refused(_)));
    }
}
