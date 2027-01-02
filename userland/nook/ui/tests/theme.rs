use hxdraw::{Axis, Color, ImageMut, Rect};
use nook_ui::css::{self, Combinator};
use nook_ui::style::{Fill, Ramp, Stop};
use nook_ui::{DEFAULT_THEME, Element, Face, Fonts, Key, NodeId, ROOT, Response, Spec, State, Style, Theme, Ui, icons};

fn element<'a>(tag: &'a str, classes: &'a [&'a str], state: State) -> Element<'a> {
    Element {
        tag,
        id: None,
        classes,
        state,
    }
}

#[test]
fn selectors_parse_with_combinators_and_reject_unknown_syntax() {
    let sheet = css::parse("window > .a b:hover, #x.y { color: red } input[type=text] { color: blue } a + b {}");
    assert_eq!(sheet.rules.len(), 1);
    let selectors = &sheet.rules[0].selectors;
    assert_eq!(selectors.len(), 2);
    let first = &selectors[0];
    assert_eq!(first.subject.tag.as_deref(), Some("b"));
    assert_eq!(first.ancestors[0].0, Combinator::Descendant);
    assert_eq!(first.ancestors[0].1.classes, ["a"]);
    assert_eq!(first.ancestors[1].0, Combinator::Child);
    assert_eq!(first.ancestors[1].1.tag.as_deref(), Some("window"));
    assert_eq!(first.specificity(), (1 << 8) * 2 + 2);
    assert_eq!(selectors[1].specificity(), (1 << 16) + (1 << 8));
}

#[test]
fn comments_strings_and_at_rules_are_skipped() {
    let sheet = css::parse(
        "/* a } */ @media (max-width: 800px) { .x { color: red } } @import url(\"base.css\"); \
         label { font: 600 20px/1.4 \"Fira Sans; x\", sans-serif; }",
    );
    assert_eq!(sheet.imports, ["base.css"]);
    assert_eq!(sheet.rules.len(), 1);
    assert_eq!(sheet.rules[0].declarations.len(), 1);
}

#[test]
fn cascade_resolves_variables_specificity_and_inheritance() {
    let theme = Theme::parse(
        ":root { --fg: #102030; --line: var(--fg); color: var(--fg); font-size: 20px }
         button { border: 1px solid var(--line); background: linear-gradient(#fff, #000); padding: 4px 10px }
         button.primary { border-color: red !important }
         .primary { border-color: blue }
         button:hover { background: var(--missing, #0003) }",
    );
    let root = theme.style(&[element("window", &[], State::empty())], &Style::default());
    assert_eq!(root.color, Color::rgb(0x10, 0x20, 0x30));
    assert_eq!(root.font_size, 20);
    let path = [
        element("window", &[], State::empty()),
        element("button", &["primary"], State::empty()),
    ];
    let button = theme.style(&path, &root);
    assert_eq!(button.color, root.color);
    assert_eq!(button.borders.top.width, 1);
    assert_eq!(button.borders.left.color, Color::rgb(0xff, 0, 0));
    assert_eq!(button.padding.left, 10);
    assert_eq!(
        button.fill,
        Fill::Gradient {
            ramp: ramp(&[(0, Color::WHITE), (256, Color::BLACK)]),
            axis: Axis::Vertical
        }
    );
    let hovered = [
        element("window", &[], State::empty()),
        element("button", &[], State::HOVER),
    ];
    assert_eq!(
        theme.style(&hovered, &root).fill,
        Fill::Solid(Color::rgba(0, 0, 0, 0x33))
    );
}

#[test]
fn shadows_and_colours_parse_like_the_owner_theme() {
    let theme = Theme::parse("a { box-shadow: inset 0 1px #fff, 0 3px 10px #0005; color: rgba(255, 0, 0, 50%) }");
    let style = theme.style(&[element("a", &[], State::empty())], &Style::default());
    assert_eq!(style.shadows.len(), 2);
    assert!(style.shadows[0].inset);
    assert_eq!((style.shadows[1].dy, style.shadows[1].blur), (3, 10));
    assert_eq!(style.shadows[1].color, Color::rgba(0, 0, 0, 0x55));
    assert_eq!(style.color, Color::rgba(255, 0, 0, 128));
}

#[test]
fn imports_load_relative_files_and_later_rules_win() {
    let mut read = |path: &str| match path {
        "/themes/Dark/nook.css" => Some(String::from("@import \"../Base/nook.css\"; :root { --bg: #000 }")),
        "/themes/Base/nook.css" => Some(String::from(":root { --bg: #fff } window { background: var(--bg) }")),
        _ => None,
    };
    let theme = Theme::load("/themes/Dark/nook.css", &mut read).unwrap();
    let style = theme.style(&[element("window", &[], State::empty())], &Style::default());
    assert_eq!(style.fill, Fill::Solid(Color::BLACK));
    let mut cyclic = |_: &str| Some(String::from("@import \"self.css\";"));
    assert!(Theme::load("/self.css", &mut cyclic).is_err());
}

#[test]
fn shipped_theme_parses_completely() {
    let theme = Theme::parse(DEFAULT_THEME);
    assert!(theme.rules() > 20);
    let root = theme.style(&[element("window", &["welcome"], State::empty())], &Style::default());
    assert_eq!(root.fill, Fill::Solid(Color::rgb(0xd9, 0xd9, 0xd5)));
    let path = [
        element("window", &[], State::empty()),
        element("button", &["primary"], State::FOCUS_VISIBLE),
    ];
    let button = theme.style(&path, &root);
    assert_eq!(button.outline.width, 2);
    assert_eq!(button.min_height, 30);
    assert_eq!(button.borders.top.color, Color::rgb(0x3e, 0x41, 0x45));
}

fn second(ui: &Ui, list: NodeId) -> NodeId {
    ui.children(list)[1]
}

fn welcome() -> (Ui, NodeId, NodeId, NodeId, NodeId) {
    let mut ui = Ui::new(
        Theme::parse(DEFAULT_THEME),
        Fonts::bitmap_only().unwrap(),
        Spec::new("window"),
    );
    let body = ui.add(ROOT, Spec::new("box").row().grow(1));
    let list = ui.add(body, Spec::new("list").scroll().grow(1));
    let first = ui.add(list, Spec::item("English").checked(true));
    for _ in 0..20 {
        ui.add(list, Spec::item("Other"));
    }
    let footer = ui.add(ROOT, Spec::new("box").row().class("footer"));
    ui.add(footer, Spec::new("box").grow(1));
    let install = ui.add(footer, Spec::button("Install").disabled(true));
    let try_it = ui.add(footer, Spec::button("Try").class("primary"));
    let _ = install;
    (ui, list, first, try_it, footer)
}

#[test]
fn layout_paint_and_events_follow_the_tree() {
    let (mut ui, list, first, try_it, footer) = welcome();
    let mut pixels = vec![0u32; 400 * 300];
    let mut image = ImageMut::new(&mut pixels, 400, 300, 400).unwrap();
    ui.render(&mut image, Rect::sized(400, 300));
    let button = ui.frame(try_it);
    assert_eq!(button.x + button.width as i32, 400 - 1 - 14);
    assert!(button.height >= 30);
    assert!(ui.frame(footer).y > ui.frame(list).y);
    assert_eq!(ui.frame(first).height, 30);
    assert_ne!(pixels[150 * 400 + 200], 0);
    ui.press(button.x + 4, button.y + 4);
    assert_eq!(ui.release(), Some(Response::Clicked(try_it)));
    let list_frame = ui.frame(list);
    ui.press(list_frame.x + 20, list_frame.y + 20);
    assert_eq!(ui.release(), Some(Response::Selected(first)));
    let before = ui.frame(first).y;
    ui.wheel(-1);
    let mut image = ImageMut::new(&mut pixels, 400, 300, 400).unwrap();
    ui.render(&mut image, Rect::sized(400, 300));
    assert!(ui.frame(first).y < before);
    assert!(matches!(ui.key(Key::Down, false), Some(Response::Selected(n)) if n == second(&ui, list)));
    assert!(ui.is_checked(second(&ui, list)) && !ui.is_checked(first));
    assert_eq!(ui.key(Key::Tab, false), None);
    assert_eq!(ui.key(Key::Enter, false), Some(Response::Clicked(try_it)));
    assert_eq!(ui.key(Key::Ctrl('s'), false), Some(Response::Command('s')));
}

fn noto() -> Fonts {
    let sans: &'static [u8] = include_bytes!("../../../font/fonts/noto/NotoSans-Regular.ttf");
    let mono: &'static [u8] = include_bytes!("../../../font/fonts/noto/NotoSansMono-Regular.ttf");
    Fonts::new(Face::parse(sans), None, Face::parse(mono)).unwrap()
}

#[test]
fn editor_edits_text_and_follows_the_caret() {
    let mut ui = Ui::new(Theme::parse(DEFAULT_THEME), noto(), Spec::new("window"));
    let editor = ui.add(ROOT, Spec::editor("ab").grow(1));
    ui.focus(editor);
    let mut pixels = vec![0u32; 300 * 120];
    let mut image = ImageMut::new(&mut pixels, 300, 120, 300).unwrap();
    ui.render(&mut image, Rect::sized(300, 120));
    ui.press(250, 60);
    assert_eq!(ui.key(Key::Char('c'), false), Some(Response::Changed(editor)));
    assert_eq!(ui.text(editor), "abc");
    ui.key(Key::Left, false);
    ui.key(Key::Backspace, false);
    assert_eq!(ui.text(editor), "ac");
    ui.key(Key::Enter, false);
    ui.key(Key::Char('x'), false);
    assert_eq!(ui.text(editor), "a\nxc");
    ui.key(Key::Up, false);
    ui.key(Key::End, false);
    ui.key(Key::Char('!'), false);
    assert_eq!(ui.text(editor), "a!\nxc");
    for _ in 0..30 {
        ui.key(Key::End, false);
        ui.key(Key::Enter, false);
    }
    let mut image = ImageMut::new(&mut pixels, 300, 120, 300).unwrap();
    ui.render(&mut image, Rect::sized(300, 120));
    assert!(ui.text(editor).lines().count() > 30);
    assert!(pixels.iter().any(|&p| p != pixels[0]));
}

#[test]
fn vector_text_and_icons_render() {
    let mut ui = Ui::new(Theme::parse(DEFAULT_THEME), noto(), Spec::new("window"));
    let label = ui.add(ROOT, Spec::label("Hamix").icon(&icons::NEW));
    let logo = ui.add(ROOT, Spec::image(&icons::LOGO));
    let mut pixels = vec![0u32; 200 * 100];
    let mut image = ImageMut::new(&mut pixels, 200, 100, 200).unwrap();
    ui.render(&mut image, Rect::sized(200, 100));
    let frame = ui.frame(label);
    assert!(frame.height >= 18);
    let background = pixels[99 * 200 + 199];
    let inked = |r: Rect| {
        (r.y..r.y + r.height as i32)
            .flat_map(|y| (r.x..r.x + r.width as i32).map(move |x| (x, y)))
            .filter(|&(x, y)| pixels[(y * 200 + x) as usize] != background)
            .count()
    };
    assert!(inked(frame) > 40);
    assert!(inked(ui.frame(logo)) > 20);
    assert!(icons::trace(&mut hxdraw::Path::default(), "M7 7l10 10").is_some());
    assert!(icons::trace(&mut hxdraw::Path::default(), "M7 7 X").is_none());
}

#[test]
fn backdrop_restyles_the_frame() {
    let theme = Theme::parse(DEFAULT_THEME);
    let root = Style::default();
    let focused = theme.style(&[element("window", &[], State::empty())], &root);
    let backdrop = theme.style(&[element("window", &[], State::BACKDROP)], &root);
    assert_ne!(focused.shadows, backdrop.shadows);
    let mono = theme.style(
        &[
            element("window", &[], State::empty()),
            element("textview", &[], State::empty()),
        ],
        &root,
    );
    assert!(mono.mono);
}

#[test]
fn desktop_entries_follow_the_specification() {
    use nook_ui::desktop::{EntryError, parse, split_exec};
    let text = "# comment\n[Desktop Entry]\nType=Application\nName=Notepad\nName[uk]=Блокнот\n\
                Exec=nook-notepad \"--line=1\" %f\nIcon=nook-notepad\nCategories=Utility;TextEditor;\n\
                Keywords=text;notes;\n[Desktop Action New]\nName=Other\n";
    let entry = parse("nook-notepad.desktop", text).unwrap();
    assert_eq!(entry.name, "Notepad");
    assert_eq!(entry.exec, ["nook-notepad", "--line=1"]);
    assert_eq!(entry.categories, ["Utility", "TextEditor"]);
    assert!(entry.is_named("note") && !entry.is_named("text"));
    assert!(entry.matches("NOTE") && entry.matches("text") && !entry.matches("zz"));
    assert_eq!(
        split_exec("\"/opt/my app\" %U --x=%%"),
        Ok(vec!["/opt/my app".into(), "--x=%".into()])
    );
    assert_eq!(split_exec("a $HOME"), Err(EntryError::BadExec));
    let hidden = parse(
        "a.desktop",
        "[Desktop Entry]\nType=Application\nName=A\nExec=a\nOnlyShowIn=GNOME;\n",
    );
    assert!(hidden.unwrap().hidden);
    assert_eq!(
        parse("l.desktop", "[Desktop Entry]\nType=Link\nName=L\n"),
        Err(EntryError::NotApplication)
    );
}

#[test]
fn svg_icons_render_strokes_fills_and_opacity() {
    let layers = nook_ui::svg::render(&icons::LOGO.svg, 64).unwrap();
    assert_eq!(layers.len(), 2);
    assert_eq!(layers[1].alpha, 140);
    let source = "<svg viewBox=\"0 0 24 24\" fill=\"none\" stroke=\"currentColor\" stroke-width=\"2\">\
                  <!-- x --><g stroke=\"#ff0000\"><rect x=\"4\" y=\"4\" width=\"16\" height=\"16\" rx=\"3\"/></g>\
                  <circle cx=\"12\" cy=\"12\" r=\"2\" fill=\"currentColor\" stroke=\"none\"/></svg>";
    let layers = nook_ui::svg::render(source, 24).unwrap();
    assert_eq!(layers.len(), 2);
    assert!(matches!(layers[0].paint, nook_ui::svg::Paint::Solid(_)));
    assert_eq!(layers[1].paint, nook_ui::svg::Paint::Current);
    assert!(nook_ui::svg::render("<g/>", 24).is_err());
}

#[test]
fn shipped_theme_underlines_the_focused_task() {
    let theme = Theme::parse(DEFAULT_THEME);
    let root = theme.style(&[element("window", &[], State::empty())], &Style::default());
    let task = |state| {
        let path = [
            element("window", &[], State::empty()),
            element("panel", &[], State::empty()),
            element("box", &["tasks"], State::empty()),
            element("button", &["task"], state),
        ];
        theme.style(&path, &root)
    };
    let (idle, focused) = (task(State::empty()), task(State::CHECKED));
    assert_eq!(focused.borders.bottom.width, idle.borders.bottom.width);
    assert_ne!(focused.borders.bottom.color, idle.borders.bottom.color);
}

fn ramp(stops: &[(u32, Color)]) -> Ramp {
    let stops: Vec<Stop> = stops.iter().map(|&(at, color)| Stop { at, color }).collect();
    Ramp::new(&stops).unwrap()
}

#[test]
fn gradients_take_several_stops_and_every_side() {
    let fill_of = |value: &str| {
        let theme = Theme::parse(&format!("a {{ background: linear-gradient({value}) }}"));
        theme
            .style(&[element("a", &[], State::empty())], &Style::default())
            .fill
    };
    let (white, black, red) = (Color::WHITE, Color::BLACK, Color::rgb(0xff, 0, 0));
    let down = ramp(&[(0, white), (64, red), (256, black)]);
    let axis = Axis::Vertical;
    assert_eq!(fill_of("white, red 25%, black"), Fill::Gradient { ramp: down, axis });
    assert_eq!(
        fill_of("to left, white, black"),
        Fill::Gradient {
            ramp: ramp(&[(0, black), (256, white)]),
            axis: Axis::Horizontal
        }
    );
    assert_eq!(down.at(0), white);
    assert_eq!(down.at(64), red);
    assert_eq!(down.at(256), black);
    assert_eq!(down.at(160), red.mix(black, 128));
    assert_eq!(down.mix(&Ramp::solid(black), 256).at(0), black);
    for broken in ["", "white, sand", "white 90%, black 10%", "white 10% 20%, black"] {
        assert_eq!(fill_of(broken), Fill::None, "{broken}");
    }
}

#[test]
fn themes_reorder_and_stretch_children() {
    let css = "row { min-width: 90px } a { order: 2; flex-grow: 1 } b { order: -1 } a, b, c { min-width: 10px }";
    let mut ui = Ui::new(Theme::parse(css), Fonts::bitmap_only().unwrap(), Spec::new("row").row());
    let [a, b, c] = ["a", "b", "c"].map(|tag| ui.add(ROOT, Spec::new(tag)));
    let mut pixels = vec![0; 90 * 10];
    let mut image = ImageMut::new(&mut pixels, 90, 10, 90).unwrap();
    ui.render(&mut image, Rect::sized(90, 10));
    let place = |id| (ui.frame(id).x, ui.frame(id).width);
    assert_eq!([b, c, a].map(place), [(0, 10), (10, 10), (20, 70)]);
}

#[test]
fn letter_spacing_widens_text() {
    let fonts = noto();
    let width = |css: &str| {
        let style = Theme::parse(css).style(&[element("a", &[], State::empty())], &Style::default());
        nook_ui::fonts::Text::of(&fonts, &style, "abcd").width_of("abcd")
    };
    let plain = width("a { font-size: 10px }");
    assert_eq!(width("a { font-size: 10px; letter-spacing: 0.1em }"), plain + 4);
    assert_eq!(width("a { font-size: 10px; letter-spacing: 2px }"), plain + 8);
    assert_eq!(width("a { font-size: 10px; letter-spacing: wide }"), plain);
}

#[test]
fn radii_mixing_and_reversed_rows_parse() {
    let theme = Theme::parse(
        "a { border-radius: 4px 8px; flex-direction: row-reverse; \
         background: color-mix(in srgb, #ffffff 25%, #000000) } \
         b { border-radius: 6px; border-top-left-radius: 0; color: color-mix(in srgb, #ff0000, transparent) }",
    );
    let a = theme.style(&[element("a", &[], State::empty())], &Style::default());
    assert_eq!((a.radii.top_left, a.radii.top_right, a.radii.bottom_right), (4, 8, 4));
    assert!(a.reversed);
    assert_eq!(a.fill, Fill::Solid(Color::rgb(0x40, 0x40, 0x40)));
    let b = theme.style(&[element("b", &[], State::empty())], &Style::default());
    assert_eq!((b.radii.top_left, b.radii.top_right), (0, 6));
    assert_eq!(b.color, Color::rgba(0xff, 0, 0, 0x80));
}

#[test]
fn themes_scale_text_and_density_through_variables() {
    let theme = Theme::parse(
        ":root { --text-scale: 130; --density: 75; font-size: 10px } \
         button { padding: 8px; gap: 4px; min-height: 40px } label { font-size: 20px }",
    );
    let root = theme.style(&[element("window", &[], State::empty())], &Style::default());
    assert_eq!(root.font_size, 13);
    let path = [
        element("window", &[], State::empty()),
        element("button", &[], State::empty()),
    ];
    let button = theme.style(&path, &root);
    assert_eq!((button.padding.top, button.gap, button.min_height), (6, 3, 30));
    assert_eq!(button.font_size, 13);
    let label = theme.style(
        &[
            element("window", &[], State::empty()),
            element("label", &[], State::empty()),
        ],
        &root,
    );
    assert_eq!(label.font_size, 26);
}

fn luma(c: Color) -> u32 {
    (c.0 >> 16 & 0xff) * 3 + (c.0 >> 8 & 0xff) * 6 + (c.0 & 0xff)
}

#[test]
fn shipped_popup_items_highlight_clearly_on_hover() {
    let theme = Theme::parse(DEFAULT_THEME);
    let popup = theme.style(&[element("popup", &[], State::empty())], &Style::default());
    assert!(popup.radii.top_left > 0);
    let hovered = theme.style(
        &[
            element("popup", &[], State::empty()),
            element("button", &["menu-item"], State::HOVER),
        ],
        &popup,
    );
    let Fill::Gradient { ramp, .. } = hovered.fill else {
        panic!("hovered menu item has no gradient background");
    };
    let Fill::Solid(paper) = popup.fill else {
        panic!("popup has no solid background");
    };
    for background in ramp.stops().iter().map(|stop| stop.color) {
        assert!(luma(paper).abs_diff(luma(background)) > 1000);
        assert!(luma(hovered.color).abs_diff(luma(background)) > 1000);
    }
}

#[test]
fn every_shipped_theme_loads_with_a_rendering_preview() {
    let base = include_str!("../../themes/Nook/nook.css");
    let shipped = [
        ("Nook", base, include_str!("../../themes/Nook/preview.svg")),
        (
            "Nook-Dark",
            include_str!("../../themes/Nook-Dark/nook.css"),
            include_str!("../../themes/Nook-Dark/preview.svg"),
        ),
        (
            "Nook-Walnut",
            include_str!("../../themes/Nook-Walnut/nook.css"),
            include_str!("../../themes/Nook-Walnut/preview.svg"),
        ),
        (
            "Nook-Walnut-Light",
            include_str!("../../themes/Nook-Walnut-Light/nook.css"),
            include_str!("../../themes/Nook-Walnut-Light/preview.svg"),
        ),
        (
            "Nook-Slate",
            include_str!("../../themes/Nook-Slate/nook.css"),
            include_str!("../../themes/Nook-Slate/preview.svg"),
        ),
        (
            "Nook-Paper",
            include_str!("../../themes/Nook-Paper/nook.css"),
            include_str!("../../themes/Nook-Paper/preview.svg"),
        ),
    ];
    for (name, _, preview) in shipped {
        let mut read = |path: &str| {
            let id = path.strip_prefix("/themes/")?.strip_suffix("/nook.css")?;
            let (_, css, _) = shipped.iter().find(|(name, ..)| *name == id)?;
            Some(String::from(*css))
        };
        let theme = Theme::load(&format!("/themes/{name}/nook.css"), &mut read).unwrap();
        let window = theme.style(&[element("window", &[], State::empty())], &Style::default());
        let Fill::Solid(paper) = window.fill else {
            panic!("{name} has no solid window background");
        };
        let clock = theme.style(
            &[
                element("panel", &[], State::empty()),
                element("label", &["clock"], State::empty()),
            ],
            &theme.style(&[element("panel", &[], State::empty())], &window),
        );
        let panel = theme.style(&[element("panel", &[], State::empty())], &window);
        let Fill::Solid(bar) = panel.fill else {
            panic!("{name} has no solid panel background");
        };
        assert!(luma(window.color).abs_diff(luma(paper)) > 1000, "{name} window text");
        assert!(luma(clock.color).abs_diff(luma(bar)) > 1000, "{name} clock");
        let layers = nook_ui::svg::render(preview, 160).unwrap();
        assert!(layers.len() > 20, "{name} preview has {} layers", layers.len());
    }
}

#[test]
fn wave_files_parse_and_reject_bad_input() {
    use nook_ui::wav::{WavError, parse};
    let shipped = include_bytes!("../../sounds/startup.wav");
    let clip = parse(shipped).unwrap();
    assert_eq!((clip.channels, clip.rate), (2, 44_100));
    assert_eq!(clip.samples.len() % 4, 0);
    assert!(clip.samples.len() > 44_100 * 4 * 3);
    assert_eq!(parse(b"RIFF\0\0\0\0WAVE"), Err(WavError::Truncated));
    assert_eq!(parse(b"nonsense"), Err(WavError::NotWave));
    let mut cut = shipped[..60].to_vec();
    cut[20] = 3;
    assert_eq!(parse(&cut), Err(WavError::Unsupported));
    let mut short = shipped[..47].to_vec();
    short[40..44].copy_from_slice(&1000u32.to_le_bytes());
    assert_eq!(parse(&short).unwrap().samples, 44..44);
}

#[test]
fn icons_take_their_own_colour_without_passing_it_on() {
    let theme = Theme::parse(DEFAULT_THEME);
    let list = [element("list", &["files"], State::empty())];
    let row = |state| [list[0], element("item", &["file", "folder"], state)];
    let parent = theme.style(&[element("window", &[], State::empty())], &Style::default());
    let folder = theme.style(&row(State::empty()), &parent);
    assert!(folder.icon_color.is_some_and(|c| c != folder.color));
    let selected = theme.style(&row(State::CHECKED), &parent);
    assert_eq!(selected.icon_color, Some(selected.color));
    assert_eq!(Style::inherit(&folder).icon_color, None);
}

#[test]
fn uppercase_text_is_measured_and_inherited() {
    let theme = Theme::parse(":root { text-transform: uppercase } label { text-transform: none }");
    let root = theme.style(&[element("window", &[], State::empty())], &Style::default());
    let path = [
        element("window", &[], State::empty()),
        element("label", &[], State::empty()),
    ];
    assert!(root.uppercase && !theme.style(&path, &root).uppercase);
    let mut ui = Ui::new(
        Theme::parse("label.loud { text-transform: uppercase }"),
        noto(),
        Spec::new("window"),
    );
    let row = ui.add(ROOT, Spec::new("box").row());
    let plain = ui.add(row, Spec::label("theme"));
    let loud = ui.add(row, Spec::label("theme").class("loud"));
    let mut pixels = vec![0u32; 200 * 40];
    let mut image = ImageMut::new(&mut pixels, 200, 40, 200).unwrap();
    ui.render(&mut image, Rect::sized(200, 40));
    assert!(ui.frame(loud).width > ui.frame(plain).width);
}
