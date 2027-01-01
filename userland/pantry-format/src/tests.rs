extern crate std;

use alloc::string::ToString;
use alloc::vec;
use alloc::vec::Vec;
use core::cmp::Ordering;

use super::tar::{self, Kind, TarError};
use super::*;

fn sample() -> Index {
    Index {
        repository: "main".to_string(),
        arch: "x86_64".to_string(),
        serial: 1765000000,
        packages: vec![Package {
            name: "clicker".to_string(),
            version: "1.0.0".to_string(),
            summary: "Click the button, watch the number grow".to_string(),
            license: "GPL-3.0-or-later".to_string(),
            depends: vec!["hello-wayland".to_string()],
            archive: "clicker-1.0.0-x86_64.tar".to_string(),
            size: 10240,
            installed_size: 9000,
            sha256: [7; 32],
        }],
    }
}

#[test]
fn index_round_trip() {
    let index = sample();
    let text = index.render();
    assert_eq!(Index::parse(&text), Ok(index));
}

#[test]
fn index_rejects_bad_input() {
    let text = sample().render();
    assert_eq!(
        Index::parse(&text.replace("pantry-index 1", "pantry-index 2")),
        Err(IndexError::Magic)
    );
    assert!(matches!(
        Index::parse(&text.replace("clicker-1.0.0-x86_64.tar", "../../etc/passwd")),
        Err(IndexError::Archive(_))
    ));
    assert!(matches!(
        Index::parse(&text.replace("package clicker", "package Clicker")),
        Err(IndexError::Name(_))
    ));
    assert!(matches!(
        Index::parse(&text.replace("size 10240", "size -1")),
        Err(IndexError::Number(_))
    ));
    assert!(matches!(
        Index::parse(&text.replace("version 1.0.0", "version 1..0")),
        Err(IndexError::Version(_))
    ));
    assert!(matches!(
        Index::parse(&alloc::format!("{text}summary twice\n")),
        Err(IndexError::Duplicate(_))
    ));
    let doubled = alloc::format!("{text}{}", &text[text.find("\npackage").unwrap()..]);
    assert!(matches!(Index::parse(&doubled), Err(IndexError::Duplicate(_))));
    assert!(matches!(
        Index::parse(&text.replace("sha256 ", "sha1 ")),
        Err(IndexError::Field(_))
    ));
    assert_eq!(
        Index::parse(&text.replace("serial 1765000000", "serial soon")),
        Err(IndexError::Header)
    );
}

#[test]
fn signatures_cover_the_index() {
    let secret = SecretKey::new(&[9; 32]);
    let public = secret.public();
    let text = sample().render();
    let files = Signature::create("main", &secret, text.as_bytes()).render();
    let parsed = Signature::parse(&files.classic, Some(&files.lasting)).unwrap();
    assert!(parsed.verifies(&public, text.as_bytes()));
    assert!(!parsed.verifies(&public, text.replace("1.0.0", "1.0.1").as_bytes()));
    assert_eq!(PublicKey::parse(&public.render()), Ok(public));
    assert_eq!(Signature::parse("rsa main 00", None), Err(IndexError::Signature));
}

#[test]
fn a_key_signs_only_its_own_repository() {
    assert!(crate::may_sign("main", "main"));
    assert!(!crate::may_sign("extra", "main"));
    assert!(!crate::may_sign("../main", "../main"));
}

#[test]
fn only_the_main_repository_offers_systems() {
    assert!(crate::may_offer_system("main"));
    assert!(!crate::may_offer_system("extra"));
}

#[test]
fn an_index_cannot_drive_the_terminal() {
    let text = sample().render();
    let summary = text.lines().find(|line| line.starts_with("summary ")).unwrap();
    let hostile = text.replacen(summary, "summary \u{1b}]0;owned\u{7}", 1);
    assert!(matches!(Index::parse(&hostile), Err(IndexError::Text(_))));
}

#[test]
fn one_broken_algorithm_is_not_enough() {
    let (ours, theirs) = (SecretKey::new(&[9; 32]), SecretKey::new(&[8; 32]));
    let text = sample().render();
    let files = |secret| Signature::create("main", secret, text.as_bytes()).render();
    let (good, forged) = (files(&ours), files(&theirs));
    let verifies = |classic: &str, lasting: Option<&str>, key: &PublicKey| {
        Signature::parse(classic, lasting)
            .unwrap()
            .verifies(key, text.as_bytes())
    };
    let key = ours.public();
    assert!(verifies(&good.classic, Some(&good.lasting), &key));
    assert!(!verifies(&good.classic, Some(&forged.lasting), &key));
    assert!(!verifies(&forged.classic, Some(&good.lasting), &key));
    assert!(!verifies(&good.classic, None, &key));
    let rendered = key.render();
    let old_key = PublicKey::parse(rendered.lines().next().unwrap()).unwrap();
    assert!(verifies(&good.classic, None, &old_key));
}

#[test]
fn tar_round_trip() {
    let mut archive = Vec::new();
    tar::append_directory(&mut archive, "usr/local/bin", 0o755).unwrap();
    tar::append_file(&mut archive, "usr/local/bin/clicker", 0o4755, b"\x7fELF").unwrap();
    let long = alloc::format!("usr/local/share/{}/file.txt", "d".repeat(120));
    tar::append_file(&mut archive, &long, 0o644, b"hello").unwrap();
    tar::finish(&mut archive);
    let entries: Vec<_> = tar::entries(&archive).collect::<Result<_, _>>().unwrap();
    assert_eq!(entries.len(), 3);
    assert_eq!(
        (entries[0].path.as_str(), entries[0].kind),
        ("usr/local/bin/", Kind::Directory)
    );
    assert_eq!(
        (entries[1].kind, entries[1].mode, entries[1].data),
        (Kind::File, 0o755, &b"\x7fELF"[..])
    );
    assert_eq!(entries[2].path, long);
    assert_eq!(entries[2].data, b"hello");
    let mut corrupt = archive.clone();
    corrupt[10] ^= 1;
    assert_eq!(tar::entries(&corrupt).next().unwrap().unwrap_err(), TarError::Checksum);
    assert_eq!(
        tar::entries(&archive[..600]).nth(1).unwrap().unwrap_err(),
        TarError::Truncated
    );
}

#[test]
fn installs_stay_under_usr_local() {
    assert_eq!(install_path("usr/local/bin/clicker"), Some("usr/local/bin/clicker"));
    assert_eq!(install_path("./usr/local/share/"), Some("usr/local/share"));
    for bad in [
        "etc/passwd",
        "/usr/local/bin/x",
        "usr/local/../bin/sh",
        "usr/localx/y",
        "usr/local//x",
        "usr/local/a\nb",
    ] {
        assert_eq!(install_path(bad), None, "{bad}");
    }
}

#[test]
fn versions_order_numerically() {
    assert_eq!(compare_versions("1.10.0", "1.9.9"), Ordering::Greater);
    assert_eq!(compare_versions("1.0", "1.0.0"), Ordering::Less);
    assert_eq!(compare_versions("2.0.0", "2.0.0"), Ordering::Equal);
    assert_eq!(compare_versions("1.0.rc1", "1.0.1"), Ordering::Less);
    assert!(valid_version("0.7.0") && !valid_version("1.0-r1") && !valid_version(""));
    assert!(valid_name("hello-wayland") && !valid_name("-x") && !valid_name("A"));
}

fn cpio_entry(name: &str, mode: u32, data: &[u8]) -> Vec<u8> {
    let mut out = alloc::format!(
        "070701{:08x}{mode:08x}{:08x}{:08x}{:08x}{:08x}{:08x}{}{:08x}{:08x}{name}\0",
        7,
        1,
        2,
        1,
        0,
        data.len(),
        "0".repeat(32),
        name.len() + 1,
        0
    )
    .into_bytes();
    out.resize(out.len().next_multiple_of(4), 0);
    out.extend_from_slice(data);
    out.resize(out.len().next_multiple_of(4), 0);
    out
}

#[test]
fn a_system_archive_keeps_owners_and_special_modes() {
    let mut archive = cpio_entry("bin", 0o040_755, b"");
    archive.extend(cpio_entry("bin/doas", 0o104_755, b"program"));
    archive.extend(cpio_entry("TRAILER!!!", 0, b""));
    let entries: Vec<_> = cpio::entries(&archive).map(Result::unwrap).collect();
    assert_eq!(entries.len(), 2);
    assert_eq!(
        (entries[1].path, entries[1].mode, entries[1].data),
        ("bin/doas", 0o4755, &b"program"[..])
    );
    assert_eq!((entries[1].inode, entries[1].uid, entries[1].gid), (7, 1, 2));
    for end in 0..archive.len() - 3 {
        assert!(cpio::entries(&archive[..end]).any(|entry| entry.is_err()));
    }
}

#[test]
fn a_system_archive_cannot_leave_its_directory() {
    for name in ["../etc/passwd", "/etc/passwd", "bin/../../x", "bin//x", ""] {
        let archive = cpio_entry(name, 0o100_644, b"x");
        assert_eq!(
            cpio::entries(&archive).next().unwrap().unwrap_err(),
            cpio::CpioError::Name
        );
    }
    let device = cpio_entry("dev", 0o020_666, b"");
    assert!(matches!(
        cpio::entries(&device).next(),
        Some(Err(cpio::CpioError::Kind(_)))
    ));
}

#[test]
fn the_next_menu_keeps_a_way_back() {
    let volume = "ab".repeat(16);
    let running = alloc::format!(
        "title HamixOS\nentry HamixOS 1.0\nkernel /boot/a/microhx x:volume={volume}< y:base=1.0<z\nmodule /boot/a/initrd 9\nentry other\nkernel k\n\n\n"
    );
    let template = "title HamixOS\nentry HamixOS 1.1\nkernel /boot/@SLOT@/microhx x:volume=@VOLUME@< y:base=1.1<z\nmodule /boot/@SLOT@/initrd 7\n";
    let menu = release::next_menu(template, &running, 'b').unwrap();
    assert_eq!(release::version_of(&menu), Some("1.1"));
    assert_eq!(release::volume_of(&menu), Some(volume.as_str()));
    assert!(menu.contains("kernel /boot/b/microhx") && menu.contains("module /boot/b/initrd 7\n"));
    assert!(menu.contains("entry HamixOS 1.0 (previous)\nkernel /boot/a/microhx"));
    assert!(!menu.contains('@') && !menu.contains("entry other"));
    assert_eq!(release::next_menu(template, "title HamixOS\n", 'b'), None);
}

#[test]
fn a_release_describes_itself() {
    let release = release::Release {
        version: "0.1.0.202612252130".to_string(),
        package: "hamixos-orangepi-zero2w".to_string(),
        arch: "aarch64".to_string(),
        is_whole: false,
    };
    assert_eq!(release::Release::parse(&release.render()), Some(release.clone()));
    assert_eq!(
        release::Release::parse(&release.render().replace("hamixos-", "clicker-")),
        None
    );
    assert!(is_system("hamixos") && !is_system("hamixosx") && !is_system("clicker"));
    assert!(archive_name("hamixos", "1", "x86_64").ends_with(".cpio"));
}
