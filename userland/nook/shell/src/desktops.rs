use alloc::string::String;
use alloc::vec::Vec;

use hxdisplay::{Connection, WindowError, card_area, close_area};
use hxdraw::Rect;
use hxproto::window::{Desktops, Effects, LAYER_OVERLAY, Pointing, Size, Toplevel};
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
    pager: NodeId,
    numbers: Vec<NodeId>,
    name: NodeId,
    effects: Option<Effects>,
    pointing: Option<Pointing>,
    desktops: Desktops,
}

fn caption_area(screen: Size) -> Rect {
    let card = card_area(screen);
    let width = CAPTION_WIDTH.min(screen.width);
    Rect::new(
        (screen.width - width) as i32 / 2,
        card.y + card.height as i32 + CAPTION_GAP,
        width,
        CAPTION_HEIGHT,
    )
}

impl<'c> DesktopSwitch<'c> {
    pub fn settle(&mut self, screen: Size) -> Result<(), WindowError> {
        self.caption.reshape(caption_area(screen))
    }

    pub fn new(connection: &'c Connection) -> Result<Self, WindowError> {
        let area = caption_area(connection.screen()?);
        let mut caption = AppWindow::fixed(connection, Spec::new("overview"), area, 0)?;
        caption.set_layer(LAYER_OVERLAY)?;
        let name = caption.ui().add(ROOT, Spec::label("").class("overview-name"));
        let mut tag = AppWindow::fixed(connection, Spec::new("window-tag"), Rect::sized(1, 1), 0)?;
        tag.set_layer(LAYER_OVERLAY)?;
        let mut cross = AppWindow::fixed(connection, Spec::new("window-cross"), close_area(0, 0), 0)?;
        cross.set_layer(LAYER_OVERLAY)?;
        cross.ui().add(ROOT, Spec::label("").icon(&icons::CLOSE));
        Ok(Self {
            caption,
            tag,
            cross,
            button: NodeId::NONE,
            pager: NodeId::NONE,
            numbers: Vec::new(),
            name,
            effects: None,
            pointing: None,
            desktops: Desktops::default(),
        })
    }

    pub fn forget(&mut self) {
        (self.button, self.pager) = (NodeId::NONE, NodeId::NONE);
        self.numbers.clear();
    }

    pub fn place_overview(&mut self, ui: &mut Ui, parent: NodeId) -> NodeId {
        let spec = Spec::button("").class("desks").icon(&icons::DESKTOPS).tooltip(HINT);
        self.button = ui.add(parent, spec);
        self.button
    }

    pub fn place_pager(&mut self, ui: &mut Ui, parent: NodeId) -> NodeId {
        self.pager = ui.add(parent, Spec::new("box").row().class("pager"));
        self.pager
    }

    fn show_pager(&mut self, ui: &mut Ui, desktops: &Desktops) {
        if !ui.exists(self.pager) {
            return;
        }
        let count = usize::from(desktops.count);
        ui.set_hidden(self.pager, count < 2);
        if self.numbers.len() != count {
            ui.remove_children(self.pager);
            let number = |n: usize| Spec::button(&alloc::format!("{n}")).class("desk-number");
            self.numbers = (1..=count).map(|n| ui.add(self.pager, number(n))).collect();
        }
        for (index, &number) in self.numbers.iter().enumerate() {
            ui.set_checked(number, index == usize::from(desktops.current));
        }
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
        self.show_pager(ui, &desktops);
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
        if window.frame_of(self.button).is_empty() {
            return;
        }
        let at = window.on_screen(window.frame_of(self.button));
        println!(
            "nook: desktops button at {},{}",
            at.x + at.width as i32 / 2,
            at.y + at.height as i32 / 2
        );
    }

    pub fn clicked(&self, connection: &Connection, id: NodeId) -> bool {
        if let Some(index) = self.numbers.iter().position(|&number| number == id) {
            if let Err(e) = connection.choose_desktop(index as u8) {
                println!("nook: cannot open desktop {}: {e:?}", index + 1);
            }
            return true;
        }
        if id != self.button {
            return false;
        }
        if let Err(e) = connection.show_desktops() {
            println!("nook: cannot show the desktops: {e:?}");
        }
        true
    }
}
