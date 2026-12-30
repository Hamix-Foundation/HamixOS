use std::time::{Duration, Instant};

use hxdraw::{ImageMut, Rect};
use hxweb::{Medium, Page, Tab};
use hxweb_scene::{Offsets, Painter, Picture, Scene, Sketches, Typefaces, View};
use hxweb_tls::Certificate;
use hxweb_tls::own::TrustStore;
use hxweb_wire::{Command, Reply, Report, Request, Response, Url};

use crate::survive;

const PICTURES: [&[u8]; 9] = [
    include_bytes!("../seeds/truecolor.png"),
    include_bytes!("../seeds/palette.png"),
    include_bytes!("../seeds/dot.gif"),
    include_bytes!("../seeds/baseline.jpg"),
    include_bytes!("../seeds/progressive.jpg"),
    include_bytes!("../seeds/grey.jpg"),
    include_bytes!("../seeds/one.ico"),
    include_bytes!("../../image/samples/lossy.webp"),
    include_bytes!("../../image/samples/lossless.webp"),
];
const PACKED: &[u8] = include_bytes!("../../brotli/src/data/sample.br");
const LEAF: &str = include_str!("../../tls/src/testdata/leaf.pem");
const ROOT: &str = include_str!("../../tls/src/testdata/root.pem");
const DOCUMENT: &str = include_str!("../../engine/src/testdata/dom.html");
const STYLED: &str = "<style>:root{--a:4px}@media (min-width:10px){.f{display:flex;gap:var(--a)}} .g{display:grid;\
    grid-template-columns:repeat(3,1fr);grid-template-areas:'a b c'} .t{position:absolute;top:calc(50% - 2em);\
    transform:rotate(3deg)} li:nth-child(2n+1){float:left;width:30%}</style><div class=f><p>one two</p></div>\
    <div class=g><span>x</span></div><table><tr><td colspan=2 rowspan=3>c</td></tr></table><ul><li>a<li>b</ul>\
    <select><option>first</select><textarea>t</textarea><svg viewBox='0 0 8 8'><path d='M0 0h8v8z'/></svg>";
const SCRIPTS: [&str; 7] = [
    "class A extends Array { #x = 1; get y() { return this.#x } } const { a, ...b } = { a: 1, c: [..'ab'] }; `t${a}`",
    "function* g() { try { yield 1 } finally { yield 2 } } for (const v of g()) { if (v) continue } label: ;",
    "let s = 'abcabc'.replace(/(?<n>b)|c/g, '$<n>'); new Map([[s, 1n << 3n]]); JSON.parse('{\"a\":[1,2.5e3]}')",
    "async () => { await new Promise((r) => r?.(1 ?? 2)); }; [1,2,3].sort((a, b) => b - a).join().padStart(9, '-')",
    "class B extends Object { set v(x) { super.v = x } m() { return super.toString() } } Reflect.set({}, 'k', 1, new B()); \
    (1.25).toPrecision(3); (-9e99).toExponential(20); Math.hypot(1e308, NaN); JSON.stringify(JSON.rawJSON('1'))",
    "const a = [1, , 3]; a.length = 2 ** 32 - 1; a.push(4); a.slice(-2); a.indexOf(3, -1e9); a.lastIndexOf(1, 9e15); \
    for (const [k] of new Set([1]).union(new Map([[2, 3]]))) Array.from({ length: 2, 0: k }); Object.assign([], 'ab')",
    "new Uint8Array(new ArrayBuffer(8), 2, 3); [..'x'.matchAll(/(?:x|[^y])*/g)]; JSON.parse('[\\\"\\\\ud800\\\"]', (k, v, c) => v); \
    [1].values().map((v) => v).take(1).toArray(); Object.defineProperty([], 'length', { writable: false }).push(1)",
];

fn faces() -> &'static Typefaces<'static> {
    let font = |name: &str| {
        let path = format!(
            "{}/../../userland/font/fonts/noto/{name}.ttf",
            env!("CARGO_MANIFEST_DIR")
        );
        &*std::fs::read(path).expect("a font").leak()
    };
    let faces = Typefaces::parse(
        font("NotoSans-Regular"),
        font("NotoSans-Bold"),
        font("NotoSansMono-Regular"),
    );
    Box::leak(Box::new(faces.expect("fonts")))
}

fn page(html: &str, faces: &'static Typefaces<'static>) -> Page {
    let medium = Medium {
        width: 320.0,
        height: 240.0,
        dark: false,
    };
    let mut page = Page::new(
        Url::parse("https://example.com/").expect("url"),
        html,
        medium,
        faces,
        false,
    );
    page.update();
    page
}

#[test]
fn damaged_pictures_are_refused_without_a_crash() {
    survive("pictures", &PICTURES, 20_000, |data| {
        if hxweb_image::size(data).is_ok_and(|(width, height)| u64::from(width) * u64::from(height) < 1 << 20) {
            let _ = hxweb_image::decode(data);
        }
    });
}

#[test]
fn damaged_compressed_data_is_refused_without_a_crash() {
    survive("brotli", &[PACKED], 4000, |data| {
        let _ = hxweb_brotli::decompress(data, 1 << 20);
    });
    let zlib: &[u8] = &[
        0x78, 0x9c, 0xf3, 0x48, 0xcd, 0xc9, 0xc9, 0x07, 0x00, 0x05, 0x8c, 0x01, 0xf5,
    ];
    survive("inflate", &[zlib], 20_000, |data| {
        let _ = hxweb_inflate::zlib(data, 1 << 16);
        let _ = hxweb_inflate::gzip(data, 1 << 16);
        let _ = hxweb_inflate::inflate(data, 1 << 16);
    });
}

#[test]
fn damaged_certificates_are_refused_without_a_crash() {
    let leaf = hxweb_tls::decode_pem(LEAF).remove(0);
    let trust = TrustStore::from_pem(ROOT);
    survive("certificates", &[&leaf], 5000, |data| {
        let _ = Certificate::parse(data);
        let _ = trust.verify(&[data.to_vec()], "example.com", 1_800_000_000);
    });
}

#[test]
fn damaged_pages_are_laid_out_without_a_crash() {
    let faces = faces();
    survive("pages", &[DOCUMENT.as_bytes(), STYLED.as_bytes()], 3000, |data| {
        page(&String::from_utf8_lossy(data), faces);
    });
}

#[test]
fn damaged_scripts_end_with_an_error_and_not_a_crash() {
    let seeds: Vec<&[u8]> = SCRIPTS.iter().map(|s| s.as_bytes()).collect();
    let work = std::thread::Builder::new().stack_size(64 << 20).spawn(move || {
        survive("scripts", &seeds, 6000, |data| {
            let mut vm = hxweb_js::Vm::new(&mut ());
            vm.limit(Duration::from_millis(100));
            let _ = vm.evaluate(&mut (), &String::from_utf8_lossy(data));
        });
    });
    work.expect("a thread").join().expect("every script ends");
}

#[test]
fn damaged_messages_between_processes_are_refused_without_a_crash() {
    let faces = faces();
    let scene = page(STYLED, faces).painted.scene;
    let resize = Command::Resize {
        width: 800,
        height: 600,
        dark: true,
    };
    let title = Report::Title("title".into()).encode();
    let shown = Report::Scene(scene).encode();
    survive(
        "addresses",
        &[b"https://user@[::1]:80/a/../b%2F?q=1#f"],
        20_000,
        |data| {
            let text = String::from_utf8_lossy(data);
            if let Some(url) = Url::parse(&text) {
                url.join(&text);
            }
        },
    );
    survive("commands", &[&resize.encode()], 4000, |data| {
        let _ = Command::decode(data);
        let _ = Request::decode(data);
        let _ = Reply::decode(data);
    });
    let mut pixels = vec![0u32; 320 * 240];
    survive("reports", &[&shown, &title], 6000, |data| {
        let Some(Report::Scene(scene)) = Report::decode(data) else {
            return;
        };
        paint(&scene, &mut pixels, faces);
    });
}

fn paint(scene: &Scene, pixels: &mut [u32], faces: &Typefaces) {
    let mut target = ImageMut::new(pixels, 320, 240, 320).expect("a canvas");
    let painter = Painter {
        faces,
        pictures: &Picture::new(),
        offsets: &Offsets::new(),
        sketches: &Sketches::new(),
    };
    let view = View {
        area: Rect::new(0, 0, 320, 240),
        scroll: 0,
    };
    painter.paint(&mut target, scene, view);
}

const FONT: &[u8] = include_bytes!("../../../userland/font/fonts/noto/NotoSansMono-Regular.ttf");
const USING_A_FONT: &str = "<style>@font-face { font-family: f; src: url(font) } body { font-family: f }</style>\
    <p>Home menu_open search office AVATAR 0123456789 !?&amp;</p>";

fn show_with_font(faces: &'static Typefaces<'static>, font: &[u8]) {
    let mut tab = Tab::new(faces, Instant::now());
    tab.command(Command::Open {
        url: "https://example.com/".into(),
        fresh: false,
    });
    for body in [USING_A_FONT.as_bytes(), font] {
        for request in tab.take_requests() {
            let response = Response {
                status: 200,
                url: request.url,
                headers: vec![("Content-Type".into(), "text/html".into())],
                cookies: None,
                body: body.to_vec(),
            };
            tab.reply(Reply {
                id: request.id,
                outcome: Ok(response),
            });
        }
        tab.advance(Instant::now() + Duration::from_secs(10));
    }
}

#[test]
fn damaged_web_fonts_are_refused_without_a_crash() {
    let work = std::thread::Builder::new().stack_size(16 << 20).spawn(|| {
        let faces = faces();
        survive("fonts", &[FONT], 300, |data| show_with_font(faces, data));
    });
    work.expect("a thread").join().expect("every font is taken or refused");
}
