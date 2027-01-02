use hxdraw::Rect;

const REACH: i32 = 10;
const EDGE: i32 = 2;
const CORNER: i32 = 90;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Zone {
    Left,
    Right,
    Whole,
    TopLeft,
    TopRight,
    BottomLeft,
    BottomRight,
}

impl Zone {
    pub fn under((x, y): (i32, i32), screen: (u32, u32), work: Rect) -> Option<Self> {
        let (right, bottom) = (screen.0 as i32 - 1, screen.1 as i32 - 1);
        let far = right.min(work.x + work.width as i32 - 1);
        let (is_left, is_right) = (x <= work.x + EDGE, x >= far - EDGE);
        let (is_high, is_low) = (y < work.y + CORNER, y > bottom - CORNER);
        match (is_left, is_right) {
            (true, _) if is_high => Some(Self::TopLeft),
            (true, _) if is_low => Some(Self::BottomLeft),
            (true, _) => Some(Self::Left),
            (_, true) if is_high => Some(Self::TopRight),
            (_, true) if is_low => Some(Self::BottomRight),
            (_, true) => Some(Self::Right),
            _ => (y <= work.y + EDGE).then_some(Self::Whole),
        }
    }

    pub const fn area(self, work: Rect) -> Rect {
        let (left, top) = (work.width / 2, work.height / 2);
        let (right, low) = (work.width - left, work.height - top);
        let (middle_x, middle_y) = (work.x + left as i32, work.y + top as i32);
        match self {
            Self::Whole => work,
            Self::Left => Rect::new(work.x, work.y, left, work.height),
            Self::Right => Rect::new(middle_x, work.y, right, work.height),
            Self::TopLeft => Rect::new(work.x, work.y, left, top),
            Self::TopRight => Rect::new(middle_x, work.y, right, top),
            Self::BottomLeft => Rect::new(work.x, middle_y, left, low),
            Self::BottomRight => Rect::new(middle_x, middle_y, right, low),
        }
    }
}

fn pull(start: i32, length: u32, from: i32, room: u32) -> i32 {
    let far = from + room as i32 - length as i32;
    if (start - from).abs() <= REACH {
        from
    } else if (start - far).abs() <= REACH {
        far
    } else {
        start
    }
}

pub fn attracted(frame: Rect, work: Rect) -> (i32, i32) {
    (
        pull(frame.x, frame.width, work.x, work.width),
        pull(frame.y, frame.height, work.y, work.height),
    )
}

pub fn brought_inside(window: Rect, work: Rect, shrinks: bool) -> Rect {
    let (width, height) = match shrinks {
        true => (window.width.min(work.width), window.height.min(work.height)),
        false => (window.width, window.height),
    };
    let held = |at: i32, size: u32, start: i32, room: u32| at.min(start + room as i32 - size as i32).max(start);
    Rect::new(
        held(window.x, width, work.x, work.width),
        held(window.y, height, work.y, work.height),
        width,
        height,
    )
}
