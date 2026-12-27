use hxweb::layout::Kind;
use hxweb::{Medium, Page};
use hxweb_scene::Typefaces;
use hxweb_wire::Url;

const NOTO: &str = concat!(env!("CARGO_MANIFEST_DIR"), "/../../userland/font/fonts/noto/");

fn font(name: &str) -> Option<&'static [u8]> {
    std::fs::read(format!("{NOTO}{name}.ttf")).ok().map(|b| &*b.leak())
}

fn run(path: &str, wanted: &str) -> Option<()> {
    let faces = Typefaces::parse(
        font("NotoSans-Regular")?,
        font("NotoSans-Bold")?,
        font("NotoSansMono-Regular")?,
    )?;
    let faces: &'static Typefaces<'static> = Box::leak(Box::new(faces));
    let html = std::fs::read_to_string(path).ok()?;
    let medium = Medium {
        width: 1280.0,
        height: 900.0,
        dark: false,
    };
    let mut page = Page::new(Url::parse("https://example.com/")?, &html, medium, faces, false);
    page.update();
    for frame in &page.frames {
        let Kind::Text(text) = &frame.kind else {
            continue;
        };
        if !text.contains(wanted) {
            continue;
        }
        println!("{text:?} {:?}", frame.bounds());
        let mut up = frame.parent;
        while let Some(parent) = up.map(|p| &page.frames[p.0 as usize]) {
            let node = parent.node.map(|n| page.document.tag(n)).unwrap_or("anonymous");
            println!(
                "  {node} {:?} {:?} lines {} inline {}",
                parent.style.display,
                parent.bounds(),
                parent.lines.len(),
                parent.holds_inline
            );
            up = parent.parent;
        }
    }
    Some(())
}

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    if let [path, wanted] = args.as_slice() {
        run(path, wanted);
    }
}
