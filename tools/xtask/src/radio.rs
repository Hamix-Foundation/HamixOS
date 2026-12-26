use std::io::{Read, Write};
use std::os::unix::net::{UnixListener, UnixStream};
use std::path::PathBuf;
use std::sync::mpsc::{Receiver, RecvTimeoutError, Sender, channel};
use std::time::{Duration, Instant};

use hxwlan::access_point::AccessPoint;
use hxwlan::pairwise_master;

use crate::{Arch, root};

pub const FEATURE: &str = "hxnet/radio-model";
pub const NETWORK: &str = "hamix-test";
pub const PASSPHRASE: &str = "correct horse";

const ADDRESS: [u8; 6] = [0x06, 0x48, 0x58, 0, 0, 1];
const CHANNEL: u8 = 6;
const SIGNAL: i8 = -50;
const BEACON_PERIOD: Duration = Duration::from_millis(100);
const EXPERIMENTAL: [u8; 2] = [0x88, 0xb5];
const BROADCAST: [u8; 6] = [0xff; 6];
const ADDRESSES_BYTES: usize = 12;
const PIECE_BYTES: usize = 1400;
const LONGEST_PACKET: usize = 64 * 1024;

enum Event {
    Air(Vec<u8>),
    Wire(Vec<u8>),
}

fn listen(path: &PathBuf) -> Result<UnixListener, String> {
    let _ = std::fs::remove_file(path);
    UnixListener::bind(path).map_err(|e| format!("{}: {e}", path.display()))
}

fn read_packet(stream: &mut UnixStream) -> std::io::Result<Vec<u8>> {
    let mut length = [0; 4];
    stream.read_exact(&mut length)?;
    let length = u32::from_be_bytes(length) as usize;
    if length > LONGEST_PACKET {
        return Err(std::io::ErrorKind::InvalidData.into());
    }
    let mut packet = vec![0; length];
    stream.read_exact(&mut packet)?;
    Ok(packet)
}

fn write_packet(stream: &mut UnixStream, packet: &[u8]) -> std::io::Result<()> {
    let length = (packet.len() as u32).to_be_bytes();
    stream.write_all(&[&length[..], packet].concat())
}

fn forward(mut from: UnixStream, to: Sender<Event>, wrap: fn(Vec<u8>) -> Event) {
    std::thread::spawn(move || {
        while let Ok(packet) = read_packet(&mut from) {
            if to.send(wrap(packet)).is_err() {
                return;
            }
        }
    });
}

fn pieces(frame: &[u8]) -> Vec<Vec<u8>> {
    let last = frame.len().div_ceil(PIECE_BYTES).saturating_sub(1);
    let piece = |(at, piece): (usize, &[u8])| {
        let header = [CHANNEL, SIGNAL as u8, u8::from(at == last), 0];
        let size = (piece.len() as u16).to_be_bytes();
        [&BROADCAST[..], &ADDRESS, &EXPERIMENTAL, &header, &size, piece].concat()
    };
    frame.chunks(PIECE_BYTES).enumerate().map(piece).collect()
}

fn gather(packet: &[u8], partial: &mut Vec<u8>) -> Option<Vec<u8>> {
    let rest = packet.get(ADDRESSES_BYTES..)?.strip_prefix(&EXPERIMENTAL)?;
    let (&[channel, _, last, _], rest) = rest.split_first_chunk::<4>()?;
    let (&size, rest) = rest.split_first_chunk::<2>()?;
    let piece = rest.get(..usize::from(u16::from_be_bytes(size)))?;
    if channel != CHANNEL {
        partial.clear();
        return None;
    }
    partial.extend_from_slice(piece);
    (last != 0).then(|| std::mem::take(partial))
}

fn serve(events: &Receiver<Event>, air: &mut UnixStream, wire: &mut UnixStream) -> std::io::Result<()> {
    let master = pairwise_master(PASSPHRASE.as_bytes(), NETWORK.as_bytes());
    let mut point = AccessPoint::new(NETWORK.as_bytes(), ADDRESS, CHANNEL, master);
    let mut partial = Vec::new();
    let mut next_beacon = Instant::now();
    loop {
        match events.recv_timeout(next_beacon.saturating_duration_since(Instant::now())) {
            Ok(Event::Air(packet)) => {
                if let Some(frame) = gather(&packet, &mut partial) {
                    point.hear(&frame);
                }
            }
            Ok(Event::Wire(packet)) => point.send_ethernet(&packet),
            Err(RecvTimeoutError::Timeout) => {
                point.beacon();
                next_beacon = Instant::now() + BEACON_PERIOD;
            }
            Err(RecvTimeoutError::Disconnected) => return Ok(()),
        }
        while let Some(frame) = point.take_outgoing() {
            for piece in pieces(&frame) {
                write_packet(air, &piece)?;
            }
        }
        while let Some(packet) = point.take_ethernet() {
            write_packet(wire, &packet)?;
        }
    }
}

fn attend(air: &UnixListener, wire: &UnixListener) -> std::io::Result<()> {
    let (mut air, mut wire) = (air.accept()?.0, wire.accept()?.0);
    let (sender, events) = channel();
    forward(air.try_clone()?, sender.clone(), Event::Air);
    forward(wire.try_clone()?, sender, Event::Wire);
    serve(&events, &mut air, &mut wire)
}

pub fn start(arch: Arch, netdev: &str) -> Result<Vec<String>, String> {
    let directory = root().join("target/system");
    std::fs::create_dir_all(&directory).map_err(|e| format!("{}: {e}", directory.display()))?;
    let place = |name: &str| directory.join(format!("{name}-{}.sock", arch.name()));
    let (air_path, wire_path) = (place("air"), place("wire"));
    let (air, wire) = (listen(&air_path)?, listen(&wire_path)?);
    std::thread::spawn(move || {
        if let Err(e) = attend(&air, &wire) {
            println!("access point: {e}");
        }
    });
    let stream = |id: &str, path: &PathBuf| {
        let path = path.display();
        format!("stream,id={id},server=off,addr.type=unix,addr.path={path}")
    };
    let netdevs = [
        stream(netdev, &air_path),
        stream("uplink", &wire_path),
        "user,id=slirp".into(),
        "hubport,id=port0,hubid=0,netdev=uplink".into(),
        "hubport,id=port1,hubid=0,netdev=slirp".into(),
    ];
    Ok(netdevs
        .into_iter()
        .flat_map(|netdev| ["-netdev".into(), netdev])
        .collect())
}
