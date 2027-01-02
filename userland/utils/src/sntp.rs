use std::fs::File;
use std::io::Read;
use std::net::{SocketAddr, ToSocketAddrs, UdpSocket};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use hxposix::system;

use crate::util::{Flags, Status, Tool};

const NONCE_BYTES: usize = 8;
const NTP_PORT: u16 = 123;
const PACKET_BYTES: usize = 48;
const CLIENT_VERSION_4: u8 = 0b00_100_011;
const MODE_MASK: u8 = 0b111;
const SERVER_MODE: u8 = 4;
const LEAP_SHIFT: u32 = 6;
const LEAP_UNSYNCHRONISED: u8 = 3;
const WORST_STRATUM: u8 = 15;
const ORIGINATE_AT: usize = 24;
const RECEIVE_AT: usize = 32;
const TRANSMIT_AT: usize = 40;
const EPOCH_OFFSET: i64 = 2_208_988_800;
const ERA_SECONDS: i64 = 1 << 32;
const FIRST_ERA_STARTS: u32 = 1 << 31;
const NANOS: i128 = 1_000_000_000;
const ANSWER_TIMEOUT: Duration = Duration::from_secs(2);
const SAMPLES: usize = 4;
const BETWEEN_SAMPLES: Duration = Duration::from_millis(200);
const SHORTEST_INTERVAL: u64 = 60;
const FIRST_RETRY: Duration = Duration::from_secs(5);
const LARGEST_LATER_STEP_NS: i128 = 1_000 * NANOS;
const LONGEST_RETRY: Duration = Duration::from_secs(300);

#[derive(Clone, Copy, PartialEq, Eq)]
enum Action {
    Show,
    Set,
    Adjust,
}

#[derive(Clone, Copy)]
struct Sample {
    offset_ns: i128,
    delay_ns: i128,
}

fn unix_ns(packet: &[u8; PACKET_BYTES], at: usize) -> i128 {
    let word = |at: usize| u32::from_be_bytes([packet[at], packet[at + 1], packet[at + 2], packet[at + 3]]);
    let (seconds, fraction) = (word(at), word(at + 4));
    let era = if seconds < FIRST_ERA_STARTS { ERA_SECONDS } else { 0 };
    let unix = i64::from(seconds) + era - EPOCH_OFFSET;
    i128::from(unix) * NANOS + ((i128::from(fraction) * NANOS) >> 32)
}

fn now_ns() -> i128 {
    match SystemTime::now().duration_since(UNIX_EPOCH) {
        Ok(since) => since.as_nanos() as i128,
        Err(before) => -(before.duration().as_nanos() as i128),
    }
}

fn refusal(packet: &[u8; PACKET_BYTES]) -> Option<&'static str> {
    let stratum = packet[1];
    match packet[0] {
        first if first & MODE_MASK != SERVER_MODE => Some("not an answer of a server"),
        _ if stratum == 0 => Some("the server refuses to answer"),
        first if first >> LEAP_SHIFT == LEAP_UNSYNCHRONISED || stratum > WORST_STRATUM => {
            Some("the server does not know the time")
        }
        _ => None,
    }
}

fn random_nonce() -> std::io::Result<[u8; NONCE_BYTES]> {
    let mut nonce = [0; NONCE_BYTES];
    File::open("/dev/urandom")?.read_exact(&mut nonce)?;
    Ok(nonce)
}

fn ask(socket: &UdpSocket) -> Result<Sample, String> {
    let nonce = random_nonce().map_err(|e| e.to_string())?;
    let mut request = [0u8; PACKET_BYTES];
    request[0] = CLIENT_VERSION_4;
    request[TRANSMIT_AT..].copy_from_slice(&nonce);
    let (sent_at, started) = (now_ns(), Instant::now());
    socket.send(&request).map_err(|e| e.to_string())?;
    let mut answer = [0u8; PACKET_BYTES];
    loop {
        let left = ANSWER_TIMEOUT
            .checked_sub(started.elapsed())
            .filter(|left| !left.is_zero());
        socket
            .set_read_timeout(Some(left.ok_or("no answer")?))
            .map_err(|e| e.to_string())?;
        let length = socket.recv(&mut answer).map_err(|_| "no answer")?;
        let elapsed = started.elapsed().as_nanos() as i128;
        if length < PACKET_BYTES || answer[ORIGINATE_AT..RECEIVE_AT] != nonce {
            continue;
        }
        if let Some(reason) = refusal(&answer) {
            return Err(reason.into());
        }
        let (received, transmitted) = (unix_ns(&answer, RECEIVE_AT), unix_ns(&answer, TRANSMIT_AT));
        let returned_at = sent_at + elapsed;
        return Ok(Sample {
            offset_ns: ((received - sent_at) + (transmitted - returned_at)) / 2,
            delay_ns: (elapsed - (transmitted - received)).max(0),
        });
    }
}

fn measure(address: SocketAddr) -> Result<Sample, String> {
    let local: SocketAddr = match address {
        SocketAddr::V4(_) => ([0u8; 4], 0).into(),
        SocketAddr::V6(_) => ([0u16; 8], 0).into(),
    };
    let socket = UdpSocket::bind(local).map_err(|e| e.to_string())?;
    socket.connect(address).map_err(|e| e.to_string())?;
    let mut best = ask(&socket)?;
    for _ in 1..SAMPLES {
        std::thread::sleep(BETWEEN_SAMPLES);
        if let Ok(sample) = ask(&socket)
            && sample.delay_ns < best.delay_ns
        {
            best = sample;
        }
    }
    Ok(best)
}

fn addresses(server: &str) -> Result<Vec<SocketAddr>, String> {
    let found = match server.parse::<SocketAddr>() {
        Ok(address) => vec![address],
        Err(_) => match server.rsplit_once(':') {
            Some((host, port)) if !host.contains(':') => {
                let port = port.parse().map_err(|_| format!("{port}: not a port"))?;
                (host, port).to_socket_addrs().map_err(|e| e.to_string())?.collect()
            }
            _ => (server, NTP_PORT)
                .to_socket_addrs()
                .map_err(|e| e.to_string())?
                .collect(),
        },
    };
    Ok(found)
}

fn seconds(ns: i128) -> f64 {
    ns as f64 / NANOS as f64
}

fn first_answer(server: &str) -> Result<(SocketAddr, Sample), String> {
    let mut outcome = Err(String::from("no addresses"));
    for address in addresses(server)? {
        outcome = measure(address).map(|sample| (address, sample));
        if outcome.is_ok() {
            break;
        }
    }
    outcome
}

fn is_far(offset_ns: i128) -> bool {
    offset_ns.abs() > LARGEST_LATER_STEP_NS
}

fn is_believable(offset_ns: i128, witnesses: impl Iterator<Item = i128>) -> bool {
    let mut is_alone = true;
    for witness_ns in witnesses {
        if !is_far(witness_ns - offset_ns) {
            return true;
        }
        is_alone = false;
    }
    is_alone
}

fn query(tool: &mut Tool, servers: &[String], action: Action) -> bool {
    for server in servers {
        let (address, sample) = match first_answer(server) {
            Ok(measured) => measured,
            Err(e) => {
                tool.warn(format!("{server}: {e}"));
                continue;
            }
        };
        let (offset, error) = (seconds(sample.offset_ns), seconds(sample.delay_ns / 2));
        println!("{offset:+.6} +/- {error:.6} {server} {}", address.ip());
        if action == Action::Show {
            return true;
        }
        if action == Action::Adjust && is_far(sample.offset_ns) {
            tool.warn(format!("{server}: the time jumped too far, not trusted"));
            continue;
        }
        let witnesses = servers.iter().filter(|other| *other != server);
        let offsets = witnesses.filter_map(|other| first_answer(other).ok().map(|(_, sample)| sample.offset_ns));
        if is_far(sample.offset_ns) && !is_believable(sample.offset_ns, offsets) {
            tool.warn(format!("{server}: no other server agrees, not trusted"));
            continue;
        }
        let corrected = now_ns() + sample.offset_ns;
        let (whole, rest) = (corrected.div_euclid(NANOS), corrected.rem_euclid(NANOS));
        match system::set_clock(whole as i64, rest as i64) {
            Ok(()) => return true,
            Err(e) => {
                tool.warn(format!("cannot set the clock: {}", e.describe()));
                return false;
            }
        }
    }
    false
}

pub fn sntp(tool: &mut Tool, args: &[String]) -> Status {
    const USAGE: &str = "[-s [-i seconds]] server[:port] ...";
    let flags = match Flags::parse(args, "si:") {
        Ok(f) if !f.operands.is_empty() => f,
        _ => return tool.usage(USAGE),
    };
    let action = if flags.has('s') { Action::Set } else { Action::Show };
    let interval = match flags.value('i').map(str::parse::<u64>) {
        None => None,
        Some(Ok(seconds)) if action == Action::Set && seconds >= SHORTEST_INTERVAL => {
            Some(Duration::from_secs(seconds))
        }
        Some(_) => return tool.usage(USAGE),
    };
    let Some(interval) = interval else {
        return Status::from(!query(tool, &flags.operands, action));
    };
    let mut retry = FIRST_RETRY;
    let mut action = action;
    loop {
        match query(tool, &flags.operands, action) {
            true => {
                action = Action::Adjust;
                retry = FIRST_RETRY;
                std::thread::sleep(interval);
            }
            false => {
                std::thread::sleep(retry);
                retry = (retry * 2).min(LONGEST_RETRY);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_far_time_needs_a_second_server() {
        let hours = |count: i128| count * 3600 * NANOS;
        let agrees = |witnesses: &[i128]| is_believable(hours(50), witnesses.iter().copied());
        assert!(agrees(&[]));
        assert!(agrees(&[hours(50) + NANOS]));
        assert!(agrees(&[hours(2), hours(50) - NANOS]));
        assert!(!agrees(&[hours(2)]));
        assert!(!agrees(&[hours(2), hours(90)]));
    }
}
