use hxwlan::access_point::AccessPoint;
use hxwlan::ccmp::Key;
use hxwlan::rsn::{self, Security};
use hxwlan::{Address, BROADCAST, Failure, Radio, State, Station, pairwise_master};

const OWN: Address = [0x02, 1, 2, 3, 4, 5];
const HOME: Address = [0x06, 9, 8, 7, 6, 5];
const FAR: Address = [0x0a, 9, 8, 7, 6, 5];
const NAME: &[u8] = "Дім".as_bytes();
const SECRET: &[u8] = b"correct horse";
const SIGNAL: i8 = -50;
const STEP: u64 = 10;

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

struct World {
    station: Station,
    air: Air,
    point: AccessPoint,
    now: u64,
    heard: Vec<Vec<u8>>,
}

impl World {
    fn new(secret: Option<&[u8]>) -> Self {
        let master = secret.map(|secret| pairwise_master(secret, NAME).unwrap());
        Self {
            station: Station::new(),
            air: Air::default(),
            point: AccessPoint::new(NAME, HOME, 6, master),
            now: 0,
            heard: Vec::new(),
        }
    }

    fn deliver(&mut self) {
        loop {
            let sent = core::mem::take(&mut self.air.sent);
            if self.air.channel == self.point.channel {
                sent.iter().for_each(|frame| self.point.hear(frame));
            }
            let mut is_quiet = true;
            while let Some(frame) = self.point.take_outgoing() {
                is_quiet = false;
                if self.air.channel == self.point.channel {
                    self.station.receive(&frame, SIGNAL, self.now, &mut self.air);
                }
                self.heard.push(frame);
            }
            if is_quiet && self.air.sent.is_empty() {
                return;
            }
        }
    }

    fn run(&mut self, time: u64) {
        let end = self.now + time;
        while self.now < end {
            self.now += STEP;
            if self.now.is_multiple_of(100) {
                self.point.beacon();
            }
            self.station.tick(self.now, &mut self.air);
            self.deliver();
        }
    }

    fn join(&mut self, secret: Option<&[u8]>) {
        let master = secret.map(|secret| pairwise_master(secret, NAME).unwrap());
        self.station.join(NAME, master, self.now, &mut self.air);
        self.run(3000);
    }

    fn sent_by_station(&mut self) -> Vec<Vec<u8>> {
        core::mem::take(&mut self.air.sent)
    }
}

fn packet(to: Address, from: Address, text: &[u8]) -> Vec<u8> {
    [&to[..], &from, &[0x08, 0x00], text].concat()
}

#[test]
fn a_scan_finds_the_network() {
    let mut world = World::new(Some(SECRET));
    assert!(world.station.scan(0, &mut world.air));
    world.run(2000);
    assert_eq!(world.station.state(), State::Idle);
    let found = world.station.networks();
    assert_eq!(found.len(), 1);
    assert_eq!((&found[0].name[..], found[0].channel), (NAME, 6));
    assert_eq!((found[0].security, found[0].quality()), (Security::Wpa2, 75));
}

#[test]
fn data_flows_through_a_protected_network() {
    let mut world = World::new(Some(SECRET));
    world.join(Some(SECRET));
    assert!(world.station.is_connected() && world.point.is_joined());
    let up = packet(FAR, OWN, b"out");
    assert!(world.station.send_ethernet(&up, &mut world.air));
    let on_air = world.air.sent[0].clone();
    assert!(!on_air.windows(3).any(|part| part == b"out"));
    world.deliver();
    assert_eq!(world.point.take_ethernet(), Some(up));
    for to in [OWN, BROADCAST] {
        let down = packet(to, FAR, b"in");
        world.point.send_ethernet(&down);
        world.deliver();
        assert_eq!(world.station.take_ethernet(), Some(down));
    }
}

#[test]
fn data_flows_through_an_open_network() {
    let mut world = World::new(None);
    world.join(None);
    assert!(world.station.is_connected());
    let down = packet(OWN, FAR, b"in");
    world.point.send_ethernet(&down);
    world.deliver();
    assert_eq!(world.station.take_ethernet(), Some(down));
}

#[test]
fn a_wrong_passphrase_is_reported_and_given_up() {
    let mut world = World::new(Some(SECRET));
    world.join(Some(b"wrong horse"));
    world.run(10_000);
    assert_eq!(world.station.failure(), Some(Failure::WrongPassphrase));
    assert_eq!(world.station.state(), State::Idle);
    assert_eq!(world.station.next_deadline(), None);
}

#[test]
fn a_protected_network_is_never_joined_without_a_passphrase_and_an_open_twin_never_with_one() {
    let mut world = World::new(Some(SECRET));
    world.join(None);
    assert_eq!(world.station.failure(), Some(Failure::NeedsPassphrase));
    let mut world = World::new(None);
    world.join(Some(SECRET));
    assert_eq!(world.station.failure(), Some(Failure::Unsupported));
}

#[test]
fn repeated_and_plain_frames_are_refused() {
    let mut world = World::new(Some(SECRET));
    world.join(Some(SECRET));
    world.heard.clear();
    for to in [OWN, BROADCAST] {
        world.point.send_ethernet(&packet(to, FAR, b"once"));
    }
    world.deliver();
    assert_eq!(std::iter::from_fn(|| world.station.take_ethernet()).count(), 2);
    for frame in core::mem::take(&mut world.heard) {
        world.station.receive(&frame, SIGNAL, world.now, &mut world.air);
    }
    assert_eq!(world.station.take_ethernet(), None);
    let mut open = AccessPoint::new(NAME, HOME, 6, None);
    let mut request = vec![0; 24];
    request[4..10].copy_from_slice(&HOME);
    request[10..16].copy_from_slice(&OWN);
    open.hear(&request);
    open.send_ethernet(&packet(OWN, FAR, b"forged"));
    while let Some(frame) = open.take_outgoing() {
        world.station.receive(&frame, SIGNAL, world.now, &mut world.air);
    }
    assert_eq!(world.station.take_ethernet(), None);
}

#[test]
fn a_repeated_confirmation_never_resets_the_packet_number() {
    let mut world = World::new(Some(SECRET));
    world.join(Some(SECRET));
    let number = |frame: &[u8]| u16::from_le_bytes([frame[24], frame[25]]);
    let mut last = 0;
    for _ in 0..3 {
        world.point.confirm(&rsn::OWN);
        while let Some(frame) = world.point.take_outgoing() {
            world.station.receive(&frame, SIGNAL, world.now, &mut world.air);
        }
        assert!(world.station.send_ethernet(&packet(FAR, OWN, b"x"), &mut world.air));
        for frame in world.sent_by_station() {
            assert!(number(&frame) > last, "{} after {last}", number(&frame));
            last = number(&frame);
        }
    }
    assert!(last >= 6);
}

#[test]
fn keys_and_group_keys_are_renewed_in_place() {
    let mut world = World::new(Some(SECRET));
    world.join(Some(SECRET));
    world.point.renew_group();
    world.deliver();
    let down = packet(BROADCAST, FAR, b"in");
    world.point.send_ethernet(&down);
    world.deliver();
    assert_eq!(world.station.take_ethernet(), Some(down));
    assert!(world.station.is_connected());
}

#[test]
fn a_weakened_offer_stops_the_handshake() {
    let mut world = World::new(Some(SECRET));
    let master = pairwise_master(SECRET, NAME);
    world.station.join(NAME, master, 0, &mut world.air);
    world.point.beacon();
    let mut beacon = world.point.take_outgoing().unwrap();
    let length = beacon.len();
    beacon[length - 2] ^= 1;
    world.air.channel = 0;
    let mut now = 0;
    while world.station.state() == State::Scanning {
        now += STEP;
        world.station.receive(&beacon, SIGNAL, now, &mut world.air);
        world.station.tick(now, &mut world.air);
    }
    world.now = now;
    world.air.sent.retain(|frame| frame[0] == 0xb0);
    world.deliver();
    assert_eq!(world.station.state(), State::Handshake);
}

#[test]
fn a_lost_network_is_joined_again() {
    let mut world = World::new(Some(SECRET));
    world.join(Some(SECRET));
    let channel = core::mem::replace(&mut world.point.channel, 200);
    world.run(12_000);
    assert!(!world.station.is_connected());
    world.point.channel = channel;
    world.run(10_000);
    assert!(world.station.is_connected());
}

#[test]
fn garbage_never_panics() {
    let mut world = World::new(Some(SECRET));
    world.join(Some(SECRET));
    let samples = core::mem::take(&mut world.heard);
    let mut seed = 7u32;
    for sample in &samples {
        for length in 0..=sample.len() {
            world
                .station
                .receive(&sample[..length], SIGNAL, world.now, &mut world.air);
        }
        for _ in 0..200 {
            let mut damaged = sample.clone();
            for _ in 0..3 {
                seed = seed.wrapping_mul(1_103_515_245).wrapping_add(12_345);
                let at = (seed >> 8) as usize % damaged.len();
                damaged[at] = (seed >> 24) as u8;
            }
            world.station.receive(&damaged, SIGNAL, world.now, &mut world.air);
            world.point.hear(&damaged);
        }
    }
    world.air.sent.clear();
}

#[test]
fn a_spent_key_refuses_to_seal_and_open_twice() {
    let mut sender = Key::new([1; 16], 0, 0);
    let mut receiver = Key::new([1; 16], 0, 0);
    let header = vec![0x08; 24];
    let sealed = sender.seal(header.clone(), b"data").unwrap();
    assert_eq!(receiver.open(&header, &sealed[24..]), Some(b"data".to_vec()));
    assert_eq!(receiver.open(&header, &sealed[24..]), None);
}
