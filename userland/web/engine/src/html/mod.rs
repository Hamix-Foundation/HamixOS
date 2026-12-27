mod encoding;
mod entities;
mod serialize;
mod tokenizer;
mod tree;

pub use encoding::decode;
pub use serialize::{inner_html, outer_html};
pub use tree::{adopt_shadows, parse, parse_fragment};

pub const VOID: [&str; 14] = [
    "area", "base", "br", "col", "embed", "hr", "img", "input", "link", "meta", "param", "source", "track", "wbr",
];
