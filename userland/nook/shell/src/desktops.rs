use alloc::string::String;

use hxdisplay::{Connection, WindowError, card_area, close_area};
use hxdraw::Rect;
use hxproto::window::{Desktops, Effects, LAYER_OVERLAY, Pointing, Toplevel};
use hxrt::println;
use nook_ui::app::{AppWindow, chosen_effects, chosen_pointing};
use nook_ui::{NodeId, ROOT, Spec, Ui, icons};

const CAPTION_WIDTH: u32 = 560;
const CAPTION_HEIGHT: u32 = 40;
const CAPTION_GAP: i32 = 14;
const TAG_WIDTH: u32 = 360;
const HINT: &str = "Desktops (Super+Tab)";

pub struct DesktopSwitch<'c> {
    pub caption: AppWindow<'c>,
    pub tag: AppWindow<'c>,
    pub cross: AppWindow<'c>,
    button: NodeId,
    name: NodeId,
    effects: Option<Effects>,
    pointing: Option<Pointing>,
    desktops: Desktops,
}

impl<'c> DesktopSwitch<'c> {
    pub fn new(connection: &'c Connection, ui: &mut Ui, parent: NodeId) -> Result<Self, WindowError> {
        let screen = connection.screen()?;
        let card = card_area(screen);
        let width = CAPTION_WIDTH.min(screen.width);
        let area = Rect::new(
            (screen.width - width) as i32 / 2,
            card.y + card.height as i32 + CAPTION_GAP,
            width,
            CAPTION_HEIGHT,
        );
        let mut caption = AppWindow::fixed(connection, Spec::new("overview"), area, 0)?;
        caption.set_layer(LAYER_OVERLAY)?;
        let name = caption.ui().add(ROOT, Spec::label("").class("overview-name"));
        let mut tag = AppWindow::fixed(connection, Spec::new("window-tag"), Rect::sized(1, 1), 0)?;
        tag.set_layer(LAYER_OVERLAY)?;
        let mut cross = AppWindow::fixed(connection, Spec::new("window-cross"), close_area(0, 0), 0)?;
        cross.set_layer(LAYER_OVERLAY)?;
        cross.ui().add(ROOT, Spec::label("").icon(&icons::CLOSE));
        let spec = Spec::button("").class("desks").icon(&icons::DESKTOPS).tooltip(HINT);
        Ok(Self {
            caption,
            tag,
            cross,
            button: ui.add(parent, spec),
            name,
            effects: None,
            pointing: None,
            desktops: Desktops::default(),
        })
    }

    pub fn configure(&mut self, connection: &Connection) {
        let (effects, pointing) = (Some(chosen_effects()), Some(chosen_pointing()));
        if effects != self.effects {
            if let Some(Err(e)) = effects.map(|effects| connection.set_effects(effects)) {
                println!("nook: cannot set the animations: {e:?}");
            }
            self.effects = effects;
        }
        if pointing != self.pointing {
            if let Some(Err(e)) = pointing.map(|pointing| connection.set_pointing(pointing)) {
                println!("nook: cannot set the mouse and touchpad: {e:?}");
            }
            self.pointing = pointing;
        }
    }

    pub fn show(&mut self, connection: &Connection, ui: &mut Ui) -> Result<(), WindowError> {
        let desktops = connection.desktops()?;
        let windows = connection.toplevels()?;
        ui.set_hidden(self.button, desktops.count < 2);
        ui.set_checked(self.button, desktops.is_overview);
        if desktops.current != self.desktops.current {
            println!("nook: desktop {}", desktops.current + 1);
        }
        let was_open = self.desktops.is_overview;
        self.name_window(connection, &desktops, &windows)?;
        self.desktops = desktops;
        if desktops.is_overview {
            let name = alloc::format!("Desktop {}", desktops.marked + 1);
            let caption = self.caption.ui();
            caption.set_text(self.name, &name);
            println!("nook: overview marks desktop {}", desktops.marked + 1);
            match was_open {
                true => self.caption.redraw_if_dirty()?,
                false => self.caption.show()?,
            }
        } else if was_open {
            self.caption.hide()?;
            println!("nook: overview closed");
        }
        Ok(())
    }

    fn name_window(
        &mut self,
        connection: &Connection,
        desktops: &Desktops,
        windows: &[Toplevel],
    ) -> Result<(), WindowError> {
        if desktops.pointed == self.desktops.pointed {
            return Ok(());
        }
        let is_pointed = |window: &&Toplevel| window.surface == desktops.pointed;
        let Some(window) = windows.iter().find(is_pointed).filter(|_| desktops.is_overview) else {
            self.cross.hide()?;
            return self.tag.hide();
        };
        let title = String::from_utf8_lossy(window.title.as_slice());
        let ui = self.tag.ui();
        ui.remove_children(ROOT);
        ui.add(ROOT, Spec::label(&title).shrink());
        let (width, height) = ui.measure_root(TAG_WIDTH);
        let screen = connection.screen()?;
        let left = (desktops.spot_x - width as i32 / 2).clamp(0, (screen.width as i32 - width as i32).max(0));
        let top = desktops.spot_y - height as i32 / 2;
        self.tag.reshape(Rect::new(left, top, width.max(1), height.max(1)))?;
        let cross = close_area(desktops.corner_x, desktops.corner_y);
        self.cross.reshape(cross)?;
        self.cross.show()?;
        self.tag.show()?;
        let half = cross.width as i32 / 2;
        println!("nook: overview cross at {},{}", cross.x + half, cross.y + half);
        println!("nook: overview points at {title}");
        Ok(())
    }

    pub fn current(&self) -> u8 {
        self.desktops.current
    }

    pub fn report(&self, window: &AppWindow) {
        let at = window.on_screen(window.frame_of(self.button));
        println!(
            "nook: desktops button at {},{}",
            at.x + at.width as i32 / 2,
            at.y + at.height as i32 / 2
        );
    }

    pub fn clicked(&self, connection: &Connection, id: NodeId) -> bool {
        if id != self.button {
            return false;
        }
        if let Err(e) = connection.show_desktops() {
            println!("nook: cannot show the desktops: {e:?}");
        }
        true
    }
}
