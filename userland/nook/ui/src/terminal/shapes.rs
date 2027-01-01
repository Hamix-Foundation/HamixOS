use hxdraw::{Color, ImageMut, Path, Rect, Transform};

const FIRST_LINE: u32 = 0x2500;
const FIRST_BLOCK: u32 = 0x2580;
const LAST_BLOCK: u32 = 0x259f;
const ARM_COUNT: usize = 4;
const EIGHTHS: u32 = 8;
const THICKNESS_SHARE: u32 = 14;
const HEAVY: u32 = 2;
const SHADES: [u32; 3] = [64, 128, 192];
const ARMS: &[u8; 128 * 4] = b"\
    0101020210102020000000000000000000000000000000000110021001200220\
    0011001200210022110012002100220010011002200120021110121021101120\
    2120221012202220101110122011102120212012102220220111011202110212\
    0121012202210222110111021201120221012102220122021111111212111212\
    2111112121212112221111221221221212222122222122220000000000000000\
    0303303003100130033000130031003313003100330010033001300313103130\
    3330101330313033031301310333130331013303131331313333000000000000\
    0000000000000000000110000100001000022000020000200201102001022010\
    ";

const UPPER_LEFT: u8 = 1;
const UPPER_RIGHT: u8 = 2;
const LOWER_LEFT: u8 = 4;
const LOWER_RIGHT: u8 = 8;
const QUADRANTS: [u8; 10] = [
    LOWER_LEFT,
    LOWER_RIGHT,
    UPPER_LEFT,
    UPPER_LEFT | LOWER_LEFT | LOWER_RIGHT,
    UPPER_LEFT | LOWER_RIGHT,
    UPPER_LEFT | UPPER_RIGHT | LOWER_LEFT,
    UPPER_LEFT | UPPER_RIGHT | LOWER_RIGHT,
    UPPER_RIGHT,
    UPPER_RIGHT | LOWER_LEFT,
    UPPER_RIGHT | LOWER_LEFT | LOWER_RIGHT,
];

#[derive(Clone, Copy, PartialEq, Eq)]
enum Arm {
    None,
    Light,
    Heavy,
    Double,
}

fn arms_of(code: u32) -> Option<[Arm; ARM_COUNT]> {
    let at = code.checked_sub(FIRST_LINE)? as usize * ARM_COUNT;
    let digits: [u8; ARM_COUNT] = ARMS.get(at..at + ARM_COUNT)?.try_into().ok()?;
    (digits != *b"0000").then_some(digits.map(|digit| match digit {
        b'1' => Arm::Light,
        b'2' => Arm::Heavy,
        b'3' => Arm::Double,
        _ => Arm::None,
    }))
}

struct Pen<'i, 'p> {
    image: &'i mut ImageMut<'p>,
    cell: Rect,
    color: Color,
    light: i32,
}

impl Pen<'_, '_> {
    fn part(&mut self, x: (i32, i32), y: (i32, i32)) {
        let area = Rect::new(
            self.cell.x + x.0,
            self.cell.y + y.0,
            (x.1 - x.0).max(0) as u32,
            (y.1 - y.0).max(0) as u32,
        );
        self.image.fill(area, self.color);
    }

    fn segment(&mut self, side: usize, across: i32, thickness: i32, inset: i32) {
        let (width, height) = (self.cell.width as i32, self.cell.height as i32);
        let is_vertical = side.is_multiple_of(2);
        let (span, length) = if is_vertical { (width, height) } else { (height, width) };
        let from = (span - thickness) / 2 + across;
        let middle = (length - self.light) / 2;
        let along = match side {
            1 | 2 => (middle + inset, length),
            _ => (0, middle + self.light - inset),
        };
        match is_vertical {
            true => self.part((from, from + thickness), along),
            false => self.part(along, (from, from + thickness)),
        }
    }

    fn arm(&mut self, arms: &[Arm; ARM_COUNT], side: usize) {
        let gap = self.light + 1;
        let (before, after) = match side.is_multiple_of(2) {
            true => (arms[3], arms[1]),
            false => (arms[0], arms[2]),
        };
        match arms[side] {
            Arm::None => {}
            Arm::Light | Arm::Heavy => {
                let is_heavy = arms[side] == Arm::Heavy;
                let thickness = if is_heavy {
                    self.light * HEAVY as i32
                } else {
                    self.light
                };
                let is_end = arms[(side + 2) % ARM_COUNT] == Arm::None;
                let inset = match (is_end, before == Arm::Double, after == Arm::Double) {
                    (true, true, true) => gap,
                    (true, true, false) | (true, false, true) => -gap,
                    _ if before == Arm::Heavy || after == Arm::Heavy => -(self.light / 2),
                    _ => 0,
                };
                self.segment(side, 0, thickness, inset);
            }
            Arm::Double => {
                for (across, near, far) in [(-gap, before, after), (gap, after, before)] {
                    let inset = match (near, far) {
                        (Arm::Double, _) => gap,
                        (_, Arm::Double) => -gap,
                        _ => 0,
                    };
                    self.segment(side, across, self.light, inset);
                }
            }
        }
    }

    fn corner(&mut self, right: bool, down: bool) {
        let (width, height) = (self.cell.width as f32, self.cell.height as f32);
        let half = self.light as f32 / 2.0;
        let x = ((self.cell.width as i32 - self.light) / 2) as f32 + half;
        let y = ((self.cell.height as i32 - self.light) / 2) as f32 + half;
        let (edge_x, edge_y) = (if right { width } else { 0.0 }, if down { height } else { 0.0 });
        let reach = (width - x).min(x);
        let (turn_x, turn_y) = (
            if right { x + reach } else { x - reach },
            if down { y + reach } else { y - reach },
        );
        let mut line = Path::new(Transform {
            scale_x: 1.0,
            scale_y: 1.0,
            dx: self.cell.x as f32,
            dy: self.cell.y as f32,
        });
        line.move_to(x, edge_y);
        line.line_to(x, turn_y);
        line.quad_to(x, y, turn_x, y);
        line.line_to(edge_x, y);
        self.image.fill_path(&line.stroke(self.light as f32), self.color);
    }

    fn block(&mut self, place: u32) {
        let (width, height) = (self.cell.width as i32, self.cell.height as i32);
        let share = |length: i32, eighths: u32| (length as u32 * eighths + EIGHTHS / 2) as i32 / EIGHTHS as i32;
        let (middle_x, middle_y) = (share(width, 4), share(height, 4));
        match place {
            0 => self.part((0, width), (0, middle_y)),
            1..=8 => self.part((0, width), (share(height, EIGHTHS - place), height)),
            9..=15 => self.part((0, share(width, 16 - place)), (0, height)),
            16 => self.part((middle_x, width), (0, height)),
            17..=19 => self.image.fill(self.cell, self.color.fade(SHADES[place as usize - 17])),
            20 => self.part((0, width), (0, share(height, 1))),
            21 => self.part((width - share(width, 1), width), (0, height)),
            _ => {
                let filled = QUADRANTS.get(place as usize - 22).copied().unwrap_or(0);
                let quadrants = [
                    (UPPER_LEFT, (0, middle_x), (0, middle_y)),
                    (UPPER_RIGHT, (middle_x, width), (0, middle_y)),
                    (LOWER_LEFT, (0, middle_x), (middle_y, height)),
                    (LOWER_RIGHT, (middle_x, width), (middle_y, height)),
                ];
                for (quadrant, x, y) in quadrants {
                    if filled & quadrant != 0 {
                        self.part(x, y);
                    }
                }
            }
        }
    }
}

pub fn draw(image: &mut ImageMut, c: char, cell: Rect, color: Color) -> bool {
    let code = u32::from(c);
    if !(FIRST_LINE..=LAST_BLOCK).contains(&code) {
        return false;
    }
    let light = (cell.height / THICKNESS_SHARE).max(1) as i32;
    let mut pen = Pen {
        image,
        cell,
        color,
        light,
    };
    if let Some(arms) = arms_of(code) {
        for side in 0..ARM_COUNT {
            pen.arm(&arms, side);
        }
        return true;
    }
    match c {
        '╭' => pen.corner(true, true),
        '╮' => pen.corner(false, true),
        '╯' => pen.corner(false, false),
        '╰' => pen.corner(true, false),
        _ if code >= FIRST_BLOCK => pen.block(code - FIRST_BLOCK),
        _ => return false,
    }
    true
}
