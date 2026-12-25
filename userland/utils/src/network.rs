use std::net::{IpAddr, SocketAddr, ToSocketAddrs};
use std::time::{Duration, Instant};

use hxposix::network::{Conversation, EchoSocket, Interface, Transport, conversations, interfaces, set_up};

use crate::util::{Flags, Status, Tool};

const PAYLOAD_BYTES: usize = 56;
const LONGEST_PAYLOAD: usize = 1464;
const INTERVAL: Duration = Duration::from_secs(1);
const SHORTEST_INTERVAL: f64 = 0.01;
const REPLY_WAIT: Duration = Duration::from_secs(1);
const UNREACHED: Status = 2;

fn show(interface: &Interface) {
    let words = [
        (interface.up, "UP"),
        (interface.loopback, "LOOPBACK"),
        (interface.running, "RUNNING"),
    ];
    let flags: Vec<&str> = words.into_iter().filter(|(on, _)| *on).map(|(_, word)| word).collect();
    println!("{}: flags=<{}> mtu {}", interface.name, flags.join(","), interface.mtu);
    if !interface.hardware.is_empty() {
        let octets: Vec<String> = interface.hardware.iter().map(|b| format!("{b:02x}")).collect();
        println!("\tether {}", octets.join(":"));
    }
    for network in &interface.networks {
        let family = if network.address.is_ipv4() { "inet" } else { "inet6" };
        println!("\t{family} {}/{}", network.address, network.prefix);
    }
    println!("\treceived {} bytes, sent {} bytes", interface.received, interface.sent);
}

pub fn ifconfig(tool: &mut Tool, args: &[String]) -> Status {
    let (name, change) = match args {
        [] => (None, None),
        [name] if name == "-a" => (None, None),
        [name] => (Some(name), None),
        [name, state] if state == "up" || state == "down" => (Some(name), Some(state == "up")),
        _ => return tool.usage("[-a | interface [up | down]]"),
    };
    if let (Some(name), Some(up)) = (name, change) {
        if let Err(e) = set_up(name, up) {
            tool.warn(format!("{name}: {}", e.describe()));
        }
        return tool.status;
    }
    match interfaces() {
        Err(e) => tool.warn(e.describe()),
        Ok(all) => {
            let mut wanted = all.iter().filter(|i| name.is_none_or(|n| *n == i.name)).peekable();
            match (wanted.peek().is_none(), name) {
                (true, Some(name)) => tool.warn(format!("interface {name} does not exist")),
                _ => wanted.for_each(show),
            }
        }
    }
    tool.status
}

const STATES: [&str; 12] = [
    "",
    "LISTEN",
    "SYN_SENT",
    "SYN_RCVD",
    "ESTABLISHED",
    "CLOSE_WAIT",
    "FIN_WAIT_1",
    "CLOSING",
    "LAST_ACK",
    "FIN_WAIT_2",
    "TIME_WAIT",
    "CLOSED",
];

fn endpoint(address: &SocketAddr) -> String {
    let host = match address.ip().is_unspecified() {
        true => "*".into(),
        false => address.ip().to_string(),
    };
    match address.port() {
        0 => format!("{host}.*"),
        port => format!("{host}.{port}"),
    }
}

fn line(found: &Conversation) -> String {
    let name = match found.transport {
        Transport::Stream => "tcp",
        Transport::Datagram => "udp",
        Transport::Echo => "icm",
    };
    let version = if found.local.is_ipv4() { 4 } else { 6 };
    let state = usize::try_from(found.state)
        .ok()
        .and_then(|s| STATES.get(s))
        .unwrap_or(&"");
    let text = format!(
        "{name}{version}  {:>6} {:>6}  {:<22} {:<22} {state}",
        found.received,
        found.unsent,
        endpoint(&found.local),
        endpoint(&found.remote)
    );
    text.trim_end().into()
}

pub fn netstat(tool: &mut Tool, args: &[String]) -> Status {
    let flags = match Flags::parse(args, "ani") {
        Ok(flags) if flags.operands.is_empty() => flags,
        _ => return tool.usage("[-ain]"),
    };
    if flags.has('i') {
        return ifconfig(tool, &[]);
    }
    match conversations() {
        Err(e) => tool.warn(e.describe()),
        Ok(found) => {
            println!("Proto Recv-Q Send-Q  Local Address          Foreign Address        (state)");
            let wanted = |c: &&Conversation| flags.has('a') || !c.is_listening();
            found.iter().filter(wanted).for_each(|c| println!("{}", line(c)));
        }
    }
    tool.status
}

#[derive(Default)]
struct Times {
    sent: u32,
    received: u32,
    least: f64,
    most: f64,
    sum: f64,
}

impl Times {
    fn add(&mut self, milliseconds: f64) {
        self.least = match self.received {
            0 => milliseconds,
            _ => self.least.min(milliseconds),
        };
        self.most = self.most.max(milliseconds);
        self.sum += milliseconds;
        self.received += 1;
    }

    fn print(&self, host: &str) {
        let lost = f64::from(self.sent - self.received) * 100.0 / f64::from(self.sent.max(1));
        println!("--- {host} ping statistics ---");
        println!(
            "{} packets transmitted, {} packets received, {lost:.1}% packet loss",
            self.sent, self.received
        );
        if self.received > 0 {
            let mean = self.sum / f64::from(self.received);
            println!(
                "round-trip min/avg/max = {:.3}/{mean:.3}/{:.3} ms",
                self.least, self.most
            );
        }
    }
}

struct Plan {
    count: Option<u32>,
    size: usize,
    interval: Duration,
    wait: Duration,
    hops: Option<u8>,
    quiet: bool,
}

impl Plan {
    fn parse(flags: &Flags) -> Option<Self> {
        let number = |c: char| flags.value(c).map(str::parse::<f64>).transpose().ok();
        let interval = number('i')?.filter(|s| s.is_finite()).map(|s| s.max(SHORTEST_INTERVAL));
        let wait = number('W')?.filter(|ms| ms.is_finite() && *ms > 0.0);
        Some(Self {
            count: flags.value('c').map(str::parse).transpose().ok()?,
            size: match flags.value('s').map(str::parse).transpose().ok()? {
                None => PAYLOAD_BYTES,
                Some(size) if size <= LONGEST_PAYLOAD => size,
                Some(_) => return None,
            },
            interval: interval.map_or(INTERVAL, |s| Duration::try_from_secs_f64(s).unwrap_or(INTERVAL)),
            wait: wait.map_or(REPLY_WAIT, |ms| {
                Duration::try_from_secs_f64(ms / 1000.0).unwrap_or(REPLY_WAIT)
            }),
            hops: flags.value('m').map(str::parse).transpose().ok()?,
            quiet: flags.has('q'),
        })
    }
}

fn await_reply(socket: &EchoSocket, sequence: u16, since: Instant, wait: Duration) -> hxposix::Result<Option<usize>> {
    loop {
        let left = wait.saturating_sub(since.elapsed()).as_millis();
        match socket.receive(i32::try_from(left).unwrap_or(i32::MAX))? {
            Some((found, data)) if found == sequence => return Ok(Some(data.len())),
            Some(_) => {}
            None => return Ok(None),
        }
    }
}

fn ping_address(tool: &mut Tool, host: &str, address: IpAddr, plan: &Plan) -> hxposix::Result<Times> {
    let socket = EchoSocket::connect(address, plan.hops)?;
    let payload: Vec<u8> = (0..plan.size).map(|i| i as u8).collect();
    let mut times = Times::default();
    println!("PING {host} ({address}): {} data bytes", plan.size);
    while plan.count.is_none_or(|limit| times.sent < limit) {
        let since = Instant::now();
        let sequence = times.sent as u16;
        times.sent += 1;
        let answered = socket
            .send(sequence, &payload)
            .and_then(|()| await_reply(&socket, sequence, since, plan.wait));
        match answered {
            Ok(Some(length)) => {
                let milliseconds = since.elapsed().as_secs_f64() * 1000.0;
                times.add(milliseconds);
                if !plan.quiet {
                    println!(
                        "{} bytes from {address}: icmp_seq={sequence} time={milliseconds:.3} ms",
                        length + 8
                    );
                }
            }
            Ok(None) if !plan.quiet => println!("no answer to icmp_seq={sequence}"),
            Ok(None) => {}
            Err(e) => tool.warn(format!("{host}: {}", e.describe())),
        }
        if plan.count != Some(times.sent) {
            std::thread::sleep(plan.interval.saturating_sub(since.elapsed()));
        }
    }
    Ok(times)
}

pub fn ping(tool: &mut Tool, args: &[String]) -> Status {
    const USAGE: &str = "[-46q] [-c count] [-i seconds] [-m hops] [-s bytes] [-W milliseconds] host";
    let flags = match Flags::parse(args, "46qc:i:m:s:W:") {
        Ok(flags) if flags.operands.len() == 1 => flags,
        _ => return tool.usage(USAGE),
    };
    let Some(plan) = Plan::parse(&flags) else {
        return tool.usage(USAGE);
    };
    let host = &flags.operands[0];
    let suits = |address: &IpAddr| match (flags.has('4'), flags.has('6')) {
        (true, false) => address.is_ipv4(),
        (false, true) => address.is_ipv6(),
        _ => true,
    };
    let found = (host.as_str(), 0).to_socket_addrs().ok();
    let Some(address) = found.and_then(|mut all| all.find(|a| suits(&a.ip()))) else {
        tool.warn(format!("cannot resolve {host}"));
        return UNREACHED;
    };
    match ping_address(tool, host, address.ip(), &plan) {
        Ok(times) => {
            times.print(host);
            match times.received {
                0 => UNREACHED,
                _ => 0,
            }
        }
        Err(e) => {
            tool.warn(format!("{host}: {}", e.describe()));
            UNREACHED
        }
    }
}
