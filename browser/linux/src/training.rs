use std::collections::BTreeMap;
use std::io;
use std::time::{Duration, Instant};

use hxdraw::{ImageMut, Rect};
use hxweb::Tab;
use hxweb_scene::{Bitmap, Offsets, Painter, Sketch, View};
use hxweb_wire::{Command, Reply, Report, Response};

use crate::roles::faces;

const PAGE: &str = include_str!("training.html");
const ADDRESS: &str = "https://training.invalid/";
const DONE: &str = "trained";
const LIMIT: Duration = Duration::from_secs(60);
const SIZE: (u32, u32) = (1280, 800);
const SCROLL_STEP: i32 = 200;

fn answer(id: u32) -> Reply {
    Reply {
        id,
        outcome: Ok(Response {
            status: 200,
            url: ADDRESS.into(),
            headers: Vec::new(),
            cookies: None,
            body: PAGE.into(),
        }),
    }
}

pub fn run() -> io::Result<()> {
    let faces = faces().ok_or(io::ErrorKind::InvalidData)?;
    let mut tab = Tab::new(faces, Instant::now());
    tab.command(Command::Open {
        url: ADDRESS.into(),
        fresh: false,
    });
    let mut pixels = vec![0u32; (SIZE.0 * SIZE.1) as usize];
    let mut pictures = BTreeMap::new();
    let mut sketches: BTreeMap<_, Sketch> = BTreeMap::new();
    let mut scroll = 0;
    let started = Instant::now();
    while started.elapsed() < LIMIT {
        for request in tab.take_requests() {
            tab.reply(answer(request.id));
        }
        tab.advance(Instant::now());
        for report in tab.take_reports() {
            match report {
                Report::Title(title) if title == DONE => return Ok(()),
                Report::Bitmap {
                    image,
                    width,
                    height,
                    opaque,
                    pixels,
                } => {
                    let bitmap = Bitmap {
                        width,
                        height,
                        opaque,
                        pixels,
                    };
                    pictures.insert(image, bitmap);
                }
                Report::Drawn(drawn) => {
                    let fresh = || Sketch::new(drawn.ascent, drawn.descent);
                    let sketch = sketches.entry(drawn.face).or_insert_with(fresh);
                    sketch.glyphs.extend(drawn.glyphs);
                }
                Report::Scene(scene) => {
                    let mut target = ImageMut::new(&mut pixels, SIZE.0, SIZE.1, SIZE.0 as usize)
                        .map_err(|_| io::ErrorKind::InvalidData)?;
                    let painter = Painter {
                        faces,
                        pictures: &pictures,
                        offsets: &Offsets::new(),
                        sketches: &sketches,
                    };
                    let view = View {
                        area: Rect::new(0, 0, SIZE.0, SIZE.1),
                        scroll,
                    };
                    painter.paint(&mut target, &scene, view);
                    scroll = (scroll + SCROLL_STEP) % (scene.height as i32).max(1);
                }
                _ => {}
            }
        }
        std::thread::sleep(Duration::from_millis(1));
    }
    Err(io::ErrorKind::TimedOut.into())
}
