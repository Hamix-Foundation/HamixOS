use hxdraw::Rect;
use hxproto::window::Size;

const EIGHTHS: u32 = 5;
const ABOVE_MIDDLE: u32 = 20;
const CLOSE_SIZE: u32 = 28;

pub const fn card_area(screen: Size) -> Rect {
    let (width, height) = (screen.width * EIGHTHS / 8, screen.height * EIGHTHS / 8);
    let x = (screen.width - width) / 2;
    let y = (screen.height - height) / 2 - screen.height / ABOVE_MIDDLE;
    Rect::new(x as i32, y as i32, width, height)
}

pub const fn close_area(corner_x: i32, corner_y: i32) -> Rect {
    let half = CLOSE_SIZE as i32 / 2;
    Rect::new(corner_x - half, corner_y - half, CLOSE_SIZE, CLOSE_SIZE)
}
