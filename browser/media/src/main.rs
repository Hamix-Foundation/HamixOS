mod bytes;
mod confine;
mod libav;
mod player;
mod tracks;

use std::collections::HashMap;
use std::io::{self, BufReader, Read, Write};
use std::process::ExitCode;
use std::sync::Arc;

use hxweb_wire::{MAX_MESSAGE, Notice, Order};

use crate::player::{Film, Notify};

const MAX_FILMS: usize = 16;

fn read_order(source: &mut impl Read) -> io::Result<Vec<u8>> {
    let mut length = [0; 4];
    source.read_exact(&mut length)?;
    let length = u32::from_le_bytes(length) as usize;
    if length > MAX_MESSAGE {
        return Err(io::ErrorKind::InvalidData.into());
    }
    let mut bytes = Vec::new();
    match source.take(length as u64).read_to_end(&mut bytes)? == length {
        true => Ok(bytes),
        false => Err(io::ErrorKind::UnexpectedEof.into()),
    }
}

fn write_notice(notice: &Notice) {
    let bytes = notice.encode();
    let mut target = io::stdout().lock();
    let sent = target
        .write_all(&(bytes.len() as u32).to_le_bytes())
        .and_then(|()| target.write_all(&bytes))
        .and_then(|()| target.flush());
    if sent.is_err() {
        std::process::exit(0);
    }
}

fn film_of(order: &Order) -> u32 {
    match order {
        Order::Open { film, .. }
        | Order::Feed { film, .. }
        | Order::Fill { film, .. }
        | Order::Refuse { film }
        | Order::Restart { film, .. }
        | Order::Cut { film, .. }
        | Order::Shift { film, .. }
        | Order::Finish { film }
        | Order::Play { film }
        | Order::Pause { film }
        | Order::Seek { film, .. }
        | Order::Sound { film, .. }
        | Order::Speed { film, .. }
        | Order::Fit { film, .. }
        | Order::Render { film, .. }
        | Order::Close { film } => *film,
    }
}

fn run() -> io::Result<()> {
    confine::hide_files()?;
    let hard = libav::hardware();
    libav::prepare_sound();
    confine::confine()?;
    write_notice(&Notice::Able { hard });
    let notify: Notify = Arc::new(|notice| write_notice(&notice));
    let mut films: HashMap<u32, Film> = HashMap::new();
    let mut source = BufReader::new(io::stdin());
    while let Ok(bytes) = read_order(&mut source) {
        let Some(order) = Order::decode(&bytes) else {
            return Err(io::ErrorKind::InvalidData.into());
        };
        let film = film_of(&order);
        match order {
            Order::Open { is_live, .. } if films.len() < MAX_FILMS => {
                films.insert(film, Film::open(film, is_live, notify.clone())?);
            }
            Order::Open { .. } => write_notice(&Notice::Failed { film }),
            Order::Close { .. } => drop(films.remove(&film)),
            order => {
                if let Some(film) = films.get_mut(&film) {
                    film.obey(order)?;
                }
            }
        }
    }
    Ok(())
}

fn main() -> ExitCode {
    match run() {
        Ok(()) => std::process::exit(0),
        Err(e) => {
            eprintln!("hxweb-media: {e}");
            ExitCode::FAILURE
        }
    }
}
