use crate::{LEFT_ALT, LEFT_CTRL, LEFT_LOGO, LEFT_SHIFT, RELEASED, RIGHT_ALT, RIGHT_CTRL, RIGHT_LOGO, RIGHT_SHIFT};

const MODIFIERS: [u16; 6] = [LEFT_SHIFT, RIGHT_SHIFT, LEFT_CTRL, RIGHT_CTRL, LEFT_ALT, RIGHT_ALT];

#[derive(Clone, Copy, Debug, Default)]
pub struct LogoTap {
    held: u8,
    pressed: Option<u16>,
}

impl LogoTap {
    pub fn key(&mut self, code: u16, action: u8) -> bool {
        let is_down = action != RELEASED;
        if matches!(code, LEFT_LOGO | RIGHT_LOGO) {
            if !is_down {
                return self.pressed.take() == Some(code);
            }
            if self.pressed != Some(code) {
                self.pressed = (self.pressed.is_none() && self.held == 0).then_some(code);
            }
            return false;
        }
        if let Some(place) = MODIFIERS.iter().position(|&modifier| modifier == code) {
            match is_down {
                true => self.held |= 1 << place,
                false => self.held &= !(1 << place),
            }
        }
        if is_down {
            self.spoil();
        }
        false
    }

    pub const fn spoil(&mut self) {
        self.pressed = None;
    }
}
