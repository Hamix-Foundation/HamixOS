use std::io::{Read, Write};
use std::os::unix::net::UnixStream;
use std::path::{Path, PathBuf};
use std::process::Stdio;
use std::time::{Duration, Instant};

use microhx_boot::panic_screen::{self as layout, Colour, Geometry};
use microhx_boot::{font, logo, splash};

use crate::{Boot, Options, build, qemu_command};

const PANIC_MARKER: &str = "*** microhx panic";
const REASON: &str = "requested by panic_test on the command line";
const BOOT_BUDGET: Duration = Duration::from_secs(180);
const SETTLE: Duration = Duration::from_millis(1500);
const SNAPSHOTS: usize = 10;
const LOG_MARKER: &str = "microhx panic at";
const BOOT_SCREEN_MARKER: &str = "hxtime: ";
const BOOT_SCREEN_LINES: [&str; 3] = ["boot protocol: ", "kernel address space active", BOOT_SCREEN_MARKER];
const BOOT_BACKGROUND: Colour = Colour(0, 0, 0);
pub const BOOT_SCREEN_CMDLINE: &str =
    "hxroot.start=bin/hxdev!/svc/platform>/svc/dev/clock,bin/hxtime</svc/dev/clock>/svc/time";
const SPLASH_MIXED: &str = "splash=mixed";

pub struct Image {
    width: usize,
    height: usize,
    rgb: Vec<u8>,
}

impl Image {
    pub fn parse(bytes: &[u8]) -> Result<Image, String> {
        let mut fields = Vec::new();
        let mut at = 0;
        while fields.len() < 4 {
            while at < bytes.len() && bytes[at].is_ascii_whitespace() {
                at += 1;
            }
            let start = at;
            while at < bytes.len() && !bytes[at].is_ascii_whitespace() {
                at += 1;
            }
            if start == at {
                return Err("screendump: truncated ppm header".into());
            }
            fields.push(String::from_utf8_lossy(&bytes[start..at]).into_owned());
        }
        let number = |i: usize| fields[i].parse::<usize>().map_err(|e| format!("screendump: {e}"));
        if fields[0] != "P6" || number(3)? != 255 {
            return Err(format!("screendump: unsupported ppm {} {}", fields[0], fields[3]));
        }
        let (width, height) = (number(1)?, number(2)?);
        let rgb = bytes
            .get(at + 1..at + 1 + width * height * 3)
            .ok_or("screendump: truncated pixels")?;
        Ok(Image {
            width,
            height,
            rgb: rgb.to_vec(),
        })
    }

    pub fn width(&self) -> usize {
        self.width
    }

    pub fn height(&self) -> usize {
        self.height
    }

    pub fn at(&self, x: usize, y: usize) -> Colour {
        let i = (y * self.width + x) * 3;
        Colour(self.rgb[i], self.rgb[i + 1], self.rgb[i + 2])
    }
}

pub struct Cell {
    pub c: char,
    pub colour: Option<Colour>,
}

fn read_cell(img: &Image, g: &Geometry, background: Colour, column: usize, row: usize) -> Cell {
    let (left, top) = g.origin(column, row);
    let mut colour = None;
    let mut bits = [0u8; font::HEIGHT];
    for (r, line) in bits.iter_mut().enumerate() {
        for col in 0..font::WIDTH {
            let x = left + col * g.scale + g.scale / 2;
            let y = top + r * g.scale_y + g.scale_y / 2;
            let p = img.at(x, y);
            if p != background {
                *line |= 1 << col;
                colour = Some(p);
            }
        }
    }
    let c = font::printable()
        .find(|&c| *font::glyph(c) == bits)
        .map_or('\u{fffd}', char::from);
    Cell { c, colour }
}

pub fn read_screen(img: &Image, background: Colour) -> (Geometry, Vec<Vec<Cell>>) {
    let g = Geometry::new(img.width, img.height);
    let rows = (0..g.rows)
        .map(|r| (0..g.columns).map(|c| read_cell(img, &g, background, c, r)).collect())
        .collect();
    (g, rows)
}

pub fn text(row: &[Cell]) -> String {
    row.iter().map(|c| c.c).collect::<String>().trim().to_string()
}

fn colour_of(row: &[Cell]) -> Option<Colour> {
    row.iter().find_map(|c| c.colour)
}

fn expect_line(rows: &[Vec<Cell>], row: usize, want: &[u8], colour: Colour, what: &str) -> Result<(), String> {
    let got = text(&rows[row]);
    let want = String::from_utf8_lossy(want);
    if got != want {
        return Err(format!("{what}: row {row} reads {got:?}, expected {want:?}"));
    }
    match colour_of(&rows[row]) {
        Some(c) if c == colour => Ok(()),
        other => Err(format!("{what}: drawn in {other:?}, expected {colour:?}")),
    }
}

pub fn verify(img: &Image) -> Result<(), String> {
    if img.at(0, 0) != layout::BACKGROUND {
        return Err(format!(
            "background is {:?}, expected {:?}: pixel format mixed up",
            img.at(0, 0),
            layout::BACKGROUND
        ));
    }
    let (g, rows) = read_screen(img, layout::BACKGROUND);
    if !g.fits() {
        return Err(format!(
            "screen {}x{} too small for the panic screen",
            img.width, img.height
        ));
    }
    println!(
        "panic screen {}x{} as {}x{} cells:",
        img.width, img.height, g.columns, g.rows
    );
    for row in &rows {
        println!("  |{}|", row.iter().map(|c| c.c).collect::<String>());
    }
    expect_line(&rows, layout::TITLE_ROW, layout::TITLE_TEXT, layout::TITLE, "title")?;
    expect_line(&rows, layout::TITLE_ROW + 1, layout::RULE, layout::TEXT, "rule")?;
    let log_title = String::from_utf8_lossy(layout::LOG_TITLE);
    let log_row = (layout::REASON_ROW..g.rows)
        .find(|&r| text(&rows[r]) == log_title)
        .ok_or("no kernel log section")?;
    let reason: Vec<String> = (layout::REASON_ROW..log_row).map(|r| text(&rows[r])).collect();
    let reason = reason.join(" ");
    if !reason.starts_with("panicked at") || !reason.contains(REASON) {
        return Err(format!("panic reason reads {reason:?}"));
    }
    let log: Vec<String> = (log_row + 1..g.rows - layout::FOOTER_ROWS)
        .map(|r| text(&rows[r]))
        .collect();
    if !log.iter().any(|l| l.contains(LOG_MARKER)) {
        return Err("the kernel log tail does not end with the panic".into());
    }
    expect_line(
        &rows,
        g.rows - layout::PHOTO_FROM_BOTTOM,
        layout::PHOTO,
        layout::TITLE,
        "photo hint",
    )?;
    expect_line(
        &rows,
        g.rows - layout::HALTED_FROM_BOTTOM,
        layout::HALTED,
        layout::FOOTER,
        "halt line",
    )
}

fn screendump(socket: &Path, out: &Path) -> Result<Vec<u8>, String> {
    let _ = std::fs::remove_file(out);
    let mut s = UnixStream::connect(socket).map_err(|e| format!("qemu monitor: {e}"))?;
    s.set_read_timeout(Some(Duration::from_millis(200))).ok();
    s.write_all(format!("screendump {}\n", out.display()).as_bytes())
        .map_err(|e| format!("qemu monitor: {e}"))?;
    let deadline = Instant::now() + Duration::from_secs(10);
    let mut reply = Vec::new();
    while Instant::now() < deadline {
        let mut buf = [0u8; 1024];
        if let Ok(n) = s.read(&mut buf) {
            reply.extend_from_slice(&buf[..n]);
        }
        if reply.windows(6).filter(|w| w == b"(qemu)").count() >= 2 && out.exists() {
            return std::fs::read(out).map_err(|e| format!("{}: {e}", out.display()));
        }
    }
    Err("qemu monitor did not finish the screendump".into())
}

fn stable_dump(socket: &Path, out: &Path) -> Result<Vec<u8>, String> {
    let mut last = screendump(socket, out)?;
    for _ in 0..SNAPSHOTS {
        std::thread::sleep(SETTLE);
        let next = screendump(socket, out)?;
        if next == last {
            return Ok(next);
        }
        last = next;
    }
    Err("the screen kept changing after the panic".into())
}

fn dump_after(opts: &Options, scratch: &Path, name: &str, marker: &str) -> Result<Image, String> {
    if opts.boot != Boot::Hxboot {
        return Err(format!("{name} needs --boot hxboot for a framebuffer"));
    }
    let images = build(opts, true)?;
    std::fs::create_dir_all(scratch).map_err(|e| format!("{}: {e}", scratch.display()))?;
    let socket = scratch.join(format!("monitor-{}.sock", opts.arch.name()));
    let dump = scratch.join(format!("{name}-{}.ppm", opts.arch.name()));
    let _ = std::fs::remove_file(&socket);
    let mut monitor = std::ffi::OsString::from("unix:");
    monitor.push(&socket);
    monitor.push(",server=on,wait=off");
    let mut child = qemu_command(opts, &images)?
        .arg("-monitor")
        .arg(monitor)
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::inherit())
        .spawn()
        .map_err(|e| format!("qemu: {e}"))?;
    let mut stdout = child.stdout.take().ok_or("qemu: no stdout")?;
    let (tx, rx) = std::sync::mpsc::channel();
    std::thread::spawn(move || {
        let mut buf = [0u8; 4096];
        while let Ok(n) = stdout.read(&mut buf) {
            if n == 0 || tx.send(buf[..n].to_vec()).is_err() {
                break;
            }
        }
    });
    let deadline = Instant::now() + BOOT_BUDGET;
    let mut log = String::new();
    let result = loop {
        match rx.recv_timeout(Duration::from_millis(100)) {
            Ok(chunk) => {
                let chunk = String::from_utf8_lossy(&chunk);
                print!("{chunk}");
                log.push_str(&chunk);
            }
            Err(std::sync::mpsc::RecvTimeoutError::Timeout) => {}
            Err(_) => break Err(format!("qemu exited before {marker:?}")),
        }
        if log.contains(marker) {
            break stable_dump(&socket, &dump).and_then(|bytes| Image::parse(&bytes));
        }
        if Instant::now() > deadline {
            break Err(format!("no {marker:?} in time"));
        }
    };
    let _ = child.kill();
    let _ = child.wait();
    result
}

pub fn panic_screen(opts: &Options, scratch: PathBuf) -> Result<(), String> {
    verify(&dump_after(opts, &scratch, "panic", PANIC_MARKER)?)
}

fn boot_lines(image: &Image) -> Result<Vec<String>, String> {
    let console = read_console(image, BOOT_BACKGROUND).ok_or("no console font fits the boot screen")?;
    println!(
        "\nboot screen {}x{} as {}x{} cells:",
        image.width, image.height, console.layout.columns, console.layout.rows
    );
    for line in &console.lines {
        println!("  |{line}|");
    }
    Ok(console.lines)
}

fn shows_splash(image: &Image) -> Result<(), String> {
    let g = splash::Geometry::new(image.width, image.height).ok_or("the screen is too small for the logo")?;
    let main = Colour(logo::MAIN.0, logo::MAIN.1, logo::MAIN.2);
    let lit = (g.logo_y..g.logo_y + g.logo_size)
        .flat_map(|y| (g.logo_x..g.logo_x + g.logo_size).map(move |x| (x, y)))
        .filter(|&(x, y)| image.at(x, y) == main)
        .count();
    if lit < g.logo_size * g.logo_size / 8 {
        return Err(format!("the logo is missing: {lit} lit pixels"));
    }
    let bar = image.at(g.bar_x + 2, g.bar_y + g.bar_height / 2);
    if bar != main {
        return Err(format!("the progress bar is missing: {bar:?}"));
    }
    Ok(())
}

pub fn boot_screen(opts: &Options, scratch: PathBuf) -> Result<(), String> {
    let image = dump_after(opts, &scratch, "boot", BOOT_SCREEN_MARKER)?;
    let lines = boot_lines(&image)?;
    for wanted in BOOT_SCREEN_LINES {
        if !lines.iter().any(|l| l.starts_with(wanted)) {
            return Err(format!("the boot screen has no line starting with {wanted:?}"));
        }
    }
    let mixed = Options {
        cmdline: format!("{} {SPLASH_MIXED}", opts.cmdline),
        extra: opts.extra.clone(),
        memory: opts.memory.clone(),
        profile: opts.profile.clone(),
        commands: opts.commands.clone(),
        ..opts.clone()
    };
    let image = dump_after(&mixed, &scratch, "splash", BOOT_SCREEN_MARKER)?;
    let lines = boot_lines(&image)?;
    shows_splash(&image)?;
    match lines.iter().any(|l| l.starts_with(BOOT_SCREEN_LINES[0])) {
        true => Ok(()),
        false => Err("the mixed boot screen hides the kernel log".into()),
    }
}

pub struct Console {
    pub layout: hxfont::Layout,
    pub lines: Vec<String>,
    font: hxfont::Psf<'static>,
    known: std::collections::HashMap<Vec<u8>, char>,
}

impl Console {
    pub fn canonical(&self, text: &str) -> String {
        text.chars()
            .map(|c| {
                self.font
                    .index_of(c)
                    .and_then(|i| self.known.get(self.font.glyph_at(i)).copied())
                    .unwrap_or(c)
            })
            .collect()
    }

    pub fn shows(&self, text: &str) -> bool {
        let wanted = self.canonical(text);
        self.lines.contains(&wanted)
    }
}

pub fn read_console(img: &Image, background: Colour) -> Option<Console> {
    let (font, layout) = hxfont::Layout::choose(img.width, img.height)?;
    let mut known = std::collections::HashMap::new();
    for (index, c) in font.chars() {
        known.entry(font.glyph_at(index).to_vec()).or_insert(c);
    }
    let row_bytes = layout.cell_width.div_ceil(8);
    let cell = |column: usize, row: usize| {
        let (left, top) = layout.origin(column, row);
        let mut bits = vec![0u8; row_bytes * layout.cell_height];
        for y in 0..layout.cell_height {
            for x in 0..layout.cell_width {
                if img.at(left + x, top + y) != background {
                    bits[y * row_bytes + x / 8] |= 0x80 >> (x % 8);
                }
            }
        }
        let inverted: Vec<u8> = bits
            .chunks(row_bytes)
            .flat_map(|line| {
                let mut line = line.to_vec();
                for x in 0..layout.cell_width {
                    line[x / 8] ^= 0x80 >> (x % 8);
                }
                line
            })
            .collect();
        known
            .get(&bits)
            .or_else(|| known.get(&inverted))
            .copied()
            .unwrap_or('\u{fffd}')
    };
    let lines = (0..layout.rows)
        .map(|r| {
            (0..layout.columns)
                .map(|c| cell(c, r))
                .collect::<String>()
                .trim()
                .to_string()
        })
        .collect();
    Some(Console {
        layout,
        lines,
        font,
        known,
    })
}
