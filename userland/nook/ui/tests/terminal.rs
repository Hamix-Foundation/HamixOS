use nook_ui::Key;
use nook_ui::terminal::{
    MouseAction, MouseButton, MouseEvent, MouseTracking, Position, Shade, Terminal, key_bytes, palette,
};

fn text(t: &Terminal, row: usize) -> String {
    let line: String = t.line(row).iter().map(|c| c.ch).collect();
    String::from(line.trim_end())
}

#[test]
fn prints_and_wraps() {
    let mut t = Terminal::new(4, 5);
    t.feed(b"hello world\r\n");
    assert_eq!(text(&t, 0), "hello");
    assert_eq!(text(&t, 1), " worl");
    assert_eq!(text(&t, 2), "d");
    t.feed("ґанок".as_bytes());
    assert_eq!(text(&t, 3), "ґанок");
}

#[test]
fn scrolls_into_history() {
    let mut t = Terminal::new(2, 10);
    t.feed(b"one\r\ntwo\r\nthree");
    assert_eq!(text(&t, 0), "two");
    assert_eq!(text(&t, 1), "three");
    assert_eq!(t.history(), 1);
    t.scroll_view(5);
    assert_eq!(t.view(), 1);
    assert_eq!(text(&t, 0), "one");
    assert_eq!(t.cursor(), None);
    t.feed(b"!");
    assert_eq!(t.view(), 0);
}

#[test]
fn cursor_movement_and_erase() {
    let mut t = Terminal::new(4, 10);
    t.feed(b"abcdefghij\x1b[2;3Hxy\x1b[1;5H\x1b[K");
    assert_eq!(text(&t, 0), "abcd");
    assert_eq!(text(&t, 1), "  xy");
    t.feed(b"\x1b[2J\x1b[H");
    assert_eq!(text(&t, 1), "");
    assert_eq!(t.cursor(), Some(Position { row: 0, column: 0 }));
    t.feed(b"12345\x1b[3D\x1b[2P");
    assert_eq!(text(&t, 0), "125");
    t.feed(b"\x1b[2@");
    assert_eq!(text(&t, 0), "12  5");
}

#[test]
fn colours_and_attributes() {
    let mut t = Terminal::new(1, 10);
    t.feed(b"\x1b[1;31ma\x1b[38;5;200mb\x1b[48;2;1;2;3mc\x1b[0md");
    let line = t.line(0);
    assert!(line[0].attributes.bold);
    assert_eq!(line[0].attributes.foreground, Shade::Indexed(1));
    assert_eq!(line[1].attributes.foreground, Shade::Indexed(200));
    assert_eq!(line[2].attributes.background, Shade::Rgb(1, 2, 3));
    assert_eq!(line[3].attributes, Default::default());
    assert_eq!(palette(16), (0, 0, 0));
    assert_eq!(palette(231), (255, 255, 255));
}

#[test]
fn scroll_region_and_lines() {
    let mut t = Terminal::new(4, 5);
    t.feed(b"a\r\nb\r\nc\r\nd\x1b[2;3r\x1b[3;1H\n");
    assert_eq!(
        [text(&t, 0), text(&t, 1), text(&t, 2), text(&t, 3)],
        ["a", "c", "", "d"]
    );
    t.feed(b"\x1b[2;1H\x1b[L");
    assert_eq!([text(&t, 1), text(&t, 2)], ["", "c"]);
    t.feed(b"\x1b[M");
    assert_eq!([text(&t, 1), text(&t, 2), text(&t, 3)], ["c", "", "d"]);
    t.feed(b"\x1b[r\x1bM");
    assert_eq!(text(&t, 1), "a");
}

#[test]
fn alternate_screen_and_title() {
    let mut t = Terminal::new(2, 8);
    t.feed(b"shell");
    t.feed(b"\x1b[?1049h\x1b[Hvi\x1b]2;editor\x07");
    assert!(t.alternate_screen());
    assert_eq!(text(&t, 0), "vi");
    assert_eq!(t.title(), Some("editor"));
    t.feed(b"\x1b[?1049l");
    assert_eq!(text(&t, 0), "shell");
    assert_eq!(t.cursor(), Some(Position { row: 0, column: 5 }));
    t.feed(b"\x1b]0;both\x1b\\");
    assert_eq!(t.title(), Some("both"));
}

#[test]
fn replies_and_modes() {
    let mut t = Terminal::new(5, 5);
    t.feed(b"\x1b[3;4H\x1b[6n\x1b[c\x1b[?25l\x1b[?1h");
    assert_eq!(t.take_replies(), b"\x1b[3;4R\x1b[?6c");
    assert_eq!(t.cursor(), None);
    assert!(t.application_cursor());
    let mut out = Vec::new();
    key_bytes(Key::Up, t.application_cursor(), &mut out);
    key_bytes(Key::Ctrl('c'), false, &mut out);
    key_bytes(Key::Enter, false, &mut out);
    key_bytes(Key::Char('ї'), false, &mut out);
    assert_eq!(out, "\x1bOA\x03\rї".as_bytes());
}

#[test]
fn resize_keeps_the_cursor_line() {
    let mut t = Terminal::new(4, 6);
    t.feed(b"1\r\n2\r\n3\r\n4");
    t.resize(2, 3);
    assert_eq!([text(&t, 0), text(&t, 1)], ["3", "4"]);
    assert_eq!(t.history(), 2);
    t.resize(3, 8);
    assert_eq!(t.size(), (3, 8));
    t.feed(b"\x1b[999;999H\x1b[6n");
    assert_eq!(t.take_replies(), b"\x1b[3;8R");
}

#[test]
fn garbage_does_not_panic() {
    let mut t = Terminal::new(3, 4);
    let mut seed = 0x1234_5678u32;
    let bytes: Vec<u8> = (0..20000)
        .map(|_| {
            seed ^= seed << 13;
            seed ^= seed >> 17;
            seed ^= seed << 5;
            match seed % 5 {
                0 => 0x1b,
                1 => b'[',
                2 => b';',
                _ => (seed >> 8) as u8,
            }
        })
        .collect();
    t.feed(&bytes);
    t.resize(1, 1);
    t.feed(&bytes);
}

fn click(action: MouseAction, button: MouseButton, row: usize, column: usize) -> MouseEvent {
    MouseEvent {
        action,
        button,
        row,
        column,
        shift: false,
        control: false,
    }
}

#[test]
fn mouse_is_reported_only_when_tracking() {
    let mut t = Terminal::new(24, 80);
    let press = click(MouseAction::Press, MouseButton::Left, 2, 4);
    assert_eq!(t.encode_mouse(press), None);
    t.feed(b"\x1b[?1000h");
    assert_eq!(t.encode_mouse(press), Some(vec![0x1b, b'[', b'M', 32, 37, 35]));
    t.feed(b"\x1b[?1006h");
    assert_eq!(t.encode_mouse(press).as_deref(), Some(&b"\x1b[<0;5;3M"[..]));
    let release = click(MouseAction::Release, MouseButton::Left, 2, 4);
    assert_eq!(t.encode_mouse(release).as_deref(), Some(&b"\x1b[<0;5;3m"[..]));
    let wheel = click(MouseAction::Press, MouseButton::WheelDown, 0, 0);
    assert_eq!(t.encode_mouse(wheel).as_deref(), Some(&b"\x1b[<65;1;1M"[..]));
    let drag = click(MouseAction::Move, MouseButton::Left, 0, 0);
    assert_eq!(t.encode_mouse(drag), None);
    t.feed(b"\x1b[?1002h");
    assert_eq!(t.encode_mouse(drag).as_deref(), Some(&b"\x1b[<32;1;1M"[..]));
    t.feed(b"\x1b[?1002l");
    assert_eq!(t.mouse_tracking(), MouseTracking::Off);
}
