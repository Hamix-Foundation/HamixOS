#[path = "../../media/src/confine.rs"]
mod confine;
mod painter;
mod stage;

use std::collections::HashMap;
use std::io::{self, BufReader, Read, Write};
use std::process::ExitCode;
use std::sync::mpsc::{self, Receiver};

use hxgl::decode;
use hxweb_wire::{MAX_MESSAGE, Notice, Order};

use crate::painter::Painter;
use crate::stage::Stage;

const MAX_STAGES: usize = 32;
const MAX_WAITING: usize = 4;

fn read_order(source: &mut impl Read) -> io::Result<Order> {
    let mut length = [0; 4];
    source.read_exact(&mut length)?;
    let length = u32::from_le_bytes(length) as usize;
    if length > MAX_MESSAGE {
        return Err(io::ErrorKind::InvalidData.into());
    }
    let mut bytes = Vec::new();
    if source.take(length as u64).read_to_end(&mut bytes)? != length {
        return Err(io::ErrorKind::UnexpectedEof.into());
    }
    Order::decode(&bytes).ok_or_else(|| io::ErrorKind::InvalidData.into())
}

fn tell(notice: &Notice) -> io::Result<()> {
    let bytes = notice.encode();
    let mut target = io::stdout().lock();
    target.write_all(&(bytes.len() as u32).to_le_bytes())?;
    target.write_all(&bytes)?;
    target.flush()
}

fn listen() -> Receiver<Order> {
    let (sender, orders) = mpsc::sync_channel(MAX_WAITING);
    std::thread::spawn(move || {
        let mut source = BufReader::new(io::stdin());
        while let Ok(order) = read_order(&mut source) {
            if sender.send(order).is_err() {
                return;
            }
        }
    });
    orders
}

fn serve(painter: &Painter, orders: &Receiver<Order>) -> io::Result<()> {
    let mut stages: HashMap<u32, Stage> = HashMap::new();
    let mut next = orders.recv().ok();
    while let Some(order) = next.take() {
        let mut waiting = orders.try_recv().ok();
        match order {
            Order::Render { acts, .. } if acts.is_empty() => {}
            Order::Render { film, acts } if stages.len() < MAX_STAGES || stages.contains_key(&film) => {
                let acts = decode(&acts).ok_or(io::ErrorKind::InvalidData)?;
                let stage = stages.entry(film).or_default();
                stage.run(painter, acts);
                let is_stale = matches!(&waiting, Some(Order::Render { film: other, .. }) if *other == film);
                if !is_stale && let Some(picture) = stage.picture(painter)? {
                    tell(&Notice::Frame {
                        film,
                        width: picture.width,
                        height: picture.height,
                        opaque: picture.is_opaque,
                        pixels: picture.pixels,
                    })?;
                }
            }
            Order::Close { film } => drop(stages.remove(&film)),
            _ => {}
        }
        if painter.is_lost() {
            return Err(io::Error::other("the device is lost"));
        }
        next = waiting.take().or_else(|| orders.recv().ok());
    }
    Ok(())
}

fn run() -> io::Result<()> {
    confine::hide_files()?;
    let Some(painter) = Painter::new() else {
        return tell(&Notice::Painter { works: false });
    };
    let orders = listen();
    confine::confine()?;
    tell(&Notice::Painter { works: true })?;
    serve(&painter, &orders)
}

fn main() -> ExitCode {
    match run() {
        Ok(()) => std::process::exit(0),
        Err(e) => {
            eprintln!("nook-gpu: {e}");
            ExitCode::FAILURE
        }
    }
}

#[cfg(test)]
mod tests;
