use hxinit_services::config::{BadLine, Defect, Idle, Restart, parse};
use hxinit_services::supervisor::{Action, RESTART_LIMIT, State, Supervisor};

const SECOND: u64 = 1_000_000_000;

fn supervisor(text: &str) -> Supervisor {
    let mut config = parse(text).unwrap();
    assert_eq!(config.drop_defective(), []);
    Supervisor::new(config.services)
}

fn name(s: &Supervisor, index: usize) -> &str {
    &s.units[index].service.name
}

fn start_ready(s: &mut Supervisor, now: u64) -> Vec<String> {
    let mut started = Vec::new();
    while let Some(action) = s.next(now) {
        let Action::Start(i) = action else { panic!("{action:?}") };
        s.started(i, Some(100 + i as u64), now);
        started.push(name(s, i).to_string());
    }
    started
}

const CHAIN: &str = "service web\n command /web\n needs net log\n restart always\n\
    service net\n command /net\n oneshot\nservice log\n command /log\n stop 2\n";

#[test]
fn configuration_is_parsed_and_bad_lines_are_named() {
    let config =
        parse("# system\nservice a\n command /bin/a -x # flag\n terminal\n restart failure\nidle exit\n").unwrap();
    let a = &config.services[0];
    assert_eq!(
        (a.argv.join(" ").as_str(), a.terminal, a.restart),
        ("/bin/a -x", true, Restart::Failure)
    );
    assert_eq!(config.idle, Idle::Exit);
    for (text, line) in [
        ("command /x", 1),
        ("service a\n restart maybe", 2),
        ("service a/b", 1),
        ("service a\n stop 9999", 2),
        ("service a\n\n command", 3),
    ] {
        assert_eq!(parse(text), Err(BadLine(line)), "{text}");
    }
}

#[test]
fn defective_services_are_dropped_and_the_rest_is_ordered() {
    let mut config = parse(
        "service late\n command /l\n needs early\nservice early\n command /e\nservice early\n command /x\n\
         service empty\nservice lost\n command /y\n needs empty\nservice a\n command /a\n needs b\n\
         service b\n command /b\n needs a\nservice self\n command /s\n needs self\n",
    )
    .unwrap();
    let dropped: Vec<_> = config.drop_defective();
    let expected = [
        ("early", Defect::Duplicate),
        ("empty", Defect::NoCommand),
        ("lost", Defect::MissingNeed),
        ("a", Defect::Cycle),
        ("b", Defect::Cycle),
        ("self", Defect::Cycle),
    ];
    assert_eq!(dropped, expected.map(|(n, d)| (n.to_string(), d)));
    let order: Vec<_> = config.services.iter().map(|s| s.name.as_str()).collect();
    assert_eq!(order, ["early", "late"]);
}

#[test]
fn services_start_when_their_needs_are_met() {
    let mut s = supervisor(CHAIN);
    assert_eq!(start_ready(&mut s, 0), ["net", "log"]);
    let net = s.find("net").unwrap();
    s.exited(100 + net as u64, true, 5);
    assert_eq!(s.units[net].state, State::Finished);
    assert_eq!(start_ready(&mut s, 5), ["web"]);
    assert!(!s.is_settled());
}

#[test]
fn a_failed_need_blocks_its_dependents() {
    let mut s = supervisor(CHAIN);
    start_ready(&mut s, 0);
    let (net, log) = (s.find("net").unwrap(), s.find("log").unwrap());
    s.exited(100 + net as u64, false, 5);
    assert_eq!(start_ready(&mut s, 5), [] as [&str; 0]);
    s.exited(100 + log as u64, true, 5);
    assert!(s.is_settled());
    s.start(s.find("web").unwrap());
    assert_eq!(start_ready(&mut s, 6), ["net"]);
}

#[test]
fn restarts_back_off_and_stop_at_the_limit() {
    let mut s = supervisor("service f\n command /f\n restart failure\n");
    let mut now = 0;
    let mut waits = Vec::new();
    for run in 1..=RESTART_LIMIT {
        assert_eq!(start_ready(&mut s, now).len(), 1);
        let ended = s.exited(100, false, now).unwrap();
        assert_eq!(ended.gave_up, run == RESTART_LIMIT);
        if let Some(at) = s.deadline() {
            waits.push((at - now) * 10 / SECOND);
            now = at;
        }
    }
    assert_eq!(waits, [0, 1, 2, 4, 8]);
    assert_eq!(s.units[0].state, State::Failed);
    s.start(0);
    start_ready(&mut s, now);
    s.exited(100, false, now + 10 * SECOND);
    assert_eq!(s.deadline(), Some(now + 10 * SECOND));
    start_ready(&mut s, now + 10 * SECOND);
    s.exited(100, true, now + 20 * SECOND);
    assert_eq!(s.units[0].state, State::Finished);
}

#[test]
fn stopping_goes_from_dependents_to_needs_and_kills_the_stubborn() {
    let mut s = supervisor(CHAIN);
    start_ready(&mut s, 0);
    let [web, net, log] = ["web", "net", "log"].map(|n| s.find(n).unwrap());
    s.exited(100 + net as u64, true, 0);
    start_ready(&mut s, 0);
    let pid = |i: usize| 100 + i as u64;
    s.stop_all();
    assert_eq!(s.next(SECOND), Some(Action::Terminate(pid(web))));
    assert_eq!(s.next(SECOND), None);
    assert_eq!(s.deadline(), Some(6 * SECOND));
    assert_eq!(s.next(6 * SECOND), Some(Action::Kill(pid(web))));
    assert_eq!(s.next(7 * SECOND), None);
    s.exited(pid(web), false, 7 * SECOND);
    assert_eq!(s.next(7 * SECOND), Some(Action::Terminate(pid(log))));
    s.exited(pid(log), false, 7 * SECOND);
    assert_eq!(s.next(7 * SECOND), None);
    assert!(s.is_settled() && !s.any_alive());
}

#[test]
fn restarting_a_need_restarts_what_depends_on_it() {
    let mut s = supervisor(CHAIN);
    start_ready(&mut s, 0);
    let [web, net, log] = ["web", "net", "log"].map(|n| s.find(n).unwrap());
    let pid = |i: usize| 100 + i as u64;
    s.exited(pid(net), true, 0);
    start_ready(&mut s, 0);
    s.restart(log);
    assert_eq!(s.next(1), Some(Action::Terminate(pid(web))));
    s.exited(pid(web), false, 2);
    assert_eq!(s.next(2), Some(Action::Terminate(pid(log))));
    s.exited(pid(log), false, 3);
    assert_eq!(start_ready(&mut s, 3), ["log", "web"]);
    s.stop(log);
    assert_eq!(s.next(4), Some(Action::Terminate(pid(web))));
    s.start(web);
    s.exited(pid(web), false, 5);
    assert_eq!(start_ready(&mut s, 5), ["web"]);
}
