#![no_std]

pub const FITS: u32 = 0;
const WHOLE: u32 = 100;
const STEPS: [u32; 11] = [10, 25, 50, 75, 100, 150, 200, 300, 400, 600, 800];
const EXTENSIONS: [&str; 6] = ["png", "jpg", "jpeg", "gif", "webp", "ico"];

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Size {
    pub width: u32,
    pub height: u32,
}

impl Size {
    const fn at_percent(self, percent: u32) -> Self {
        Self {
            width: scaled(self.width, percent, WHOLE),
            height: scaled(self.height, percent, WHOLE),
        }
    }
}

const fn scaled(length: u32, part: u32, whole: u32) -> u32 {
    let length = length as u64 * part as u64 / whole as u64;
    if length == 0 { 1 } else { length as u32 }
}

pub fn is_picture(name: &str) -> bool {
    name.rsplit_once('.').is_some_and(|(stem, extension)| {
        let is_known = EXTENSIONS.iter().any(|known| extension.eq_ignore_ascii_case(known));
        is_known && !stem.is_empty()
    })
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct View {
    percent: u32,
    pan: (i32, i32),
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Placement {
    pub x: i32,
    pub y: i32,
    pub size: Size,
}

fn fitting_percent(picture: Size, room: Size) -> u32 {
    let percent = |room: u32, side: u32| (u64::from(room) * u64::from(WHOLE) / u64::from(side.max(1))) as u32;
    percent(room.width, picture.width)
        .min(percent(room.height, picture.height))
        .clamp(1, WHOLE)
}

fn fitted(picture: Size, room: Size) -> Size {
    if picture.width <= room.width && picture.height <= room.height {
        return picture;
    }
    let is_wide = u64::from(picture.width) * u64::from(room.height) > u64::from(picture.height) * u64::from(room.width);
    match is_wide {
        true => Size {
            width: room.width.max(1),
            height: scaled(picture.height, room.width, picture.width),
        },
        false => Size {
            width: scaled(picture.width, room.height, picture.height),
            height: room.height.max(1),
        },
    }
}

fn place(room: u32, side: u32, pan: i32) -> i32 {
    let free = room as i32 - side as i32;
    match free < 0 {
        true => (free / 2 + pan).clamp(free, 0),
        false => free / 2,
    }
}

impl View {
    pub const fn fits(&self) -> bool {
        self.percent == FITS
    }

    pub fn percent(&self, picture: Size, room: Size) -> u32 {
        match self.percent {
            FITS => fitting_percent(picture, room),
            percent => percent,
        }
    }

    pub fn zoom_in(&mut self, picture: Size, room: Size) {
        let now = self.percent(picture, room);
        self.set(STEPS.iter().copied().find(|&step| step > now).unwrap_or(now), now);
    }

    pub fn zoom_out(&mut self, picture: Size, room: Size) {
        let now = self.percent(picture, room);
        self.set(STEPS.iter().rev().copied().find(|&step| step < now).unwrap_or(now), now);
    }

    pub fn show_whole(&mut self) {
        *self = Self::default();
    }

    pub fn show_actual(&mut self, picture: Size, room: Size) {
        self.set(WHOLE, self.percent(picture, room));
    }

    fn set(&mut self, percent: u32, before: u32) {
        let follow = |pan: i32| (i64::from(pan) * i64::from(percent) / i64::from(before.max(1))) as i32;
        self.pan = (follow(self.pan.0), follow(self.pan.1));
        self.percent = percent;
    }

    pub fn placement(&self, picture: Size, room: Size) -> Placement {
        let size = match self.percent {
            FITS => fitted(picture, room),
            percent => picture.at_percent(percent),
        };
        Placement {
            x: place(room.width, size.width, self.pan.0),
            y: place(room.height, size.height, self.pan.1),
            size,
        }
    }

    pub fn move_by(&mut self, step: (i32, i32), picture: Size, room: Size) {
        let size = self.placement(picture, room).size;
        let bounded = |pan: i32, room: u32, side: u32| {
            let most = (side.saturating_sub(room) / 2) as i32;
            pan.clamp(-most, most)
        };
        self.pan = (
            bounded(self.pan.0.saturating_add(step.0), room.width, size.width),
            bounded(self.pan.1.saturating_add(step.1), room.height, size.height),
        );
    }
}
