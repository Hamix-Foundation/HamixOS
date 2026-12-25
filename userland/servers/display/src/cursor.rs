use hxdraw::{Color, ImageMut, Rect};
use hxproto::window::{
    CURSOR_CROSSHAIR, CURSOR_HIDDEN, CURSOR_MOVE, CURSOR_NOT_ALLOWED, CURSOR_POINTER, CURSOR_RESIZE_EW,
    CURSOR_RESIZE_NESW, CURSOR_RESIZE_NS, CURSOR_RESIZE_NWSE, CURSOR_TEXT, CURSOR_WAIT,
};

const REACH: i32 = 16;

const ARROW: [&[u8]; 16] = [
    b"X          ",
    b"XX         ",
    b"X.X        ",
    b"X..X       ",
    b"X...X      ",
    b"X....X     ",
    b"X.....X    ",
    b"X......X   ",
    b"X.......X  ",
    b"X........X ",
    b"X.....XXXXX",
    b"X..X..X    ",
    b"X.X X..X   ",
    b"XX  X..X   ",
    b"X    X..X  ",
    b"     XXXX  ",
];

const TEXT: [&[u8]; 16] = [
    b"XXX XXX", b"X..X..X", b"XXX.XXX", b"  X.X  ", b"  X.X  ", b"  X.X  ", b"  X.X  ", b"  X.X  ", b"  X.X  ",
    b"  X.X  ", b"  X.X  ", b"  X.X  ", b"  X.X  ", b"XXX.XXX", b"X..X..X", b"XXX XXX",
];

const POINTER: [&[u8]; 16] = [
    b"    XX           ",
    b"   X..X          ",
    b"   X..X          ",
    b"   X..X          ",
    b"   X..XXX        ",
    b"   X..X..XXX     ",
    b"   X..X..X..XX   ",
    b"XX X..X..X..X.X  ",
    b"X..X..........X  ",
    b"X...X.........X  ",
    b" X............X  ",
    b"  X...........X  ",
    b"  X..........X   ",
    b"   X.........X   ",
    b"    X.......X    ",
    b"    XXXXXXXXX    ",
];

const WAIT: [&[u8]; 15] = [
    b"XXXXXXXXXXX",
    b"X.........X",
    b"XX.......XX",
    b" X.......X ",
    b"  X.....X  ",
    b"   X...X   ",
    b"    X.X    ",
    b"     X     ",
    b"    X.X    ",
    b"   X...X   ",
    b"  X.....X  ",
    b" X.......X ",
    b"XX.......XX",
    b"X.........X",
    b"XXXXXXXXXXX",
];

const CROSSHAIR: [&[u8]; 15] = [
    b"      XXX      ",
    b"      X.X      ",
    b"      X.X      ",
    b"      X.X      ",
    b"      X.X      ",
    b"      X.X      ",
    b"XXXXXXX.XXXXXXX",
    b"X.............X",
    b"XXXXXXX.XXXXXXX",
    b"      X.X      ",
    b"      X.X      ",
    b"      X.X      ",
    b"      X.X      ",
    b"      X.X      ",
    b"      XXX      ",
];

const MOVE: [&[u8]; 15] = [
    b"       X       ",
    b"      X.X      ",
    b"     X...X     ",
    b"    XXX.XXX    ",
    b"   X  X.X  X   ",
    b"  XX  X.X  XX  ",
    b" X.XXXX.XXXX.X ",
    b"X.............X",
    b" X.XXXX.XXXX.X ",
    b"  XX  X.X  XX  ",
    b"   X  X.X  X   ",
    b"    XXX.XXX    ",
    b"     X...X     ",
    b"      X.X      ",
    b"       X       ",
];

const RESIZE: [&[u8]; 9] = [
    b"    X       X    ",
    b"   XX       XX   ",
    b"  X.XXXXXXXXX.X  ",
    b" X.............X ",
    b"X...............X",
    b" X.............X ",
    b"  X.XXXXXXXXX.X  ",
    b"   XX       XX   ",
    b"    X       X    ",
];

const DIAGONAL: [&[u8]; 14] = [
    b"XXXXXX         ",
    b"X....X         ",
    b"X...X          ",
    b"X....X         ",
    b"X.XX..X        ",
    b"XX  X..X       ",
    b"     X..X      ",
    b"      X..X     ",
    b"       X..X  XX",
    b"        X..XX.X",
    b"         X....X",
    b"          X...X",
    b"         X....X",
    b"         XXXXXX",
];

const NOT_ALLOWED_RADIUS: i32 = 7;

#[derive(Clone, Copy)]
enum Orientation {
    Plain,
    Transposed,
    Mirrored,
}

#[derive(Clone, Copy)]
struct Bitmap {
    rows: &'static [&'static [u8]],
    hotspot: (i32, i32),
    orientation: Orientation,
}

impl Bitmap {
    const fn plain(rows: &'static [&'static [u8]], hotspot: (i32, i32)) -> Self {
        Self {
            rows,
            hotspot,
            orientation: Orientation::Plain,
        }
    }

    fn size(&self) -> (i32, i32) {
        let (w, h) = (self.rows[0].len() as i32, self.rows.len() as i32);
        match self.orientation {
            Orientation::Transposed => (h, w),
            _ => (w, h),
        }
    }

    fn cell(&self, column: i32, row: i32) -> u8 {
        let (x, y) = match self.orientation {
            Orientation::Plain => (column, row),
            Orientation::Transposed => (row, column),
            Orientation::Mirrored => (self.rows[0].len() as i32 - 1 - column, row),
        };
        self.rows[y as usize].get(x as usize).copied().unwrap_or(b' ')
    }
}

enum Shape {
    Bitmap(Bitmap),
    NotAllowed,
    Hidden,
}

fn shape(kind: u8) -> Shape {
    let bitmap = match kind {
        CURSOR_TEXT => Bitmap::plain(&TEXT, (3, 8)),
        CURSOR_POINTER => Bitmap::plain(&POINTER, (4, 0)),
        CURSOR_WAIT => Bitmap::plain(&WAIT, (5, 7)),
        CURSOR_CROSSHAIR => Bitmap::plain(&CROSSHAIR, (7, 7)),
        CURSOR_MOVE => Bitmap::plain(&MOVE, (7, 7)),
        CURSOR_RESIZE_EW => Bitmap::plain(&RESIZE, (8, 4)),
        CURSOR_RESIZE_NS => Bitmap {
            rows: &RESIZE,
            hotspot: (4, 8),
            orientation: Orientation::Transposed,
        },
        CURSOR_RESIZE_NWSE => Bitmap::plain(&DIAGONAL, (7, 7)),
        CURSOR_RESIZE_NESW => Bitmap {
            rows: &DIAGONAL,
            hotspot: (7, 7),
            orientation: Orientation::Mirrored,
        },
        CURSOR_NOT_ALLOWED => return Shape::NotAllowed,
        CURSOR_HIDDEN => return Shape::Hidden,
        _ => Bitmap::plain(&ARROW, (0, 0)),
    };
    Shape::Bitmap(bitmap)
}

pub const fn known(kind: u8) -> bool {
    kind <= CURSOR_HIDDEN
}

pub fn area(x: i32, y: i32) -> Rect {
    Rect::new(x - REACH, y - REACH, 2 * REACH as u32, 2 * REACH as u32)
}

fn put(target: &mut ImageMut, clip: Rect, x: i32, y: i32, color: Color) {
    if clip.contains(x, y) {
        target.set(x, y, color);
    }
}

fn not_allowed(dx: i32, dy: i32) -> Option<Color> {
    let d2 = dx * dx + dy * dy;
    let inside = d2 < 25;
    match (d2, (dx + dy).abs()) {
        (25..=42, _) => Some(Color::BLACK),
        (16..=24 | 43..=56, _) => Some(Color::WHITE),
        (_, 0 | 1) if inside => Some(Color::BLACK),
        (_, 2) if inside => Some(Color::WHITE),
        _ => None,
    }
}

pub fn draw(target: &mut ImageMut, kind: u8, x: i32, y: i32, clip: Rect) {
    match shape(kind) {
        Shape::Hidden => {}
        Shape::NotAllowed => {
            let r = NOT_ALLOWED_RADIUS;
            for dy in -r..=r {
                for dx in -r..=r {
                    if let Some(color) = not_allowed(dx, dy) {
                        put(target, clip, x + dx, y + dy, color);
                    }
                }
            }
        }
        Shape::Bitmap(bitmap) => {
            let (width, height) = bitmap.size();
            let (left, top) = (x - bitmap.hotspot.0, y - bitmap.hotspot.1);
            for row in 0..height {
                for column in 0..width {
                    let color = match bitmap.cell(column, row) {
                        b'X' => Color::WHITE,
                        b'.' => Color::BLACK,
                        _ => continue,
                    };
                    put(target, clip, left + column, top + row, color);
                }
            }
        }
    }
}
