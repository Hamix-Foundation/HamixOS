use std::io::{Read, Write};
use std::net::{TcpListener, TcpStream};
use std::sync::{Arc, Mutex, PoisonError};

const PAGE: &str = "<!DOCTYPE html><html><head><title>Test site</title><link rel=stylesheet href=/style.css></head>\
    <body><h1>HamixOS</h1><form action=/found><input name=q autofocus><button>Find</button></form>\
    <p><img id=picture width=64 height=64></p><script src=/script.js></script></body></html>";
const SCRIPT: &str =
    "fetch('/data.json').then((r) => r.json()).then((d) => (document.getElementById('picture').src = d.picture));";
const DATA: &str = "{\"picture\": \"/picture.svg\"}";
pub const PAGE_COLOR: (u8, u8, u8) = (0x20, 0x40, 0x60);
const STYLE: &str = "body { margin: 0; background: #204060; color: #fff } h1 { margin: 0; padding: 8px }";
const FOUND: &str = "<!DOCTYPE html><title>Found</title><body style='background:#206040'><p>Found it";
const PICTURE: &str =
    "<svg xmlns='http://www.w3.org/2000/svg' width='8' height='8'><path fill='#f08020' d='M0 0h8v8H0z'/></svg>";
pub const PICTURE_COLOR: (u8, u8, u8) = (0xf0, 0x80, 0x20);
const FILM_PAGE: &str = "<!DOCTYPE html><title>Film</title><video src=/film.webm autoplay muted></video>\
    <script>const film = document.querySelector('video');\
    film.ontimeupdate = () => { if (film.currentTime > 1) { film.ontimeupdate = null; fetch('/played'); } };</script>";
const FILM: &[u8] = include_bytes!("data/film.webm");
const MAX_HEAD: usize = 8192;

#[derive(Clone, Default)]
pub struct Visits(Arc<Mutex<Vec<String>>>);

impl Visits {
    pub fn contains(&self, target: &str) -> bool {
        let visits = self.0.lock().unwrap_or_else(PoisonError::into_inner);
        visits.iter().any(|v| v == target)
    }

    fn add(&self, target: &str) {
        self.0
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .push(target.into());
    }
}

fn serve(stream: &mut TcpStream, visits: &Visits) {
    let mut head = Vec::new();
    let mut byte = [0u8; 1];
    while !head.ends_with(b"\r\n\r\n") && head.len() < MAX_HEAD && stream.read(&mut byte).is_ok_and(|n| n == 1) {
        head.push(byte[0]);
    }
    let text = String::from_utf8_lossy(&head);
    let Some(target) = text.split(' ').nth(1) else {
        return;
    };
    visits.add(target);
    let (status, kind, body) = match target.split('?').next() {
        Some("/") => ("200 OK", "text/html", PAGE.into()),
        Some("/style.css") => ("200 OK", "text/css", STYLE.into()),
        Some("/script.js") => ("200 OK", "text/javascript", SCRIPT.into()),
        Some("/data.json") => ("200 OK", "application/json", DATA.into()),
        Some("/found") => ("200 OK", "text/html", FOUND.into()),
        Some("/picture.svg") => ("200 OK", "image/svg+xml", PICTURE.into()),
        Some("/film") => ("200 OK", "text/html", FILM_PAGE.into()),
        Some("/film.webm") => ("200 OK", "video/webm", FILM.into()),
        Some("/played") => ("200 OK", "text/plain", Vec::new()),
        _ => ("404 Not Found", "text/plain", Vec::new()),
    };
    let reply = format!(
        "HTTP/1.1 {status}\r\nContent-Type: {kind}\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
        body.len()
    );
    let _ = stream
        .write_all(reply.as_bytes())
        .and_then(|()| stream.write_all(&body));
}

pub fn start() -> Result<(u16, Visits), String> {
    let failed = |e| format!("test site: {e}");
    let listener = TcpListener::bind("127.0.0.1:0").map_err(failed)?;
    let port = listener.local_addr().map_err(failed)?.port();
    let visits = Visits::default();
    let seen = visits.clone();
    std::thread::spawn(move || {
        for mut stream in listener.incoming().flatten() {
            let seen = seen.clone();
            std::thread::spawn(move || serve(&mut stream, &seen));
        }
    });
    Ok((port, visits))
}
