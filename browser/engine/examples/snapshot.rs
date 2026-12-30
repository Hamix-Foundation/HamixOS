use std::fs::File;
use std::io::Write;
use std::process::ExitCode;
use std::sync::{Mutex, mpsc};
use std::time::{Duration, Instant};

use hxdraw::{ImageMut, Rect};
use hxweb::{STACK_SIZE, Tab};
use hxweb_net::Fetcher;
use hxweb_scene::{Bitmap, Layers, Offsets, Painter, Picture, Sketch, Sketches, Typefaces, View};
use hxweb_tls::TrustStore;
use hxweb_wire::{Command, Destination, Reply, Report, Request, Response};

const NOTO: &str = concat!(env!("CARGO_MANIFEST_DIR"), "/../../userland/font/fonts/noto/");
const WORKERS: usize = 8;
const LONGEST: Duration = Duration::from_secs(32);
const REPEATS: usize = 10;
const CALM: Duration = Duration::from_millis(1700);
const TICK: Duration = Duration::from_millis(20);
const SLOW: Duration = Duration::from_millis(40);

fn font(name: &str) -> Option<&'static [u8]> {
    std::fs::read(format!("{NOTO}{name}.ttf")).ok().map(|b| &*b.leak())
}

fn with_probe(mut reply: Reply, probe: &str) -> Reply {
    if let Ok(response) = &mut reply.outcome {
        if let Some(path) = std::env::var_os("SNAPSHOT_PAGE") {
            let _ = std::fs::write(path, &response.body);
        }
        let is_policy = |name: &str| name.eq_ignore_ascii_case("content-security-policy");
        response.headers.retain(|(name, _)| !is_policy(name));
        let open = String::from_utf8_lossy(&response.body).replace("http-equiv=\"content-security-policy\"", "");
        response.body = open.into_bytes();
        let after_doctype = response.body.iter().position(|b| *b == b'>').map_or(0, |at| at + 1);
        let script = format!("<script>{probe}</script>");
        response.body.splice(after_doctype..after_doctype, script.into_bytes());
    }
    reply
}

fn run(url: &str, roots: &str, out: &str, size: (u32, u32), scroll: i32, probe: Option<&str>) -> Option<()> {
    let faces = Typefaces::parse(
        font("NotoSans-Regular")?,
        font("NotoSans-Bold")?,
        font("NotoSansMono-Regular")?,
    )?;
    let faces: &'static Typefaces<'static> = Box::leak(Box::new(faces));
    let pem = std::fs::read_to_string(roots).ok()?;
    let fetcher = Fetcher::new(TrustStore::from_pem(&pem), Box::new(File::open("/dev/urandom").ok()?));
    let fetcher = &fetcher;
    let (address, file) = match url.starts_with('/') {
        true => ("https://example.com/", Some(std::fs::read(url).ok()?)),
        false => (url, None),
    };
    let mut pictures = Picture::new();
    let mut sketches = Sketches::new();
    let mut scene = None;
    let started = Instant::now();
    let mut tab = Tab::new(faces, started);
    tab.command(Command::Resize {
        width: size.0,
        height: size.1,
        dark: false,
    });
    tab.command(Command::Open {
        url: address.into(),
        fresh: false,
    });
    let (sender, replies) = mpsc::channel::<Reply>();
    let (jobs, queue) = mpsc::channel::<Request>();
    let queue = Mutex::new(queue);
    std::thread::scope(|scope| {
        for _ in 0..WORKERS {
            let (sender, queue) = (sender.clone(), &queue);
            scope.spawn(move || {
                loop {
                    let Ok(job) = queue.lock().map(|q| q.recv()) else {
                        return;
                    };
                    let Ok(request) = job else {
                        return;
                    };
                    let reply = fetcher.fetch(&request);
                    let _ = sender.send(reply);
                }
            });
        }
        let mut waiting = 0;
        let mut documents = Vec::new();
        let mut calm = Instant::now();
        let mut is_scrolled = scroll == 0;
        while started.elapsed() < LONGEST && (waiting > 0 || calm.elapsed() < CALM) {
            for request in tab.take_requests() {
                if request.destination == Destination::Document {
                    documents.push(request.id);
                }
                calm = Instant::now();
                match file.clone().filter(|_| request.destination == Destination::Document) {
                    Some(body) => {
                        let response = Response {
                            status: 200,
                            url: address.into(),
                            headers: Vec::new(),
                            cookies: None,
                            body,
                        };
                        let reply = Reply {
                            id: request.id,
                            outcome: Ok(response),
                        };
                        tab.reply(probe.map_or_else(|| reply.clone(), |p| with_probe(reply.clone(), p)));
                    }
                    None => {
                        waiting += 1;
                        if matches!(request.destination, Destination::Script | Destination::Data) {
                            eprintln!("{:?} {} {}", request.destination, request.method, request.url);
                            if std::env::var_os("SNAPSHOT_BODIES").is_some() && !request.body.is_empty() {
                                eprintln!("  body {}", String::from_utf8_lossy(&request.body));
                            }
                        }
                        let _ = jobs.send(request);
                    }
                }
            }
            for report in tab.take_reports() {
                match report {
                    Report::Scene(shown) => scene = Some(shown),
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
                        sketches
                            .entry(drawn.face)
                            .or_insert_with(fresh)
                            .glyphs
                            .extend(drawn.glyphs);
                    }
                    Report::Log(text) => eprintln!("page: {text}"),
                    Report::Committed { url, .. } => eprintln!("{:?} at {url}", started.elapsed()),
                    Report::Title(title) => eprintln!("title {title}"),
                    Report::Finished => eprintln!("{:?} finished", started.elapsed()),
                    _ => {}
                }
            }
            if !is_scrolled && calm.elapsed() > CALM / 2 {
                is_scrolled = true;
                calm = Instant::now();
                eprintln!("{:?} scrolled", started.elapsed());
                tab.command(Command::Scrolled {
                    top: scroll,
                    offsets: Vec::new(),
                });
            }
            let wait = tab
                .deadline()
                .map_or(TICK, |d| d.saturating_duration_since(Instant::now()).min(TICK));
            if let Ok(reply) = replies.recv_timeout(wait) {
                waiting -= 1;
                calm = Instant::now();
                if let Err((failure, detail)) = &reply.outcome {
                    eprintln!("{failure:?} {detail}");
                }
                let probe = probe.filter(|_| documents.contains(&reply.id));
                tab.reply(match probe {
                    Some(probe) => with_probe(reply, probe),
                    None => reply,
                });
            }
            let turn = Instant::now();
            tab.advance(turn);
            if turn.elapsed() > SLOW {
                calm = Instant::now();
                eprintln!("{:?} a turn of {:?}", started.elapsed(), turn.elapsed());
            }
        }
        drop(jobs);
    });
    let scene = scene?;
    let started = Instant::now();
    let mut pixels = vec![0u32; (size.0 * size.1) as usize];
    let mut target = ImageMut::new(&mut pixels, size.0, size.1, size.0 as usize).ok()?;
    let painter = Painter {
        faces,
        pictures: &pictures,
        offsets: &Offsets::new(),
        sketches: &sketches,
    };
    let view = View {
        area: Rect::new(0, 0, size.0, size.1),
        scroll,
    };
    let mut layers = Layers::default();
    painter.paint_keeping(&mut target, &scene, view, &mut layers);
    let first = started.elapsed();
    let mut again = || {
        let started = Instant::now();
        painter.paint_keeping(&mut target, &scene, view, &mut layers);
        started.elapsed()
    };
    let again = (0..REPEATS).map(|_| again()).min().unwrap_or_default();
    eprintln!(
        "paint {first:?}, again {again:?}, {} items, page {}x{}",
        scene.items.len(),
        scene.width,
        scene.height
    );
    let mut file = File::create(out).ok()?;
    write!(file, "P6\n{} {}\n255\n", size.0, size.1).ok()?;
    let rgb: Vec<u8> = pixels
        .iter()
        .flat_map(|p| [(p >> 16) as u8, (p >> 8) as u8, *p as u8])
        .collect();
    file.write_all(&rgb).ok()
}

fn main() -> ExitCode {
    let args: Vec<String> = std::env::args().skip(1).collect();
    if std::env::var_os("HXWEB_NO_JIT").is_none() {
        let _ = hxweb_jit::start_here();
    }
    let number = |i: usize, default: u32| args.get(i).and_then(|a| a.parse().ok()).unwrap_or(default);
    let [url, roots, out, ..] = args.as_slice() else {
        eprintln!("usage: snapshot <url> <roots.pem> <out.ppm> [width] [height] [scroll] [probe.js]");
        return ExitCode::FAILURE;
    };
    let size = (number(3, 1280), number(4, 900));
    let scroll = number(5, 0) as i32;
    let probe = args.get(6).and_then(|p| std::fs::read_to_string(p).ok());
    let done = std::thread::scope(|scope| {
        let engine = std::thread::Builder::new().stack_size(STACK_SIZE);
        let engine = engine.spawn_scoped(scope, || run(url, roots, out, size, scroll, probe.as_deref()));
        engine.ok().and_then(|e| e.join().ok()).flatten()
    });
    match done {
        Some(()) => ExitCode::SUCCESS,
        None => ExitCode::FAILURE,
    }
}
