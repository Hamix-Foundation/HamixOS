use hxweb_wire::{Destination, Notice, Order, Report, Request, Response, UNKNOWN_LENGTH};

use crate::atom::QuickMap;
use crate::dom::{NodeId, ROOT};
use crate::layout::Bounds;
use crate::page::{Page, Wanted, next_number};
use crate::tab::{Tab, Work};

const PIECE: u64 = 2 << 20;
const MAX_REELS: usize = 16;
pub const BAR_HEIGHT: f32 = 36.0;
pub const BAR_EDGE: f32 = 40.0;

#[derive(Clone, Copy, Debug, Default)]
pub struct Reel {
    pub film: u32,
    pub size: Option<(f32, f32)>,
    pub time: f64,
    pub length: f64,
    pub is_playing: bool,
    pub has_started: bool,
}

#[derive(Default)]
pub struct Reels {
    pub by_node: QuickMap<NodeId, Reel>,
    addresses: QuickMap<u32, String>,
    rooms: QuickMap<u32, (u32, u32)>,
    pub orders: Vec<Order>,
    seen: u64,
}

impl Reels {
    pub fn set_room(&mut self, film: u32, room: (u32, u32)) {
        if self.rooms.insert(film, room) != Some(room) {
            self.orders.push(Order::Fit {
                film,
                width: room.0,
                height: room.1,
            });
        }
    }

    pub fn hide(&mut self) {
        let hidden = self.rooms.drain().map(|(film, _)| Order::Fit {
            film,
            width: 0,
            height: 0,
        });
        self.orders.extend(hidden);
    }

    pub fn close_all(&mut self) {
        let films = self.by_node.drain().map(|(_, r)| Order::Close { film: r.film });
        self.orders.extend(films);
    }
}

fn total_of(response: &Response) -> Option<(u64, u64)> {
    if response.status != 206 {
        return Some((0, response.body.len() as u64));
    }
    let range = response.header("content-range")?.trim().strip_prefix("bytes")?;
    let (span, total) = range.trim().split_once('/')?;
    let start = span.split('-').next()?.trim().parse().ok()?;
    Some((start, total.trim().parse().ok()?))
}

impl Page {
    pub fn open_film(&mut self, node: NodeId, address: Option<String>) -> Option<u32> {
        self.close_film(node);
        if self.resources.reels.by_node.len() >= MAX_REELS {
            return None;
        }
        let film = next_number();
        let is_live = address.is_none();
        let reels = &mut self.resources.reels;
        reels.addresses.extend(address.map(|a| (film, a)));
        reels.by_node.insert(
            node,
            Reel {
                film,
                ..Reel::default()
            },
        );
        reels.orders.push(Order::Open { film, is_live });
        Some(film)
    }

    pub fn close_film(&mut self, node: NodeId) {
        let reels = &mut self.resources.reels;
        if let Some(reel) = reels.by_node.remove(&node) {
            reels.addresses.remove(&reel.film);
            reels.rooms.remove(&reel.film);
            reels.orders.push(Order::Close { film: reel.film });
        }
    }

    pub fn has_film(&self, film: u32) -> bool {
        self.resources.reels.by_node.values().any(|r| r.film == film)
    }

    pub fn sync_films(&mut self) {
        if self.web.is_none() || self.resources.reels.seen == self.document.version {
            return;
        }
        self.resources.reels.seen = self.document.version;
        let is_film = |n: &NodeId| self.document.is(*n, "video") || self.document.is(*n, "audio");
        if self.document.composed_descendants(ROOT).iter().any(is_film) {
            self.call_hook("films", &[]);
        }
    }

    fn ask_film(&mut self, film: u32, offset: u64) {
        let Some(address) = self.resources.reels.addresses.get(&film).cloned() else {
            return;
        };
        let id = next_number();
        let mut request = Request::get(id, Destination::Media, address, Some(self.url.to_string()));
        let last = offset + PIECE - 1;
        request.headers.push(("Range".into(), format!("bytes={offset}-{last}")));
        self.expect(id, Wanted::Film(film));
        self.queue_request(request);
    }

    pub fn film_arrived(&mut self, film: u32, response: Option<Response>) {
        if !self.has_film(film) {
            return;
        }
        let order = match response.and_then(|r| Some((total_of(&r)?, r))) {
            Some(((offset, total), response)) if total > 0 => Order::Fill {
                film,
                offset,
                total,
                bytes: response.body,
            },
            _ => {
                self.call_hook("film", &[f64::from(film).into(), "failed".into()]);
                Order::Refuse { film }
            }
        };
        self.resources.reels.orders.push(order);
    }

    pub fn notice_film(&mut self, notice: Notice) -> Work {
        let seconds = |ms: u32| f64::from(ms) / 1000.0;
        match notice {
            Notice::Want { film, offset } => {
                self.ask_film(film, offset);
                Work::Nothing
            }
            Notice::Known {
                film,
                length,
                width,
                height,
                has_sound,
            } => {
                let length = if length == UNKNOWN_LENGTH {
                    f64::INFINITY
                } else {
                    seconds(length)
                };
                let mut is_resized = false;
                if let Some(reel) = self.resources.reels.of(film) {
                    reel.length = length;
                    if width > 0 && height > 0 {
                        let size = Some((width as f32, height as f32));
                        is_resized = reel.size != size;
                        reel.size = size;
                    }
                }
                let known = [f64::from(film), length, f64::from(width), f64::from(height)];
                let [film, length, width, height] = known.map(Into::into);
                self.call_hook("film", &[film, "known".into(), length, width, height, has_sound.into()]);
                if is_resized { Work::Layout } else { Work::Nothing }
            }
            Notice::Loaded { film, part, spans } => {
                let spans: Vec<String> = spans
                    .into_iter()
                    .map(|(from, to)| format!("{},{}", seconds(from), seconds(to)))
                    .collect();
                let (film, part) = (f64::from(film), f64::from(part));
                self.call_hook(
                    "film",
                    &[film.into(), "loaded".into(), part.into(), spans.join(" ").into()],
                );
                Work::Nothing
            }
            Notice::At { film, time, pace } => {
                let time = seconds(time);
                if let Some(reel) = self.resources.reels.of(film) {
                    reel.time = time;
                    reel.is_playing = pace == hxweb_wire::Pace::Playing;
                    reel.has_started |= reel.is_playing;
                }
                let pace = f64::from(pace as u8);
                self.call_hook("film", &[f64::from(film).into(), "at".into(), time.into(), pace.into()]);
                match self.has_bars() {
                    true => Work::Paint,
                    false => Work::Nothing,
                }
            }
            Notice::Failed { film } => {
                self.call_hook("film", &[f64::from(film).into(), "failed".into()]);
                Work::Nothing
            }
            Notice::Able { .. } | Notice::Painter { .. } | Notice::Painted { .. } | Notice::Frame { .. } => {
                Work::Nothing
            }
        }
    }

    pub fn press_bar(&mut self, node: NodeId, along: f64) {
        self.fire(Some(node), "\0press", &[("detail", along.into())]);
    }

    fn has_bars(&self) -> bool {
        let mut nodes = self.resources.reels.by_node.keys();
        nodes.any(|n| self.document.attribute(*n, "controls").is_some())
    }
}

impl Reels {
    fn of(&mut self, film: u32) -> Option<&mut Reel> {
        self.by_node.values_mut().find(|r| r.film == film)
    }
}

impl Tab {
    pub(crate) fn notice(&mut self, notice: Notice) {
        if let Notice::Able { hard } = notice {
            self.home.able.set(Some(hard));
            return;
        }
        if let Notice::Painter { works } = notice {
            self.home.paints.set(works);
            return self.forget_waiting();
        }
        if let Notice::Painted { film } = notice {
            let surfaces = self.page.as_mut().map(|p| &mut p.resources.surfaces);
            return match surfaces.is_some_and(|s| s.painted(film)) {
                true => self.send_orders(),
                false => self.notice_in_embeds(&notice),
            };
        }
        let (Notice::Want { film, .. }
        | Notice::Known { film, .. }
        | Notice::Loaded { film, .. }
        | Notice::At { film, .. }
        | Notice::Failed { film }) = notice
        else {
            return;
        };
        match self.page.as_mut().filter(|p| p.has_film(film)) {
            Some(page) => {
                let work = page.notice_film(notice);
                self.need(work, std::time::Instant::now());
                self.absorb();
            }
            None => self.notice_in_embeds(&notice),
        }
    }

    fn forget_waiting(&mut self) {
        if let Some(page) = &mut self.page {
            page.resources.surfaces.forget_waiting();
        }
        self.embeds.iter_mut().for_each(|e| e.tab.forget_waiting());
    }

    pub(crate) fn set_visible(&mut self, is_visible: bool) {
        self.home.is_hidden.set(!is_visible);
        self.show_or_hide();
    }

    fn show_or_hide(&mut self) {
        let is_hidden = self.home.is_hidden.get();
        if let Some(page) = &mut self.page {
            match is_hidden {
                true => page.resources.reels.hide(),
                false => self.need(Work::Paint, std::time::Instant::now()),
            }
        }
        self.fire(Some(ROOT), "visibilitychange", &[("bubbles", true.into())]);
        for index in 0..self.embeds.len() {
            self.embeds[index].tab.show_or_hide();
            self.gather(index);
        }
    }

    pub(crate) fn send_orders(&mut self) {
        let mut is_new = false;
        if let Some(page) = &mut self.page {
            let orders = std::mem::take(&mut page.resources.reels.orders);
            self.reports.extend(orders.into_iter().map(Report::Film));
            is_new = std::mem::take(&mut page.resources.surfaces.is_new);
            self.reports.extend(page.show_surfaces());
        }
        if is_new {
            self.need(Work::Layout, std::time::Instant::now());
        }
    }

    pub(crate) fn press_film(&mut self, node: NodeId) {
        let Some(page) = &self.page else {
            return;
        };
        let place = self.pointer.and_then(|p| self.find(p));
        let (Some((_, x, y)), Some(area)) = (place, page.content_box(node)) else {
            return;
        };
        let along = (x - area.x - BAR_EDGE) / (area.width - 2.0 * BAR_EDGE).max(1.0);
        let is_seek = y > area.y + area.height - BAR_HEIGHT && (0.0..=1.0).contains(&along);
        let along = if is_seek { f64::from(along) } else { -1.0 };
        if let Some(page) = &mut self.page {
            page.press_bar(node, along);
        }
        self.absorb();
    }
}

pub fn bar_of(area: &Bounds) -> Bounds {
    Bounds {
        x: area.x,
        y: area.y + (area.height - BAR_HEIGHT).max(0.0),
        width: area.width,
        height: BAR_HEIGHT.min(area.height),
    }
}
