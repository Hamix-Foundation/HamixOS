use std::time::{Duration, Instant};

use hxweb_wire::{Command, Key, Modifiers, Pointer, Reply, Report, Request, Response, Url};
use nook_scene::Typefaces;

use crate::layout::{Bounds, Fonts, Kind};
use crate::{Medium, Page, Tab};

fn fonts() -> &'static Fonts {
    let faces = Typefaces::parse(
        include_bytes!("../../../font/fonts/noto/NotoSans-Regular.ttf"),
        include_bytes!("../../../font/fonts/noto/NotoSans-Bold.ttf"),
        include_bytes!("../../../font/fonts/noto/NotoSansMono-Regular.ttf"),
    );
    Box::leak(Box::new(faces.expect("fonts")))
}

fn page(html: &str) -> Page {
    let medium = Medium {
        width: 800.0,
        height: 600.0,
        dark: false,
    };
    let url = Url::parse("https://example.com/").expect("url");
    let mut page = Page::new(url, html, medium, fonts(), false);
    page.update();
    page
}

fn by_id(page: &Page, id: &str) -> Bounds {
    page.document.by_id(id).and_then(|n| page.bounds(n)).expect("laid out")
}

fn text(page: &Page, wanted: &str) -> Bounds {
    let found = page
        .frames
        .iter()
        .find(|f| matches!(&f.kind, Kind::Text(t) if t.contains(wanted)));
    found.expect("text").bounds()
}

#[test]
fn percent_column_taking_everything_keeps_cells_finite() {
    let page = page("<table width=700><tr><td>left<td width=\"99%\"><td id=c>right</table>");
    assert!(by_id(&page, "c").x.is_finite());
    assert!(by_id(&page, "c").width > 10.0);
}

#[test]
fn centered_table_keeps_cell_text_at_the_start() {
    let page = page("<center><table width=600><tr><td id=c>word</table></center>");
    let cell = by_id(&page, "c");
    assert!(cell.x > 90.0);
    assert!(text(&page, "word").x - cell.x < 5.0);
}

#[test]
fn flex_shares_free_space() {
    let page = page("<body style=margin:0><div style=display:flex><p id=a style=flex:1>a<p id=b style=flex:3>b</div>");
    assert_eq!((by_id(&page, "a").width, by_id(&page, "b").width), (200.0, 600.0));
}

#[test]
fn margins_collapse_through_parents() {
    let page =
        page("<!DOCTYPE html><body style=margin:0><div style=margin-top:10px><p id=a style=margin-top:30px>a</div>");
    assert_eq!(by_id(&page, "a").y, 30.0);
}

#[test]
fn broken_markup_does_not_panic() {
    let checked = std::thread::Builder::new()
        .stack_size(crate::STACK_SIZE)
        .spawn(open_broken_pages);
    assert!(checked.expect("thread").join().is_ok());
}

fn open_broken_pages() {
    for html in [
        "",
        "<",
        "</",
        "<table><td><table>",
        "<a><div><a></p></b><!--",
        "<svg><p><math><td>",
        "<select><table>&#xffffffff;",
    ] {
        page(html);
    }
    page(&"<div>".repeat(5000));
}

const FORM: &str = "<!DOCTYPE html><title>Form</title><body style=margin:0>\
    <form action=/find><input name=q value=ab style='width:200px'><input type=checkbox name=c id=c>\
    <button name=go value=1>Go</button></form><a id=far href='#end'>jump</a>\
    <a id=next href=/next>next</a><p style=height:2000px><p id=end>end";

fn answer(tab: &mut Tab, request: &Request, html: &str) {
    let response = Response {
        status: 200,
        url: request.url.clone(),
        headers: vec![("Content-Type".into(), "text/html; charset=utf-8".into())],
        body: html.into(),
    };
    tab.reply(Reply {
        id: request.id,
        outcome: Ok(response),
    });
    settle(tab);
}

fn settle(tab: &mut Tab) {
    tab.advance(Instant::now() + Duration::from_secs(10));
}

fn opened(html: &str) -> Tab {
    let mut tab = Tab::new(fonts(), Instant::now());
    tab.command(Command::Open {
        url: "https://example.com/start".into(),
        fresh: false,
    });
    let request = tab.take_requests().remove(0);
    answer(&mut tab, &request, html);
    tab
}

fn click(tab: &mut Tab, id: &str) {
    let area = by_id(tab.page().expect("page"), id);
    let (x, y) = ((area.x + area.width / 2.0) as i32, (area.y + area.height / 2.0) as i32);
    for action in [Pointer::Move, Pointer::Press, Pointer::Release] {
        tab.command(Command::Pointer {
            action,
            x,
            y,
            modifiers: Modifiers::default(),
        });
        settle(tab);
    }
}

fn press(tab: &mut Tab, key: Key) {
    tab.command(Command::Key {
        key,
        modifiers: Modifiers::default(),
    });
    settle(tab);
}

#[test]
fn typing_and_submitting_a_form_makes_a_query() {
    let mut tab = opened(FORM);
    click(&mut tab, "c");
    press(&mut tab, Key::Tab);
    press(&mut tab, Key::Tab);
    press(&mut tab, Key::Home);
    tab.command(Command::Insert("я +".into()));
    press(&mut tab, Key::End);
    press(&mut tab, Key::Backspace);
    press(&mut tab, Key::Enter);
    let sent = tab.take_requests();
    assert_eq!(sent[0].url, "https://example.com/find?q=%D1%8F+%2Ba&c=on&go=1");
}

#[test]
fn links_navigate_and_fragments_scroll() {
    let mut tab = opened(FORM);
    tab.take_reports();
    click(&mut tab, "far");
    let reports = tab.take_reports();
    assert!(reports.iter().any(|r| matches!(r, Report::ScrollTo(y) if *y > 1900)));
    assert!(tab.take_requests().is_empty());
    click(&mut tab, "next");
    assert_eq!(tab.take_requests()[0].url, "https://example.com/next");
}

#[test]
fn searches_go_to_the_page_without_scripts() {
    let mut tab = opened("<meta http-equiv=refresh content=\"0; url='https://duckduckgo.com/?q=a'\">");
    settle(&mut tab);
    assert_eq!(tab.take_requests()[0].url, "https://html.duckduckgo.com/html/?q=a");
}

#[test]
fn select_popup_chooses_an_option() {
    let mut tab = opened("<form><select name=s id=s><option>one<option id=two>two</select></form>");
    click(&mut tab, "s");
    press(&mut tab, Key::Down);
    press(&mut tab, Key::Enter);
    let page = tab.page().expect("page");
    let select = page.document.by_id("s").expect("select");
    let chosen = page
        .document
        .descendants(select)
        .find(|n| page.document.element(*n).is_some_and(|e| e.has("selected")));
    assert_eq!(chosen, page.document.by_id("two"));
}

#[test]
fn siblings_match_without_being_ancestors() {
    let page = page(
        "<style>b + i { display: block; width: 50px; height: 5px } u ~ i { height: 9px }</style>\
         <p><b>x</b> <i id=a></i></p><p><u>x</u><b>y</b><i id=b></i></p>",
    );
    assert_eq!((by_id(&page, "a").width, by_id(&page, "a").height), (50.0, 5.0));
    assert_eq!((by_id(&page, "b").width, by_id(&page, "b").height), (50.0, 9.0));
}

const DOM_CHECKS: &str = include_str!("testdata/dom.html");
const DOM_SYNC: &str = "sync ok 31";
const DOM_ASYNC: [&str; 11] = [
    "inltrue",
    "p",
    "mo2attributes",
    "newimg7",
    "dclinteractive",
    "loadcomplete",
    "t",
    "raf",
    "iotrue",
    "xhr200",
    "fetchtrue",
];

fn answer_with(id: u32, url: &str, headers: &[(&str, &str)], body: &str) -> Reply {
    let headers = headers
        .iter()
        .map(|(name, value)| (name.to_string(), value.to_string()))
        .collect();
    let response = Response {
        status: 200,
        url: url.into(),
        headers,
        body: body.into(),
    };
    Reply {
        id,
        outcome: Ok(response),
    }
}

fn scripted(html: &str, headers: &[(&str, &str)], time: Duration) -> Vec<String> {
    let (html, headers) = (html.to_string(), headers.to_vec());
    std::thread::scope(|scope| {
        let work = move || {
            let mut tab = Tab::new(fonts(), Instant::now());
            tab.command(Command::Open {
                url: "https://example.com/".into(),
                fresh: false,
            });
            let started = Instant::now();
            let mut log = Vec::new();
            while started.elapsed() < time {
                for request in tab.take_requests() {
                    tab.reply(answer_with(request.id, &request.url, &headers, &html));
                }
                tab.advance(Instant::now());
                log.extend(tab.take_reports().into_iter().filter_map(|r| match r {
                    Report::Log(text) => Some(text),
                    _ => None,
                }));
                std::thread::sleep(Duration::from_millis(2));
            }
            log
        };
        let engine = std::thread::Builder::new()
            .stack_size(crate::STACK_SIZE)
            .spawn_scoped(scope, work);
        engine.expect("a thread").join().expect("the page works")
    })
}

#[test]
fn scripts_drive_the_document() {
    let log = scripted(DOM_CHECKS, &[], Duration::from_millis(900));
    let failed: Vec<&String> = log.iter().filter(|l| l.starts_with("FAIL")).collect();
    assert!(failed.is_empty(), "{failed:#?}");
    assert!(log.iter().any(|l| l == DOM_SYNC), "{log:#?}");
    let order = log
        .iter()
        .find(|l| l.starts_with("inltrue"))
        .expect("the asynchronous part");
    let steps: Vec<&str> = order.split(',').collect();
    let missing: Vec<&&str> = DOM_ASYNC.iter().filter(|s| !steps.contains(s)).collect();
    assert!(missing.is_empty(), "{missing:?} in {order}");
    assert!(log.iter().any(|l| l.starts_with("onerror")));
}

#[test]
fn policy_stops_foreign_scripts() {
    let page = "<body><script>console.log('inline')</script><script nonce=k>console.log('nonce');\
        try { eval('1') } catch (e) { console.log(e.name) }</script><p onclick=\"console.log('handler')\">\
        <script nonce=k>document.querySelector('p').click()</script>";
    let rules = [("Content-Security-Policy", "script-src 'nonce-k'")];
    let log = scripted(page, &rules, Duration::from_millis(100));
    assert!(
        log.contains(&"nonce".to_string()) && log.contains(&"EvalError".to_string()),
        "{log:#?}"
    );
    assert!(
        !log.contains(&"inline".to_string()) && !log.contains(&"handler".to_string()),
        "{log:#?}"
    );
}

const RESTYLE_SHEET: &str = "<style>
    .a { color: red } .a .b { margin: 1px } .a + .b { margin: 2px } .c ~ div { padding: 3px } #x > .c { width: 9px }
    div:has(> .d) { border: 1px solid } .e:has(.f) .b { color: blue } :not(.a) > .c { color: green }
    div:nth-child(2n) { left: 4px } div:empty { top: 5px } [data-k] .a { right: 6px } [hidden] + div { bottom: 7px }
    .b::before { content: 'b' } .f:first-child { font-size: 20px } .d { font-size: 2em }
    </style><body><div id=x class=a><div class=b></div></div>";
const RESTYLE_STEPS: u32 = 400;

#[test]
fn partial_restyling_equals_a_full_one() {
    let mut page = page(RESTYLE_SHEET);
    let body = page
        .document
        .parent(page.document.by_id("x").expect("x"))
        .expect("a body");
    let mut state = 7u32;
    let mut random = |limit: usize| {
        state ^= state << 13;
        state ^= state >> 17;
        state ^= state << 5;
        state as usize % limit
    };
    for step in 0..RESTYLE_STEPS {
        for _ in 0..=random(3) {
            let nodes: Vec<_> = std::iter::once(body).chain(page.document.descendants(body)).collect();
            let nodes: Vec<_> = nodes
                .into_iter()
                .filter(|n| page.document.element(*n).is_some())
                .collect();
            let node = nodes[random(nodes.len())];
            let names = ["a", "b", "c", "d", "e", "f", "a c", "b f", ""];
            match random(6) {
                0 | 1 if nodes.len() < 40 => {
                    let child = page.document.create_element("div");
                    page.document
                        .set_attribute(child, "class", Some(names[random(names.len())]));
                    page.document.append(node, child);
                }
                2 if node != body => page.document.detach(node),
                3 => {
                    let name = ["data-k", "hidden", "style"][random(3)];
                    let value = ["", "color: pink"][random(2)];
                    page.document
                        .set_attribute(node, name, (random(2) == 0).then_some(value));
                }
                4 => page.document.append_text(node, "t"),
                _ => page
                    .document
                    .set_attribute(node, "class", Some(names[random(names.len())])),
            }
        }
        page.update();
        let partial = page.styles.clone();
        page.forget_styles();
        assert_eq!(partial.len(), page.styles.len(), "after step {step}");
        for (node, style) in &page.styles {
            assert!(
                partial.get(node).is_some_and(|s| **s == **style),
                "{node:?} after step {step}"
            );
        }
    }
}

const FEATURE_CHECKS: &str = r#"<!DOCTYPE html><body><div id=box><?lit$1$?></div></ x><p id=after></p>
<div id=ratio style="width:200px"><div style="padding-top:50%"></div></div>
<object data=x><a href=y id=inner>z</a></object><script>
const say = (name, ok) => console.log((ok ? 'ok ' : 'FAIL ') + name);
say('processing instructions are comments', box.firstChild.nodeType === 8 && box.firstChild.data === '?lit$1$?');
say('markup goes on after a broken end tag', after.parentNode === document.body);
say('percent padding', ratio.offsetHeight === 100);
say('links in objects', inner.parentNode.localName === 'object');
say('document.all', typeof document.all === 'undefined' && !document.all && document.all == null);
const host = document.createElement('div'); document.body.append(host);
const root = host.attachShadow({ mode: 'open' }); root.innerHTML = '<b><slot></slot></b>'; host.textContent = 'x';
say('shadow trees', root.host === host && root.querySelector('slot').assignedNodes()[0] === host.firstChild);
const url = new URL('../a?b=1#c', 'https://example.com/x/y/z');
say('addresses', url.href === 'https://example.com/x/a?b=1#c' && url.searchParams.get('b') === '1');
const moving = box.animate([{ opacity: 0 }, { opacity: 1 }], 10);
moving.finished.then(() => say('animations finish', moving.playState === 'finished'));
const link = document.createElement('link'); link.rel = 'stylesheet'; link.href = '/s.css';
link.onload = () => say('style sheets report loading', true); document.head.append(link);
</script><script type=module>
say('modules', document.currentScript === null && import.meta.url === 'https://example.com/'); console.log('done');</script>"#;
const FEATURES: usize = 10;

#[test]
fn pages_get_the_features_big_sites_need() {
    let log = scripted(FEATURE_CHECKS, &[], Duration::from_millis(900));
    let passed = log.iter().filter(|l| l.starts_with("ok ")).count();
    assert!(passed == FEATURES && log.iter().any(|l| l == "done"), "{log:#?}");
}

const DEEPEST: [&str; 5] = [
    "const o = { toString() { return '' + o } }; '' + o",
    "function f() { return 'a'.replace('a', f) } f()",
    "class A { constructor() { Reflect.construct(A, []) } } new A",
    "eval('('.repeat(3000) + ')'.repeat(3000))",
    "const o = { get a() { eval('['.repeat(1000) + ']'.repeat(1000)); return o.a } }; o.a",
];

#[test]
fn deep_scripts_fit_the_stack() {
    for script in DEEPEST {
        let page = format!(
            "{}<script>try {{ {script} }} catch (e) {{ console.log(e.name) }}</script>",
            "<div>".repeat(300)
        );
        let log = scripted(&page, &[], Duration::from_millis(400));
        assert!(log.iter().any(|l| l.ends_with("Error")), "{script}: {log:?}");
    }
}
