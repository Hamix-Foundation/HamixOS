use alloc::string::{String, ToString};
use alloc::vec;

use crate::{Command, Destination, Failure, Key, Modifiers, Notice, Order, Reply, Report, Request, Url, encode_form};

fn joined(base: &str, text: &str) -> String {
    Url::parse(base).unwrap().join(text).unwrap().to_string()
}

#[test]
fn urls_are_normalised() {
    let parsed = |text: &str| Url::parse(text).unwrap().to_string();
    assert_eq!(parsed("HTTPS://En.Wikipedia.org:443"), "https://en.wikipedia.org/");
    assert_eq!(parsed("http://a/b/../c/./d?x=1#y"), "http://a/c/d?x=1#y");
    assert_eq!(parsed("https://user@site.org/a b"), "https://site.org/a%20b");
    assert_eq!(parsed("https://münchen.de/"), "https://xn--mnchen-3ya.de/");
    assert_eq!(parsed("data:text/plain,a#b"), "data:text/plain,a#b");
    assert!(Url::parse("https://a b/").is_none());
    assert!(Url::parse("nothing").is_none());
}

#[test]
fn relative_urls_are_resolved() {
    let base = "https://en.wikipedia.org/wiki/Rust?a=b#c";
    assert_eq!(joined(base, "Ferris"), "https://en.wikipedia.org/wiki/Ferris");
    assert_eq!(joined(base, "/w/load.php?x"), "https://en.wikipedia.org/w/load.php?x");
    assert_eq!(joined(base, "//upload.org/i.png"), "https://upload.org/i.png");
    assert_eq!(joined(base, "../x"), "https://en.wikipedia.org/x");
    assert_eq!(joined(base, "#top"), "https://en.wikipedia.org/wiki/Rust?a=b#top");
    assert_eq!(joined(base, "?q=1"), "https://en.wikipedia.org/wiki/Rust?q=1");
    assert_eq!(encode_form("rust & мова"), "rust+%26+%D0%BC%D0%BE%D0%B2%D0%B0");
}

#[test]
fn messages_survive_the_wire() {
    let request = Request::get(7, Destination::Image, "https://a/".into(), Some("https://b/".into()));
    assert_eq!(Request::decode(&request.encode()), Some(request));
    let reply = Reply {
        id: 7,
        outcome: Err((Failure::Insecure, "expired".into())),
    };
    assert_eq!(Reply::decode(&reply.encode()), Some(reply));
    let command = Command::Key {
        key: Key::PageDown,
        modifiers: Modifiers {
            shift: true,
            ..Modifiers::default()
        },
    };
    assert_eq!(Command::decode(&command.encode()), Some(command));
}

#[test]
fn film_orders_and_notices_survive_the_trip() {
    let fill = Order::Fill {
        film: 3,
        offset: 5 << 32 | 7,
        total: 9 << 32,
        bytes: vec![1, 2, 3],
    };
    assert_eq!(Order::decode(&fill.encode()), Some(fill));
    let loaded = Notice::Loaded {
        film: 3,
        part: 1,
        spans: vec![(0, 10), (20, 30)],
    };
    let command = Command::Film(loaded);
    assert_eq!(Command::decode(&command.encode()), Some(command));
    let frame = Notice::Frame {
        film: 1,
        width: 1,
        height: 2,
        opaque: true,
        pixels: vec![1, 2],
    };
    let bytes = frame.encode();
    assert_eq!(Notice::decode(&bytes), Some(frame));
    assert_eq!(Notice::decode(&bytes[..bytes.len() - 4]), None);
}

#[test]
fn bitmaps_must_match_their_size() {
    let report = Report::Bitmap {
        image: 1,
        width: 2,
        height: 1,
        opaque: true,
        pixels: vec![1, 2],
    };
    let bytes = report.encode();
    assert_eq!(Report::decode(&bytes), Some(report));
    assert_eq!(Report::decode(&bytes[..bytes.len() - 1]), None);
}
