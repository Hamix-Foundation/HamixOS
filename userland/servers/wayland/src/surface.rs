use alloc::rc::Rc;
use alloc::vec::Vec;

use hxdraw::{Image as View, ImageMut, Rect};
use wayland_wire::Args;

use crate::client::{Buffer, Client, Context, Fault, invalid};
use crate::protocol::Interface;

const MAX_DEPTH: usize = 8;

#[derive(Clone, Default)]
pub struct Image {
    pub width: u32,
    pub height: u32,
    pub pixels: Vec<u32>,
}

impl Image {
    pub fn blank(width: u32, height: u32) -> Self {
        Self {
            width,
            height,
            pixels: alloc::vec![0; width as usize * height as usize],
        }
    }

    pub fn view(&self) -> Option<View<'_>> {
        View::new(&self.pixels, self.width, self.height, self.width as usize).ok()
    }

    pub fn draw_into(&self, target: &mut ImageMut, area: Rect) {
        if let Some(view) = self.view() {
            let clip = target.set_clip(area);
            target.copy(&view, Rect::new(0, 0, self.width, self.height), area.x, area.y);
            target.set_clip(clip);
        }
    }

    fn blend_at(&mut self, other: &Self, x: i32, y: i32) {
        let (width, height) = (self.width, self.height);
        let (Some(view), Ok(mut target)) = (
            other.view(),
            ImageMut::new(&mut self.pixels, width, height, width as usize),
        ) else {
            return;
        };
        target.blend(&view, Rect::new(0, 0, other.width, other.height), x, y);
    }
}

pub enum Content {
    Copied(Image),
    Held(u32, Rc<Buffer>),
}

impl Content {
    pub fn size(&self) -> (u32, u32) {
        match self {
            Self::Copied(image) => (image.width, image.height),
            Self::Held(_, buffer) => buffer.size(),
        }
    }

    pub fn draw_into(&self, target: &mut ImageMut, area: Rect) {
        match self {
            Self::Copied(image) => image.draw_into(target, area),
            Self::Held(_, buffer) => drop(buffer.copy_into(target, area)),
        }
    }

    pub fn publish_into(&self, target: &mut ImageMut, area: Rect, changed: Rect) -> Option<Rect> {
        match self {
            Self::Copied(image) => {
                let place = changed
                    .offset(area.x, area.y)
                    .intersect(&area)
                    .intersect(&target.bounds());
                target.copy(&image.view()?, place.offset(-area.x, -area.y), place.x, place.y);
                (!place.is_empty()).then_some(place)
            }
            Self::Held(_, buffer) => buffer.copy_into(target, area),
        }
    }

    fn snapshot(&self) -> Image {
        match self {
            Self::Copied(image) => image.clone(),
            Self::Held(_, buffer) => buffer.snapshot(),
        }
    }
}

pub struct Sub {
    pub object: u32,
    pub parent: u32,
    pub at: (i32, i32),
    pub pending: (i32, i32),
}

impl<'c> Client<'c> {
    pub fn compose(&self, root: u32) -> Option<Image> {
        self.compose_at(root, MAX_DEPTH)
    }

    fn compose_at(&self, id: u32, depth: usize) -> Option<Image> {
        let surface = self.surfaces.get(&id)?;
        let mut image = surface.content.as_ref()?.snapshot();
        if depth == 0 {
            return Some(image);
        }
        for &child in &surface.children {
            let at = self.surfaces.get(&child).and_then(|s| s.sub.as_ref()).map(|s| s.at);
            if let (Some((x, y)), Some(layer)) = (at, self.compose_at(child, depth - 1)) {
                image.blend_at(&layer, x, y);
            }
        }
        Some(image)
    }

    pub fn subcompositor(&mut self, object: u32, opcode: u16, args: &mut Args) -> Result<(), Fault> {
        match opcode {
            0 => {
                self.forget(object);
                Ok(())
            }
            1 => {
                let id = args.new_id()?;
                let surface = args.object()?.ok_or(invalid(object, "no surface"))?;
                let parent = args.object()?.ok_or(invalid(object, "no parent"))?;
                if self.kind(surface)? != Interface::Surface || self.kind(parent)? != Interface::Surface {
                    return Err(invalid(object, "subsurfaces join two wl_surfaces"));
                }
                let taken = self
                    .surfaces
                    .get(&surface)
                    .is_some_and(|s| s.sub.is_some() || s.shell.is_some());
                if surface == parent || taken || self.root_of(parent) == surface {
                    return Err(invalid(object, "the surface already has a role"));
                }
                self.create(id, Interface::Subsurface)?;
                self.roles.insert(id, surface);
                self.surface_mut(surface)?.sub = Some(Sub {
                    object: id,
                    parent,
                    at: (0, 0),
                    pending: (0, 0),
                });
                self.surface_mut(parent)?.children.push(surface);
                Ok(())
            }
            _ => Err(invalid(object, "unknown subcompositor request")),
        }
    }

    pub fn subsurface(
        &mut self,
        ctx: &mut Context<'c>,
        object: u32,
        opcode: u16,
        args: &mut Args,
    ) -> Result<(), Fault> {
        let surface = self
            .roles
            .get(&object)
            .copied()
            .ok_or(invalid(object, "no subsurface"))?;
        let parent = self
            .surfaces
            .get(&surface)
            .and_then(|s| s.sub.as_ref())
            .filter(|s| s.object == object)
            .map(|s| s.parent);
        match opcode {
            0 => {
                self.roles.remove(&object);
                if let Some(parent) = parent {
                    let root = self.root_of(parent);
                    if let Some(p) = self.surfaces.get_mut(&parent) {
                        p.children.retain(|&c| c != surface);
                    }
                    if let Some(s) = self.surfaces.get_mut(&surface) {
                        s.sub = None;
                    }
                    self.present(ctx, root, None);
                }
                self.forget(object);
            }
            1 => {
                let at = (args.int()?, args.int()?);
                if let Some(sub) = self.surfaces.get_mut(&surface).and_then(|s| s.sub.as_mut()) {
                    sub.pending = at;
                }
            }
            2 | 3 => {
                let sibling = args.object()?.ok_or(invalid(object, "no sibling"))?;
                let Some(parent) = parent else {
                    return Ok(());
                };
                let children = &mut self.surface_mut(parent)?.children;
                children.retain(|&c| c != surface);
                let place = children.iter().position(|&c| c == sibling);
                let index = match (opcode, place) {
                    (2, Some(i)) => i + 1,
                    (2, None) => 0,
                    (_, Some(i)) => i,
                    (_, None) => 0,
                };
                children.insert(index.min(children.len()), surface);
            }
            4 | 5 => {}
            _ => return Err(invalid(object, "unknown subsurface request")),
        }
        Ok(())
    }
}
