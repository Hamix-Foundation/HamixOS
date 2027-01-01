use hxwlan::access_point::AccessPoint;
use hxwlan::{Address, PairwiseMaster, Radio, Station, pairwise_master};

const OWN: Address = [0x02, 1, 2, 3, 4, 5];
const HOME: Address = [0x06, 9, 8, 7, 6, 5];
const NAME: &[u8] = b"home";
const SECRET: &[u8] = b"correct horse";
const CHANNEL: u8 = 6;
const STEP: u64 = 10;
const STEPS: u64 = 300;
const MOST_FRAMES: usize = 96;

#[derive(Default)]
struct Air {
    channel: u8,
    sent: Vec<Vec<u8>>,
    seed: u8,
}

impl Radio for Air {
    fn address(&self) -> Address {
        OWN
    }

    fn tune(&mut self, channel: u8) {
        self.channel = channel;
    }

    fn follow(&mut self, _: Option<Address>) {}

    fn transmit(&mut self, frame: &[u8]) -> bool {
        self.sent.push(frame.to_vec());
        true
    }

    fn random(&mut self, out: &mut [u8]) {
        for byte in out {
            self.seed = self.seed.wrapping_mul(29).wrapping_add(17);
            *byte = self.seed;
        }
    }
}

fn recorded(master: Option<PairwiseMaster>) -> Vec<u8> {
    let mut station = Station::new();
    let mut air = Air::default();
    let mut point = AccessPoint::new(NAME, HOME, CHANNEL, master);
    let mut heard = Vec::new();
    let mut kept = 0;
    station.join(NAME, master, 0, &mut air);
    for step in 1..=STEPS {
        let now = step * STEP;
        if now.is_multiple_of(100) {
            point.beacon();
        }
        if step == STEPS / 2 {
            point.send_ethernet(&[&OWN[..], &HOME, &[0x08, 0x00], b"payload"].concat());
        }
        station.tick(now, &mut air);
        for frame in core::mem::take(&mut air.sent) {
            if air.channel == CHANNEL {
                point.hear(&frame);
            }
        }
        while let Some(frame) = point.take_outgoing() {
            if air.channel == CHANNEL {
                station.receive(&frame, -50, now, &mut air);
            }
            if air.channel == CHANNEL && kept < MOST_FRAMES {
                kept += 1;
                heard.extend_from_slice(&(step as u16).to_be_bytes());
                heard.extend_from_slice(&(frame.len() as u16).to_be_bytes());
                heard.extend_from_slice(&frame);
            }
        }
    }
    assert!(station.is_connected());
    heard
}

fn replay(master: Option<PairwiseMaster>, mut input: &[u8]) -> bool {
    let mut station = Station::new();
    let mut air = Air::default();
    station.join(NAME, master, 0, &mut air);
    let mut step = 0;
    let mut connected = false;
    for _ in 0..MOST_FRAMES {
        let Some((header, rest)) = input.split_at_checked(4) else {
            break;
        };
        let when = u64::from(u16::from_be_bytes([header[0], header[1]])).min(STEPS);
        let length = usize::from(u16::from_be_bytes([header[2], header[3]]));
        let (frame, rest) = rest.split_at(length.min(rest.len()));
        input = rest;
        while step < when {
            step += 1;
            station.tick(step * STEP, &mut air);
        }
        station.receive(frame, -50, step * STEP, &mut air);
        connected |= station.is_connected();
        while station.take_ethernet().is_some() {}
        air.sent.clear();
    }
    let _ = station.networks();
    station.tick((step + STEPS) * STEP, &mut air);
    connected
}

#[test]
fn hostile_frames_do_not_crash_the_station() {
    let master = pairwise_master(SECRET, NAME).unwrap();
    for (name, master) in [("wlan-open", None), ("wlan-protected", Some(master))] {
        let seed = recorded(master);
        assert!(replay(master, &seed), "{name}: the recording does not connect");
        hxfuzz::run(name, &[&seed], |input| {
            replay(master, input);
        });
    }
}
