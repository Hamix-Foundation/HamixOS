use hxpantry::{Index, KeyNotice, PublicKey, Signature, cpio, tar};

const INDEX: &str = "pantry-index 1\nrepository main\narch x86_64\nserial 1765000000\n\npackage clicker\nversion 1.0.0\n\
    summary Click the button\nlicense GPL-3.0-or-later\ndepends hello-wayland\narchive clicker-1.0.0-x86_64.tar\n\
    size 10240\nsha256 0000000000000000000000000000000000000000000000000000000000000000\n";

fn record(path: &str, mode: u32, data: &[u8]) -> Vec<u8> {
    let fields = [
        1,
        mode,
        0,
        0,
        1,
        0,
        data.len() as u32,
        0,
        0,
        0,
        0,
        path.len() as u32 + 1,
        0,
    ];
    let mut out = b"070701".to_vec();
    fields
        .iter()
        .for_each(|field| out.extend(format!("{field:08x}").bytes()));
    out.extend(path.bytes().chain([0]));
    out.resize(out.len().next_multiple_of(4), 0);
    out.extend(data);
    out.resize(out.len().next_multiple_of(4), 0);
    out
}

#[test]
fn damaged_archives_are_refused_without_panic() {
    let mut archive = Vec::new();
    tar::append_directory(&mut archive, "usr/local/bin", 0o755).unwrap();
    tar::append_file(&mut archive, "usr/local/bin/clicker", 0o755, b"\x7fELF").unwrap();
    let long = format!("usr/local/share/{}/file.txt", "d".repeat(120));
    tar::append_file(&mut archive, &long, 0o644, b"text").unwrap();
    tar::finish(&mut archive);
    hxfuzz::run("tar", &[&archive], |data| {
        let _ = tar::entries(data).take(1000).count();
    });
    let mut initrd = record("bin/hxsh", 0o100755, b"\x7fELF");
    initrd.extend(record("etc", 0o040755, b""));
    initrd.extend(record("TRAILER!!!", 0, b""));
    hxfuzz::run("cpio", &[&initrd], |data| {
        let _ = cpio::entries(data).take(1000).count();
    });
}

#[test]
fn damaged_indexes_are_refused_without_panic() {
    hxfuzz::run("index", &[INDEX.as_bytes()], |data| {
        let text = String::from_utf8_lossy(data);
        if let Ok(index) = Index::parse(&text) {
            let _ = index.render();
        }
        let _ = Signature::parse(&text, Some(&text));
        let _ = PublicKey::parse(&text);
        let _ = KeyNotice::parse(&text);
        let _ = hxpantry::compare_versions(&text, "1.0.0");
    });
}
