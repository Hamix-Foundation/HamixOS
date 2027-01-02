use hxdisplay::{Connection, WindowError};
use hxdraw::Rect;
use hxproto::window::LAYER_OVERLAY;
use hxrt::println;
use nook_ui::app::AppWindow;
use nook_ui::icons::Icon;
use nook_ui::{NodeId, ROOT, Spec, icons};

const WIDTH: u32 = 260;
const HEIGHT: u32 = 52;
const ABOVE_PANEL: i32 = 56;
const SHOWN_NS: u64 = 1_500_000_000;
const PERCENT: u32 = 100;

pub struct Gauge<'c> {
    pub window: AppWindow<'c>,
    icon: NodeId,
    bar: NodeId,
    value: NodeId,
    hides_at: Option<u64>,
}

impl<'c> Gauge<'c> {
    fn area(usable: Rect, margin: u32) -> Rect {
        let (width, height) = (WIDTH + 2 * margin, HEIGHT + 2 * margin);
        let x = usable.x + (usable.width as i32 - width as i32) / 2;
        let y = usable.y + usable.height as i32 - height as i32 - ABOVE_PANEL;
        Rect::new(x, y, width, height)
    }

    pub fn settle(&mut self, usable: Rect, margin: u32) -> Result<(), WindowError> {
        self.window.reshape(Self::area(usable, margin))
    }

    pub fn new(connection: &'c Connection, usable: Rect, margin: u32) -> Result<Self, WindowError> {
        let area = Self::area(usable, margin);
        let root = Spec::new("menu").class("popover").class("gauge").row();
        let mut window = AppWindow::fixed(connection, root, area, margin)?;
        window.set_layer(LAYER_OVERLAY)?;
        let ui = window.ui();
        let icon = ui.add(ROOT, Spec::image(&icons::VOLUME));
        let middle = ui.add(ROOT, Spec::new("box").grow(1));
        ui.add(middle, Spec::new("box").grow(1));
        let bar = ui.add_progress(middle, 0, PERCENT);
        ui.add(middle, Spec::new("box").grow(1));
        let value = ui.add(ROOT, Spec::label("").class("value"));
        Ok(Self {
            window,
            icon,
            bar,
            value,
            hides_at: None,
        })
    }

    pub fn show(&mut self, icon: &Icon, percent: u32) -> Result<(), WindowError> {
        let ui = self.window.ui();
        ui.set_icon(self.icon, icon);
        ui.set_level(self.bar, percent.min(PERCENT));
        ui.set_text(self.value, &alloc::format!("{percent}%"));
        println!("nook: gauge {} {percent}%", icon.name);
        self.hides_at = Some(hxrt::time::monotonic_ns() + SHOWN_NS);
        self.window.wake_after(SHOWN_NS);
        match self.window.is_visible() {
            true => self.window.redraw_if_dirty(),
            false => self.window.show(),
        }
    }

    pub fn tick(&mut self) -> Result<(), WindowError> {
        let now = hxrt::time::monotonic_ns();
        if self.hides_at.take_if(|at| now >= *at).is_some() {
            return self.window.hide();
        }
        Ok(())
    }
}
