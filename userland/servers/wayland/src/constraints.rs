use hxproto::window::{CONFINE_AREA, CONFINE_LOCK, CONFINE_NONE, Event};
use wayland_wire::Args;

use crate::client::{Client, Fault, invalid, unsupported};
use crate::protocol::*;

const LIFETIME_ONESHOT: u32 = 1;
const LIFETIME_PERSISTENT: u32 = 2;
const ERROR_ALREADY_CONSTRAINED: u32 = 1;

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Hold {
    Lock,
    Confine,
}

impl Hold {
    const fn mode(self) -> u8 {
        match self {
            Self::Lock => CONFINE_LOCK,
            Self::Confine => CONFINE_AREA,
        }
    }

    const fn started(self) -> u16 {
        match self {
            Self::Lock => LOCKED_POINTER_LOCKED,
            Self::Confine => CONFINED_POINTER_CONFINED,
        }
    }

    const fn ended(self) -> u16 {
        match self {
            Self::Lock => LOCKED_POINTER_UNLOCKED,
            Self::Confine => CONFINED_POINTER_UNCONFINED,
        }
    }
}

#[derive(Clone, Copy)]
pub struct Constraint {
    object: u32,
    surface: u32,
    hold: Hold,
    persistent: bool,
    active: bool,
    spent: bool,
}

impl<'c> Client<'c> {
    pub fn relative_pointer_manager(&mut self, object: u32, opcode: u16, args: &mut Args) -> Result<(), Fault> {
        match opcode {
            0 => {
                self.forget(object);
                Ok(())
            }
            1 => {
                let id = args.new_id()?;
                let pointer = args.object()?.ok_or(invalid(object, "no pointer"))?;
                if self.kind(pointer)? != Interface::Pointer {
                    return Err(invalid(object, "get_relative_pointer needs a wl_pointer"));
                }
                self.create(id, Interface::RelativePointer)?;
                self.relative_pointers.push(id);
                Ok(())
            }
            _ => Err(invalid(object, "unknown relative pointer manager request")),
        }
    }

    pub fn relative_pointer(&mut self, object: u32, opcode: u16) -> Result<(), Fault> {
        self.destroy_only(object, opcode, |c| c.relative_pointers.retain(|&p| p != object))
    }

    pub fn pointer_constraints(&mut self, object: u32, opcode: u16, args: &mut Args) -> Result<(), Fault> {
        let hold = match opcode {
            0 => {
                self.forget(object);
                return Ok(());
            }
            1 => Hold::Lock,
            2 => Hold::Confine,
            _ => return Err(invalid(object, "unknown pointer constraints request")),
        };
        let id = args.new_id()?;
        let surface = args.object()?.ok_or(invalid(object, "no surface"))?;
        let pointer = args.object()?.ok_or(invalid(object, "no pointer"))?;
        let _region = args.object()?;
        let lifetime = args.uint()?;
        if self.kind(surface)? != Interface::Surface || self.kind(pointer)? != Interface::Pointer {
            return Err(invalid(object, "a constraint needs a wl_surface and a wl_pointer"));
        }
        if !matches!(lifetime, LIFETIME_ONESHOT | LIFETIME_PERSISTENT) {
            return Err(invalid(object, "unknown constraint lifetime"));
        }
        if self.constraint.is_some_and(|c| c.surface == surface) {
            return Err(Fault::Protocol {
                object,
                code: ERROR_ALREADY_CONSTRAINED,
                text: "the surface is already constrained",
            });
        }
        let interface = match hold {
            Hold::Lock => Interface::LockedPointer,
            Hold::Confine => Interface::ConfinedPointer,
        };
        self.create(id, interface)?;
        if let Some(old) = self.constraint.take() {
            self.end_constraint(old);
        }
        self.constraint = Some(Constraint {
            object: id,
            surface,
            hold,
            persistent: lifetime == LIFETIME_PERSISTENT,
            active: false,
            spent: false,
        });
        if self.keyboard_on == Some(surface) {
            self.activate_constraint();
        }
        Ok(())
    }

    pub fn constrained_pointer(&mut self, object: u32, opcode: u16, args: &mut Args) -> Result<(), Fault> {
        match opcode {
            0 => {
                if let Some(c) = self.constraint.filter(|c| c.object == object) {
                    self.constraint = None;
                    self.release_window(c);
                }
                self.forget(object);
                Ok(())
            }
            1 if self.kind(object)? == Interface::LockedPointer => {
                let _hint = (args.int()?, args.int()?);
                Ok(())
            }
            1 | 2 => {
                let _region = args.object()?;
                Ok(())
            }
            _ => Err(unsupported(object, "unknown pointer constraint request")),
        }
    }

    pub fn activate_constraint(&mut self) {
        let Some(c) = self.constraint.filter(|c| !c.active && !c.spent) else {
            return;
        };
        if self.confine_window(c.surface, c.hold.mode()) {
            drop(self.output.message(c.object, c.hold.started()));
            self.constraint = Some(Constraint { active: true, ..c });
        }
    }

    pub fn suspend_constraint(&mut self) {
        let Some(c) = self.constraint.filter(|c| c.active) else {
            return;
        };
        self.release_window(c);
        drop(self.output.message(c.object, c.hold.ended()));
        self.constraint = Some(Constraint {
            active: false,
            spent: !c.persistent,
            ..c
        });
    }

    fn end_constraint(&mut self, c: Constraint) {
        if c.active {
            self.release_window(c);
            drop(self.output.message(c.object, c.hold.ended()));
        }
    }

    fn release_window(&mut self, c: Constraint) {
        if c.active {
            self.confine_window(c.surface, CONFINE_NONE);
        }
    }

    pub fn forget_constraint_on(&mut self, surface: u32) {
        if let Some(c) = self.constraint.filter(|c| c.surface == surface) {
            self.release_window(c);
            self.constraint = Some(Constraint {
                active: false,
                spent: true,
                ..c
            });
        }
    }

    pub fn relative_motion(&mut self, event: &Event) {
        let micros = hxrt::time::monotonic_ns() / 1000;
        let (dx, dy) = (event.x as f32, event.y as f32);
        for p in self.relative_pointers.clone() {
            drop(
                self.output
                    .message(p, RELATIVE_POINTER_MOTION)
                    .uint((micros >> 32) as u32)
                    .uint(micros as u32)
                    .fixed(dx)
                    .fixed(dy)
                    .fixed(dx)
                    .fixed(dy),
            );
        }
        for p in self.pointers.clone() {
            self.pointer_frame(p);
        }
    }
}
