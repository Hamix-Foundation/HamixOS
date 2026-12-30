use nook_ui::Roller;

const MS: u64 = 1_000_000;
const FRAME: u64 = 16 * MS;
const START: u64 = 1_000 * MS;

fn flick(roller: &mut Roller, pixels: i32, steps: u64) -> u64 {
    roller.touch(START);
    let mut now = START;
    for _ in 0..steps {
        now += 10 * MS;
        roller.drag(pixels * 16, now);
        roller.advance(now);
    }
    roller.let_go(true, now);
    now
}

fn run(roller: &mut Roller, mut now: u64) -> (u64, i32, i32) {
    let began = now;
    let (mut least, mut most) = (0, 0);
    while roller.is_moving() {
        now += FRAME;
        roller.advance(now);
        least = least.min(roller.stretch());
        most = most.max(roller.stretch());
        assert!(now - began < 20_000 * MS);
    }
    ((now - began) / MS, least, most)
}

#[test]
fn a_flick_coasts_and_slows_down() {
    let mut roller = Roller::new(0, 100_000, 400);
    let now = flick(&mut roller, 10, 10);
    assert_eq!(roller.place(), 100);
    let (took, least, most) = run(&mut roller, now);
    assert!((380..=430).contains(&roller.place()), "{}", roller.place());
    assert!((800..3_000).contains(&took), "{took}");
    assert_eq!((least, most), (0, 0));
}

#[test]
fn a_resting_finger_does_not_throw() {
    let mut roller = Roller::new(0, 1_000, 400);
    let now = flick(&mut roller, 5, 5);
    roller.touch(now);
    roller.drag(16, now + MS);
    roller.let_go(true, now + 300 * MS);
    roller.advance(now + 300 * MS);
    assert!(!roller.is_moving());
}

#[test]
fn without_inertia_it_stops_at_once() {
    let mut roller = Roller::new(0, 1_000, 400);
    roller.touch(START);
    roller.drag(160, START + MS);
    roller.drag(160, START + 11 * MS);
    roller.let_go(false, START + 12 * MS);
    roller.advance(START + 12 * MS);
    assert!(!roller.is_moving());
    assert_eq!(roller.place(), 20);
}

#[test]
fn pulling_past_the_edge_resists_and_springs_back() {
    let mut roller = Roller::new(0, 1_000, 400);
    let now = flick(&mut roller, -20, 10);
    let pulled = roller.stretch();
    assert!((-110..-60).contains(&pulled), "{pulled}");
    let (took, _, most) = run(&mut roller, now);
    assert_eq!((roller.place(), roller.stretch(), most), (0, 0, 0));
    assert!((200..1_200).contains(&took), "{took}");
}

#[test]
fn a_fast_flick_bounces_at_the_end() {
    let mut roller = Roller::new(900, 1_000, 400);
    roller.touch(START);
    roller.drag(16 * 20, START + 10 * MS);
    roller.drag(16 * 20, START + 20 * MS);
    roller.let_go(true, START + 20 * MS);
    let (_, least, most) = run(&mut roller, START + 20 * MS);
    assert!((20..120).contains(&most), "{most}");
    assert_eq!((least, roller.place(), roller.stretch()), (0, 1_000, 0));
}

#[test]
fn catching_a_stretched_page_keeps_it_in_place() {
    let mut roller = Roller::new(0, 1_000, 400);
    let now = flick(&mut roller, -20, 10);
    let before = roller.stretch();
    roller.touch(now);
    roller.drag(0, now);
    assert!((roller.stretch() - before).abs() <= 1);
}

#[test]
fn wheel_glides_to_the_sum_of_its_steps() {
    let mut roller = Roller::new(0, 1_000, 400);
    roller.glide(60, START);
    roller.advance(START + FRAME);
    roller.glide(60, START + FRAME);
    let (took, ..) = run(&mut roller, START + FRAME);
    assert_eq!(roller.place(), 120);
    assert!(took < 500, "{took}");
    roller.glide(10_000, START);
    run(&mut roller, START + 2_000 * MS);
    assert_eq!(roller.place(), 1_000);
}
