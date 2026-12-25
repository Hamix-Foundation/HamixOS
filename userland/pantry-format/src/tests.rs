extern crate std;

use alloc::string::ToString;
use alloc::vec;
use alloc::vec::Vec;
use core::cmp::Ordering;

use super::index::{parse_public_key, render_public_key};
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
    let secret = [9u8; 32];
    let public = hxsign::public_key(&secret);
    let text = sample().render();
    let signature = Signature::create("main", &secret, text.as_bytes());
    let parsed = Signature::parse(&signature.render()).unwrap();
    assert!(parsed.verifies(&public, text.as_bytes()));
    assert!(!parsed.verifies(&public, text.replace("1.0.0", "1.0.1").as_bytes()));
    assert_eq!(parse_public_key(&render_public_key(&public)), Ok(public));
    assert_eq!(Signature::parse("rsa main 00"), Err(IndexError::Signature));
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
