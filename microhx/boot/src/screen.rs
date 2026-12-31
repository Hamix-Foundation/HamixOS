const ASKED: &str = "screen=";
const EDID_BYTES: usize = 128;
const EDID_MAGIC: [u8; 8] = [0, 0xff, 0xff, 0xff, 0xff, 0xff, 0xff, 0];
const FIRST_TIMING: usize = 54;
const SMALLEST: Size = Size {
    width: 1024,
    height: 768,
};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Size {
    pub width: u32,
    pub height: u32,
}

impl Size {
    pub fn asked_in(cmdline: &str) -> Option<Self> {
        let words = cmdline.split_ascii_whitespace();
        words.filter_map(|word| word.strip_prefix(ASKED)).find_map(Self::parse)
    }

    pub fn parse(text: &str) -> Option<Self> {
        let (width, height) = text.split_once('x')?;
        let size = Self {
            width: width.parse().ok()?,
            height: height.parse().ok()?,
        };
        (size.width > 0 && size.height > 0).then_some(size)
    }

    pub const fn holds(self, other: Self) -> bool {
        self.width >= other.width && self.height >= other.height
    }

    const fn area(self) -> u64 {
        self.width as u64 * self.height as u64
    }
}

#[derive(Clone, Copy, Debug)]
pub struct Wish {
    pub asked: Option<Size>,
    pub native: Option<Size>,
    pub current: Option<Size>,
}

pub fn native_size(edid: &[u8]) -> Option<Size> {
    let edid = edid.get(..EDID_BYTES)?;
    let is_whole = edid.iter().fold(0u8, |sum, &byte| sum.wrapping_add(byte)) == 0;
    if !is_whole || edid[..EDID_MAGIC.len()] != EDID_MAGIC {
        return None;
    }
    let timing = &edid[FIRST_TIMING..];
    if timing[0] == 0 && timing[1] == 0 {
        return None;
    }
    let active = |low: usize, high: usize| u32::from(timing[low]) | u32::from(timing[high] & 0xf0) << 4;
    let size = Size {
        width: active(2, 4),
        height: active(5, 7),
    };
    (size.area() > 0).then_some(size)
}

pub fn choose(offered: impl Iterator<Item = (u32, Size)> + Clone, wish: &Wish) -> Option<u32> {
    let exact = |wanted: Option<Size>| {
        let wanted = wanted?;
        offered.clone().find(|&(_, size)| size == wanted).map(|(mode, _)| mode)
    };
    if let Some(mode) = exact(wish.asked).or_else(|| exact(wish.native)) {
        return Some(mode);
    }
    if wish.current.is_some_and(|current| current.holds(SMALLEST)) {
        return None;
    }
    let fits = |size: Size| wish.native.is_none_or(|native| native.holds(size));
    offered
        .filter(|&(_, size)| fits(size))
        .max_by_key(|&(_, size)| size.area())
        .map(|(mode, _)| mode)
}
