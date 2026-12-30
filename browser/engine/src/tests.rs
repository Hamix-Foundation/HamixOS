use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant};

use hxweb_scene::Typefaces;
use hxweb_wire::{
    Allowed, Command, Credentials, Key, Modifiers, PickedFile, Pointer, Referrer, Reply, Report, Request, Response, Url,
};

use crate::css::ElementState;
use crate::layout::{Bounds, Kind};
use crate::{Medium, Page, Tab};

pub fn fonts() -> &'static Typefaces<'static> {
    let faces = Typefaces::parse(
        include_bytes!("../../../userland/font/fonts/noto/NotoSans-Regular.ttf"),
        include_bytes!("../../../userland/font/fonts/noto/NotoSans-Bold.ttf"),
        include_bytes!("../../../userland/font/fonts/noto/NotoSansMono-Regular.ttf"),
    );
    Box::leak(Box::new(faces.expect("fonts")))
}

pub fn page(html: &str) -> Page {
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
        cookies: None,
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
        cookies: None,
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

const MOVING_PAGE: &str = "<body><div id=a></div><div id=b></div><script>\
    let seen = '';\
    customElements.define('x-item', class extends HTMLElement {\
        connectedCallback() { seen += '+'; }\
        disconnectedCallback() { seen += '-'; }\
    });\
    const item = document.createElement('x-item');\
    a.appendChild(item); b.appendChild(item); b.appendChild(item); item.remove();\
    const loose = document.createElement('div');\
    loose.appendChild(item); item.remove();\
    a.appendChild(item); a.textContent = '';\
    console.log('seen ' + seen);\
    </script>";

#[test]
fn moved_custom_elements_disconnect_before_connecting() {
    let log = scripted(MOVING_PAGE, &[], Duration::from_millis(300));
    assert!(log.iter().any(|l| l == "seen +-+-+-+-"), "{log:#?}");
}

const NESTING_PAGE: &str = "<body><div id=a></div><script>\
    let seen = '';\
    customElements.define('x-item', class extends HTMLElement {\
        connectedCallback() { seen += '+'; }\
        disconnectedCallback() { seen += '-'; }\
    });\
    customElements.define('x-mover', class extends HTMLElement {\
        connectedCallback() { this.appendChild(this.querySelector('x-item')); }\
    });\
    const item = document.createElement('x-item');\
    a.appendChild(item); item.remove();\
    const mover = document.createElement('x-mover');\
    const holder = document.createElement('div');\
    holder.appendChild(item); mover.appendChild(holder);\
    a.appendChild(mover);\
    console.log('seen ' + seen);\
    </script>";

#[test]
fn reactions_of_one_element_run_in_the_order_they_happened() {
    let log = scripted(NESTING_PAGE, &[], Duration::from_millis(300));
    assert!(log.iter().any(|l| l == "seen +-+-+"), "{log:#?}");
}

const PINNED_PAGE: &str = "<body>\
    <script src=/pinned.js integrity=sha384-HASH></script>\
    <script src=/tampered.js integrity=sha384-HASH onerror=\"console.log('refused')\"></script>\
    <script src=/plain.js onerror=\"console.log('mistyped')\"></script>";

#[test]
fn tampered_or_mistyped_scripts_do_not_run() {
    let work = || {
        let page = PINNED_PAGE.replace(
            "HASH",
            "1p5qSl+UydfUj4Dce+UHjGIMxnlsT1HDWLgxhbcBxX706CCDfYG+JWXnNr3+p/X5",
        );
        let mut tab = opened(&page);
        let mut log = Vec::new();
        for _ in 0..8 {
            for request in tab.take_requests() {
                let (headers, body): (&[(&str, &str)], &str) = match request.url.as_str() {
                    "https://example.com/pinned.js" => (&[], "console.log('pinned')"),
                    "https://example.com/tampered.js" => (&[], "console.log('tampered')"),
                    "https://example.com/plain.js" => (
                        &[("Content-Type", "text/plain"), ("X-Content-Type-Options", "nosniff")],
                        "console.log('plain')",
                    ),
                    other => panic!("nobody asked for {other}"),
                };
                tab.reply(answer_with(request.id, &request.url, headers, body));
            }
            settle(&mut tab);
            log.extend(tab.take_reports().into_iter().filter_map(|r| match r {
                Report::Log(text) => Some(text),
                _ => None,
            }));
        }
        log
    };
    let engine = std::thread::Builder::new().stack_size(crate::STACK_SIZE).spawn(work);
    let log = engine.expect("a thread").join().expect("the page works");
    assert_eq!(log, ["pinned", "refused", "mistyped"], "{log:#?}");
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
    .a:hover { color: lime } .b:hover .c { margin: 4px } .c:hover > .d { padding: 5px } .d:hover + .e { width: 8px }
    .e:hover ~ div { height: 6px } .f:hover::before { content: 'h' } .b:active::before { content: 'p' }
    .e:has(:focus) { top: 3px } div:not(:hover) > .f { top: 2px } :is(.c:hover + .a) .b { left: 3px } .f:hover { font-size: 30px }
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
        let shown: Vec<_> = std::iter::once(body).chain(page.document.descendants(body)).collect();
        let shown: Vec<_> = shown
            .into_iter()
            .filter(|n| page.document.element(*n).is_some())
            .collect();
        let hovered = (random(5) != 0).then(|| shown[random(shown.len())]);
        let pressed = hovered.filter(|_| random(3) == 0);
        page.update();
        let moves = random(4);
        page.hover_changes(ElementState {
            hovered,
            pressed,
            ..page.state
        });
        page.update();
        for _ in 0..moves {
            let hovered = Some(shown[random(shown.len())]);
            page.hover_changes(ElementState { hovered, ..page.state });
            page.update();
        }
        let partial = page.looks.styles.clone();
        page.forget_styles();
        assert_eq!(partial.len(), page.looks.styles.len(), "after step {step}");
        for (node, style) in &page.looks.styles {
            assert!(
                partial.get(node).is_some_and(|s| **s == **style),
                "{node:?} after step {step}"
            );
        }
        page.hover_changes(ElementState::default());
        page.update();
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
const both = document.createElement('p'); both.innerHTML = 'ab<b>cd</b>ef';
const range = document.createRange(); range.setStart(both.firstChild, 1); range.setEnd(both.childNodes[1].firstChild, 1);
say('ranges copy', range.toString() === 'bc' && range.cloneContents().querySelector('b').textContent === 'c');
range.deleteContents(); say('ranges delete', both.innerHTML === 'a<b>d</b>ef');
const node = both.childNodes[1]; node.setAttribute('x', 1); const held = node.attributes[0]; node.removeAttributeNode(held);
say('attributes are live nodes', node.attributes.length === 0 && held.value === '1');
const text = (v) => new TextEncoder().encode(v);
const spell = (buffer) => new Uint8Array(buffer).toHex();
say('digests', spell(await crypto.subtle.digest('SHA-256', text('abc'))).startsWith('ba7816bf8f01cfea'));
const word = await crypto.subtle.importKey('raw', text('password'), 'PBKDF2', false, ['deriveBits']);
say('derived keys', spell(await crypto.subtle.deriveBits({ name: 'PBKDF2', hash: 'SHA-256', salt: text('salt'), iterations: 2 }, word, 256)).startsWith('ae4d0c95af6b46d3'));
const lock = await crypto.subtle.generateKey({ name: 'AES-GCM', length: 256 }, true, ['encrypt', 'decrypt']);
const iv = new Uint8Array(12); const shut = await crypto.subtle.encrypt({ name: 'AES-GCM', iv }, lock, text('hi'));
say('sealed data opens', new TextDecoder().decode(await crypto.subtle.decrypt({ name: 'AES-GCM', iv }, lock, shut)) === 'hi');
new Uint8Array(shut)[0] ^= 1;
say('changed data stays shut', await crypto.subtle.decrypt({ name: 'AES-GCM', iv }, lock, shut).then(() => false, (e) => e.name === 'OperationError'));
say('modules', document.currentScript === null && import.meta.url === 'https://example.com/'); console.log('done');</script>"#;
const FEATURES: usize = 17;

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

const FAMILY_PARENT: &str = r#"<!DOCTYPE html><body style="margin:0"><iframe id=f name=kid width=200 height=100 style="border:0" src="https://other.example/child"></iframe>
<iframe src="https://refuses.example/child"></iframe><script>
const say = (name, ok) => console.log((ok ? 'ok ' : 'FAIL ') + name);
addEventListener('message', (event) => {
  if (event.data.what === 'hello') {
    say('messages name their sender', event.origin === 'https://other.example' && event.source === f.contentWindow && event.isTrusted);
    say('values survive', event.data.map.get('a').getTime() === 5 && event.data.bytes[1] === 7 && event.data.self === event.data);
    let touched = false;
    try { event.source.document; touched = true; } catch (error) { say('other sites are closed', error.name === 'SecurityError'); }
    if (touched) say('other sites are closed', false);
    say('children are listed', window.length === 2 && window[0] === f.contentWindow && kid === f.contentWindow);
    event.ports[0].onmessage = ({ data }) => say('ports cross windows', data === 'over the port');
    event.ports[0].postMessage('ping');
    f.contentWindow.postMessage('lost', 'https://wrong.example');
    f.contentWindow.postMessage('meant', 'https://other.example');
  }
  if (event.data === 'meant arrived') say('targets are checked', true);
  if (event.data === 'lost arrived') say('targets are checked', false);
  if (event.data === 'clicked') say('clicks reach frames', true);
});
const worker = new Worker(URL.createObjectURL(new Blob([`importScripts('https://example.com/lib.js');
onmessage = ({ data }) => postMessage(twice(data) + typeof document + typeof importScripts);`])));
worker.onmessage = ({ data }) => say('workers work', data === '42undefinedfunction');
worker.postMessage(21);
</script>"#;
const FAMILY_CHILD: &str = r#"<!DOCTYPE html><body style="margin:0"><button id=b style="width:200px;height:100px">x</button><script>
const { port1, port2 } = new MessageChannel();
port1.onmessage = ({ data }) => port1.postMessage('over the port');
const value = { what: 'hello', map: new Map([['a', new Date(5)]]), bytes: new Uint8Array([1, 7]) };
value.self = value;
parent.postMessage(value, '*', [port2]);
onmessage = ({ data }) => parent.postMessage(data + ' arrived', '*');
b.onclick = () => top.postMessage('clicked', 'https://example.com');
document.cookie = 'mine=1';
</script>"#;
const FAMILY_CHECKS: usize = 8;

fn serve_family(tab: &mut Tab, log: &mut Vec<String>) {
    for _ in 0..12 {
        for request in tab.take_requests() {
            let (headers, body): (&[(&str, &str)], &str) = match request.url.as_str() {
                "https://other.example/child" => {
                    assert_eq!(request.destination, hxweb_wire::Destination::Frame);
                    assert_eq!(request.top.as_deref(), Some("https://example.com/start"));
                    (&[("Content-Type", "text/html")], FAMILY_CHILD)
                }
                "https://refuses.example/child" => (
                    &[
                        ("Content-Type", "text/html"),
                        ("Content-Security-Policy", "frame-ancestors 'self'"),
                    ],
                    "<script>top.postMessage('FAIL', '*'); console.log('FAIL refused pages stay out')</script>",
                ),
                "https://example.com/lib.js" => (
                    &[("Content-Type", "text/javascript")],
                    "const twice = (n) => 2 * n; globalThis.twice = twice;",
                ),
                other => panic!("nobody asked for {other}"),
            };
            tab.reply(answer_with(request.id, &request.url, headers, body));
        }
        settle(tab);
        log.extend(tab.take_reports().into_iter().filter_map(|r| match r {
            Report::Log(text) => Some(text),
            _ => None,
        }));
    }
}

#[test]
fn frames_and_workers_only_talk_through_messages() {
    let work = || {
        let mut tab = opened(FAMILY_PARENT);
        let mut log = Vec::new();
        serve_family(&mut tab, &mut log);
        click(&mut tab, "f");
        serve_family(&mut tab, &mut log);
        log
    };
    let engine = std::thread::Builder::new().stack_size(crate::STACK_SIZE).spawn(work);
    let log = engine.expect("a thread").join().expect("the family works");
    let passed = log.iter().filter(|l| l.starts_with("ok ")).count();
    assert!(
        passed == FAMILY_CHECKS && !log.iter().any(|l| l.contains("FAIL")),
        "{log:#?}"
    );
}

#[test]
fn a_change_of_colour_keeps_the_layout_and_looks_like_a_new_one() {
    let html = |class: &str, text: &str| {
        format!(
            "<style>.lit {{ background: red; color: blue; box-shadow: 0 0 4px black; opacity: 0.5; z-index: 2 }} \
             .wide {{ padding: 20px }}</style><body><div style='display:flex'><p id=a class='{class}'>{text}</p>\
             <p>two words here</p></div><table><tr><td>cell</td></tr></table>"
        )
    };
    let mut changed = page(&html("", "one"));
    for (class, text, keeps) in [("lit", "one", true), ("wide", "one", false), ("", "one", false)] {
        let before = changed.layouts_reused;
        let node = changed.document.by_id("a").expect("paragraph");
        changed.document.set_attribute(node, "class", Some(class));
        changed.update();
        assert_eq!(changed.layouts_reused > before, keeps, "class {class:?}");
        assert_eq!(
            changed.painted.scene,
            page(&html(class, text)).painted.scene,
            "class {class:?}"
        );
    }
}

#[test]
fn new_words_in_an_option_widen_the_list() {
    let mut changed = page("<body><select id=s><option id=o>a</option></select>");
    let narrow = by_id(&changed, "s").width;
    let option = changed.document.by_id("o").expect("option");
    let text = changed.document.descendants(option).next().expect("text");
    *changed.document.text_mut(text).expect("characters") = "a much longer choice".into();
    changed.update();
    assert!(by_id(&changed, "s").width > narrow);
}

const MARKED_PAGE: &str = "<body style='margin:0;font-size:16px'><p id=one style='margin:0'>Alpha beta gamma</p>\
    <p id=two style='margin:0'>delta epsilon</p><input id=field value='hello world' style='width:300px'>";

fn mouse(tab: &mut Tab, action: Pointer, (x, y): (f32, f32), shift: bool) {
    tab.command(Command::Pointer {
        action,
        x: x as i32,
        y: y as i32,
        modifiers: Modifiers {
            shift,
            ..Modifiers::default()
        },
    });
}

fn copied(tab: &mut Tab, cut: bool) -> Option<String> {
    tab.take_reports();
    tab.command(Command::Copy { cut });
    tab.take_reports().into_iter().find_map(|r| match r {
        Report::Copied(text) => Some(text),
        _ => None,
    })
}

#[test]
fn page_text_is_selected_with_the_mouse_and_copied() {
    let work = || {
        let mut tab = opened(MARKED_PAGE);
        settle(&mut tab);
        let one = by_id(tab.page().expect("page"), "one");
        let two = by_id(tab.page().expect("page"), "two");
        let start = (1.0, one.y + one.height / 2.0);
        assert_eq!(copied(&mut tab, false), None);
        mouse(&mut tab, Pointer::Press, start, false);
        mouse(&mut tab, Pointer::Move, (600.0, two.y + two.height / 2.0), false);
        mouse(&mut tab, Pointer::Release, (600.0, two.y + two.height / 2.0), false);
        assert_eq!(
            copied(&mut tab, false).as_deref(),
            Some("Alpha beta gamma\ndelta epsilon")
        );
        std::thread::sleep(Duration::from_millis(500));
        for _ in 0..2 {
            mouse(&mut tab, Pointer::Press, start, false);
            mouse(&mut tab, Pointer::Release, start, false);
        }
        assert_eq!(copied(&mut tab, false).as_deref(), Some("Alpha"));
        mouse(&mut tab, Pointer::Press, start, false);
        mouse(&mut tab, Pointer::Release, start, false);
        assert_eq!(copied(&mut tab, false).as_deref(), Some("Alpha beta gamma"));
        tab.command(Command::SelectAll);
        let all = copied(&mut tab, false).expect("everything");
        assert!(all.starts_with("Alpha beta gamma\ndelta epsilon"), "{all:?}");
    };
    let engine = std::thread::Builder::new().stack_size(crate::STACK_SIZE).spawn(work);
    engine.expect("a thread").join().expect("the text is selected");
}

#[test]
fn a_field_replaces_cuts_and_copies_its_selection() {
    let work = || {
        let mut tab = opened(MARKED_PAGE);
        settle(&mut tab);
        click(&mut tab, "field");
        tab.command(Command::SelectAll);
        assert_eq!(copied(&mut tab, true).as_deref(), Some("hello world"));
        assert_eq!(copied(&mut tab, false), None);
        tab.command(Command::Insert("one two".into()));
        for key in [Key::Left, Key::Left, Key::Left] {
            tab.command(Command::Key {
                key,
                modifiers: Modifiers {
                    shift: true,
                    ..Modifiers::default()
                },
            });
        }
        assert_eq!(copied(&mut tab, false).as_deref(), Some("two"));
        tab.command(Command::Insert("six".into()));
        tab.command(Command::SelectAll);
        assert_eq!(copied(&mut tab, false).as_deref(), Some("one six"));
    };
    let engine = std::thread::Builder::new().stack_size(crate::STACK_SIZE).spawn(work);
    engine.expect("a thread").join().expect("the field is edited");
}

#[test]
fn what_is_switched_off_is_neither_run_nor_applied() {
    let work = || {
        let html = "<style>#box{width:100px}</style><div id=box style='height:10px'></div>\
            <script>document.getElementById('box').style.height = '50px'</script>";
        let shown = |allowed| {
            let mut tab = Tab::new(fonts(), Instant::now());
            tab.command(Command::Allow(allowed));
            tab.command(Command::Open {
                url: "https://example.com/start".into(),
                fresh: false,
            });
            let request = tab.take_requests().remove(0);
            tab.command(Command::Resize {
                width: 800,
                height: 600,
                dark: false,
            });
            answer(&mut tab, &request, html);
            settle(&mut tab);
            let found = by_id(tab.page().expect("page"), "box");
            (found.width, found.height)
        };
        assert_eq!(shown(Allowed::default()), (100.0, 50.0));
        let no_scripts = Allowed {
            scripts: false,
            ..Allowed::default()
        };
        assert_eq!(shown(no_scripts), (100.0, 10.0));
        let no_styles = Allowed {
            styles: false,
            ..Allowed::default()
        };
        assert_ne!(shown(no_styles).0, 100.0);
    };
    let engine = std::thread::Builder::new().stack_size(crate::STACK_SIZE).spawn(work);
    engine.expect("a thread").join().expect("the page is shown");
}

#[test]
fn a_page_says_how_much_of_its_address_is_told() {
    let work = || {
        let html = "<meta name=referrer content=no-referrer><img src='https://other.test/a.png'>\
            <a id=go href='/next' style='display:block'>next</a>";
        let mut tab = Tab::new(fonts(), Instant::now());
        tab.command(Command::Open {
            url: "https://example.com/start".into(),
            fresh: false,
        });
        let request = tab.take_requests().remove(0);
        answer(&mut tab, &request, html);
        settle(&mut tab);
        let asked = tab.take_requests();
        assert!(!asked.is_empty() && asked.iter().all(|r| r.referrer == Referrer::NoReferrer));
        click(&mut tab, "go");
        let followed = tab.take_requests();
        assert_eq!(followed[0].url, "https://example.com/next");
        assert_eq!(followed[0].referrer, Referrer::NoReferrer);
    };
    let engine = std::thread::Builder::new().stack_size(crate::STACK_SIZE).spawn(work);
    engine.expect("a thread").join().expect("the policy holds");
}

#[test]
fn a_computer_without_a_touch_screen_has_no_touch_events() {
    let work = || {
        let html = "<div id=probe></div><script>\
            const touch = 'ontouchstart' in window || 'ontouchstart' in document.documentElement;\
            const mouse = 'onmousedown' in window && 'onclick' in document.documentElement;\
            document.getElementById('probe').style.width = !touch && mouse ? '100px' : '10px';</script>";
        let mut tab = Tab::new(fonts(), Instant::now());
        tab.command(Command::Open {
            url: "https://example.com/".into(),
            fresh: false,
        });
        let request = tab.take_requests().remove(0);
        answer(&mut tab, &request, html);
        settle(&mut tab);
        assert_eq!(by_id(tab.page().expect("a page"), "probe").width, 100.0);
    };
    let engine = std::thread::Builder::new().stack_size(crate::STACK_SIZE).spawn(work);
    engine.expect("a thread").join().expect("the page is shown");
}

#[test]
fn a_float_that_takes_no_width_is_still_cleared() {
    let html = "<style>body{margin:0}#slides:after{content:'.';display:block;clear:both;height:0;visibility:hidden}\
        #slide{float:left;width:100%;margin-right:-100%;height:300px}</style>\
        <div id=slides><div id=slide></div></div>";
    assert_eq!(by_id(&page(html), "slides").height, 300.0);
}

#[test]
fn the_features_sites_probe_for_answer() {
    let work = || {
        let html = "<div id=probe></div><form id=f><input id=name required><input type=email value=nobody></form><script>\
            const [name, email] = f.elements;\
            let passive = false;\
            addEventListener('x', null, { get passive() { passive = true; return false; } });\
            const svg = document.createElementNS('http://www.w3.org/2000/svg', 'svg');\
            let passed = [passive, !!svg.createSVGRect, !f.checkValidity(), name.validity.valueMissing, email.validity.typeMismatch];\
            name.value = 'x'; email.value = 'a@b.c'; passed.push(f.checkValidity());\
            name.setCustomValidity('taken'); passed.push(!f.checkValidity(), name.validationMessage === 'taken');\
            document.getElementById('probe').style.width = passed.filter(Boolean).length + 'px';</script>";
        let mut tab = Tab::new(fonts(), Instant::now());
        tab.command(Command::Open {
            url: "https://example.com/".into(),
            fresh: false,
        });
        let request = tab.take_requests().remove(0);
        answer(&mut tab, &request, html);
        settle(&mut tab);
        assert_eq!(by_id(tab.page().expect("a page"), "probe").width, 8.0);
    };
    let engine = std::thread::Builder::new().stack_size(crate::STACK_SIZE).spawn(work);
    engine.expect("a thread").join().expect("the page is shown");
}

#[test]
fn a_shorthand_can_take_its_value_from_the_parent() {
    let html = "<style>body{margin:0}div{font-size:40px}#a{font:inherit}#b{font:var(--none,inherit)}#c{width:var(--none,inherit)}\
        #outer{width:300px}button{padding:0;border:0;display:block;height:1em}</style>\
        <div><button id=a></button><button id=b></button></div><div id=outer><div id=c></div></div>";
    let page = page(html);
    assert_eq!(by_id(&page, "a").height, 40.0);
    assert_eq!(by_id(&page, "b").height, 40.0);
    assert_eq!(by_id(&page, "c").width, 300.0);
}

#[test]
fn code_shrinks_only_in_the_plain_monospace_family() {
    let html = "<style>body{margin:0;font-size:32px}code{display:block;height:1em}#b{font-family:'Some Mono',monospace}</style>\
        <code id=a></code><code id=b></code>";
    let page = page(html);
    assert_eq!(by_id(&page, "a").height, 26.0);
    assert_eq!(by_id(&page, "b").height, 32.0);
}

#[test]
fn a_video_lists_the_tracks_written_in_it() {
    let work = || {
        let html = "<div id=probe></div><video><track kind=captions srclang=en default><track label=b></video><script>\
            const video = document.querySelector('video'), [first, second] = video.querySelectorAll('track');\
            const tracks = video.textTracks;\
            const passed = [tracks.length === 2, tracks[0] === first.track, first.track.mode === 'showing',\
              first.track.cues === null, second.track.kind === 'subtitles', [...tracks][1].label === 'b'];\
            tracks[0].mode = 'hidden'; video.addTextTrack('metadata');\
            passed.push(video.textTracks.length === 3, video.textTracks[0].mode === 'hidden');\
            document.getElementById('probe').style.width = passed.filter(Boolean).length + 'px';</script>";
        let mut tab = Tab::new(fonts(), Instant::now());
        tab.command(Command::Open {
            url: "https://example.com/".into(),
            fresh: false,
        });
        let request = tab.take_requests().remove(0);
        answer(&mut tab, &request, html);
        settle(&mut tab);
        assert_eq!(by_id(tab.page().expect("a page"), "probe").width, 8.0);
    };
    let engine = std::thread::Builder::new().stack_size(crate::STACK_SIZE).spawn(work);
    engine.expect("a thread").join().expect("the page is shown");
}

#[test]
fn a_percentage_height_fills_the_area_of_a_grid_item() {
    let work = || {
        let html = "<div style='display:grid;grid-template-columns:auto 1fr;height:60px'>\
            <a id=probe style='display:block;width:50px;height:50%'></a><b></b></div>";
        let mut tab = Tab::new(fonts(), Instant::now());
        tab.command(Command::Open {
            url: "https://example.com/".into(),
            fresh: false,
        });
        let request = tab.take_requests().remove(0);
        answer(&mut tab, &request, html);
        settle(&mut tab);
        assert_eq!(by_id(tab.page().expect("a page"), "probe").height, 30.0);
    };
    let engine = std::thread::Builder::new().stack_size(crate::STACK_SIZE).spawn(work);
    engine.expect("a thread").join().expect("the page is shown");
}

#[test]
fn a_noscript_block_is_shown_only_without_scripts() {
    let work = || {
        let html = "<style>noscript { display: block !important }</style>\
            <noscript><div id=probe style=width:5px>x</div></noscript><p>y</p>";
        for scripting in [true, false] {
            let url = Url::parse("https://example.com/").expect("a url");
            let medium = Medium {
                width: 800.0,
                height: 600.0,
                dark: false,
            };
            let mut page = Page::new(url, html, medium, fonts(), scripting);
            page.update();
            let shown = page
                .frames
                .iter()
                .any(|f| matches!(&f.kind, Kind::Text(t) if t.contains('x') || t.contains("probe")));
            assert_eq!(shown, !scripting);
        }
    };
    let engine = std::thread::Builder::new().stack_size(crate::STACK_SIZE).spawn(work);
    engine.expect("a thread").join().expect("the page is shown");
}

#[test]
fn a_feed_is_parsed_as_xml() {
    let work = || {
        let html = "<div id=probe></div><script>\
            const parse = (text) => new DOMParser().parseFromString(text, 'application/xml');\
            const feed = parse('<?xml version=\"1.0\"?><feed><title>F &amp; G</title>\
              <entry><title><![CDATA[a<b]]></title><link href=\"u&#38;v\"/></entry><entry/></feed>');\
            const passed = [!feed.querySelector('parsererror'), feed.querySelectorAll(':root > entry').length === 2,\
              feed.querySelector('entry > title').textContent === 'a<b', feed.querySelector('title').textContent === 'F & G',\
              feed.querySelector('link').getAttribute('href') === 'u&v', !!parse('<a><b></a>').querySelector('parsererror')];\
            document.getElementById('probe').style.width = passed.filter(Boolean).length + 'px';</script>";
        let mut tab = Tab::new(fonts(), Instant::now());
        tab.command(Command::Open {
            url: "https://example.com/".into(),
            fresh: false,
        });
        let request = tab.take_requests().remove(0);
        answer(&mut tab, &request, html);
        settle(&mut tab);
        assert_eq!(by_id(tab.page().expect("a page"), "probe").width, 6.0);
    };
    let engine = std::thread::Builder::new().stack_size(crate::STACK_SIZE).spawn(work);
    engine.expect("a thread").join().expect("the page is shown");
}

#[test]
fn a_subgrid_takes_the_columns_of_its_parent() {
    let work = || {
        let html = "<style>ul { display: grid; grid-template-columns: max-content 1fr; column-gap: 10px; padding: 0 }\
            li { display: grid; grid-column: 1 / -1; grid-template-columns: subgrid; padding: 0 5px }\
            b { order: -1 } i, b { height: 10px }</style>\
            <ul style=width:300px><li><i id=probe></i><b><div style=width:40px></div></b></li>\
            <li><i></i><b id=wide><div style=width:70px></div></b></li></ul>";
        let mut tab = Tab::new(fonts(), Instant::now());
        tab.command(Command::Open {
            url: "https://example.com/".into(),
            fresh: false,
        });
        let request = tab.take_requests().remove(0);
        answer(&mut tab, &request, html);
        settle(&mut tab);
        let page = tab.page().expect("a page");
        let (narrow, wide) = (by_id(page, "probe"), by_id(page, "wide"));
        assert_eq!((wide.x, wide.width), (13.0, 70.0));
        assert_eq!((narrow.x, narrow.width), (93.0, 210.0));
    };
    let engine = std::thread::Builder::new().stack_size(crate::STACK_SIZE).spawn(work);
    engine.expect("a thread").join().expect("the page is shown");
}

#[test]
fn a_number_after_a_closed_path_ends_the_path() {
    let html = "<svg width=10 height=10><path d='M0 0h5v5z 4 4'/><path d='M0 0Z1'/></svg>";
    let mut shown = page(html);
    assert_eq!(shown.show().bitmaps.len(), 1);
}

#[test]
fn an_element_may_be_named_with_a_leading_underscore() {
    let work = || {
        let html = "<div id=probe></div><script>\
            const made = (name) => { try { document.createElement(name); return 1; } catch (e) { return 0; } };\
            const count = made('_') + made(':a') + made('a-b') + made('é') + made('1a') * 100 + made('a b') * 100;\
            document.getElementById('probe').style.width = count + 'px';</script>";
        let mut tab = Tab::new(fonts(), Instant::now());
        tab.command(Command::Open {
            url: "https://example.com/".into(),
            fresh: false,
        });
        let request = tab.take_requests().remove(0);
        answer(&mut tab, &request, html);
        settle(&mut tab);
        assert_eq!(by_id(tab.page().expect("a page"), "probe").width, 4.0);
    };
    let engine = std::thread::Builder::new().stack_size(crate::STACK_SIZE).spawn(work);
    engine.expect("a thread").join().expect("the page is shown");
}

#[test]
fn a_closed_disclosure_shows_only_its_summary_beside_a_triangle() {
    let work = || {
        let html = "<details id=shut><summary>Head</summary>loose words<p>more</p></details>\
            <details id=bare><summary>Head</summary></details>\
            <ol reversed><li>ten</li></ol>";
        let mut tab = Tab::new(fonts(), Instant::now());
        tab.command(Command::Open {
            url: "https://example.com/".into(),
            fresh: false,
        });
        let request = tab.take_requests().remove(0);
        answer(&mut tab, &request, html);
        settle(&mut tab);
        let page = tab.page().expect("a page");
        assert_eq!(by_id(page, "shut").height, by_id(page, "bare").height);
    };
    let engine = std::thread::Builder::new().stack_size(crate::STACK_SIZE).spawn(work);
    engine.expect("a thread").join().expect("the page is shown");
}

#[test]
fn a_legend_sits_on_the_top_edge_of_its_fieldset() {
    let work = || {
        let html = "<style>body{margin:0}fieldset{margin:0;border:2px solid;padding:10px}</style>\
            <fieldset id=set><legend id=title>Title</legend><div id=inner style=height:20px></div></fieldset>";
        let mut tab = Tab::new(fonts(), Instant::now());
        tab.command(Command::Open {
            url: "https://example.com/".into(),
            fresh: false,
        });
        let request = tab.take_requests().remove(0);
        answer(&mut tab, &request, html);
        settle(&mut tab);
        let page = tab.page().expect("a page");
        let (set, title, inner) = (by_id(page, "set"), by_id(page, "title"), by_id(page, "inner"));
        assert_eq!(title.y, set.y);
        assert_eq!(inner.y, title.y + title.height + 10.0);
        assert!(title.width < set.width / 2.0);
    };
    let engine = std::thread::Builder::new().stack_size(crate::STACK_SIZE).spawn(work);
    engine.expect("a thread").join().expect("the page is shown");
}

#[test]
fn a_dashed_border_is_drawn_as_separate_strokes() {
    let painted = |kind: &str| {
        let html = format!("<div style='width:200px;height:40px;border:2px {kind} black'></div>");
        page(&html).painted.scene.items.len()
    };
    let solid = painted("solid");
    assert!(painted("dashed") > solid + 20);
    assert!(painted("dotted") > painted("dashed"));
}

#[test]
fn all_takes_back_what_came_before_it() {
    let page = page(
        "<style>div { width: 50px; height: 30px; padding: 9px } .a { all: revert; height: 10px }\
         .b { all: unset; height: 12px }</style><div class=a id=a></div><div class=b id=b></div><p id=p>x</p>",
    );
    let (a, b, p) = (by_id(&page, "a"), by_id(&page, "b"), by_id(&page, "p"));
    assert_eq!((a.width, a.height), (p.width, 10.0));
    assert_eq!((b.height, b.width), (0.0, 0.0));
}

#[test]
fn a_column_group_gives_a_table_its_widths() {
    let page = page(
        "<style>body{margin:0}.t{display:table;width:900px;table-layout:fixed;border-spacing:0}\
         .g{display:table-column-group}.g div{display:table-column}.r{display:table-row}.r div{display:table-cell}</style>\
         <div class=t><div class=g>\n <div style=width:430px></div>\n <div></div> </div>\
         <div class=r><div id=a>a</div><div id=b>b</div></div></div>",
    );
    assert_eq!((by_id(&page, "a").width, by_id(&page, "b").width), (430.0, 470.0));
}

#[test]
fn a_length_divided_by_a_length_is_a_number() {
    let page = page(
        "<style>body{margin:0}.box{width:700px;container-type:inline-size}\
         .in{width:1400px;height:100px;zoom:min(1,calc(100cqw / 1400px))}</style>\
         <div class=box><div class=in id=a></div></div>",
    );
    assert_eq!((by_id(&page, "a").width, by_id(&page, "a").height), (700.0, 50.0));
}

#[test]
fn a_float_and_the_words_after_it_add_their_widths() {
    let page = page(
        "<style>body{margin:0}div div{float:left;width:300px;height:10px}span{display:inline-block;width:70px}\
         .c::after{content:'';display:block;clear:both}#a{display:inline-block}</style>\
         <div id=a class=c><div></div>\n<span></span></div>",
    );
    assert_eq!(by_id(&page, "a").width, 370.0);
}

#[test]
fn a_percentage_height_passes_through_an_anonymous_block() {
    let page = page(
        "<style>body{margin:0}div{height:40px}span{display:inline-block;width:20px;height:100%}p{margin:0;height:3px}</style>\
         <div><span id=a></span><p></p></div>",
    );
    assert_eq!(by_id(&page, "a").height, 40.0);
}

#[test]
fn a_popover_is_hidden_until_it_is_shown() {
    let work = || {
        let html = "<style>body{margin:0}</style><div popover id=a style=width:40px>a</div>\
            <div popover id=b style=width:50px>b</div><p id=out></p><script>\
            const [a, b, out] = ['a', 'b', 'out'].map((n) => document.getElementById(n));\
            const seen = [a.offsetWidth];\
            a.showPopover(); seen.push(a.offsetWidth > 0, a.matches(':popover-open'));\
            b.togglePopover(); seen.push(a.matches(':popover-open'), b.matches(':popover-open'));\
            out.style.width = seen.join() === '0,true,true,false,true' ? '7px' : '3px';</script>";
        let mut tab = Tab::new(fonts(), Instant::now());
        tab.command(Command::Open {
            url: "https://example.com/".into(),
            fresh: false,
        });
        let request = tab.take_requests().remove(0);
        answer(&mut tab, &request, html);
        settle(&mut tab);
        assert_eq!(by_id(tab.page().expect("a page"), "out").width, 7.0);
    };
    let engine = std::thread::Builder::new().stack_size(crate::STACK_SIZE).spawn(work);
    engine.expect("a thread").join().expect("the page is shown");
}

#[test]
fn an_enormous_dashed_border_does_not_break_painting() {
    let page = page("<div style='width:99999999999px;height:99999999999px;border:99999999999px dashed black'></div>");
    assert!(!page.painted.scene.items.is_empty());
}

#[test]
fn a_float_that_fits_exactly_stays_beside_the_words_before_it() {
    let page = page(
        "<style>body{margin:0}b{float:right;width:60px;height:5px}i{display:inline-block;width:40px}</style>\
         <div style=width:100px><i></i> <b id=float></b></div>",
    );
    assert_eq!(by_id(&page, "float").y, 0.0);
}

#[test]
fn an_absolute_box_with_a_grid_area_fills_that_area() {
    let page = page(
        "<style>body{margin:0}#g{display:grid;position:relative;grid-template-columns:100px 60px;\
         grid-template-areas:'lead feed';width:160px;height:50px}#f{grid-area:feed}\
         #a{position:absolute;inset:0;grid-area:feed}</style><div id=g><div id=f><div id=a></div></div></div>",
    );
    let placed = by_id(&page, "a");
    assert_eq!((placed.x, placed.width, placed.height), (100.0, 60.0, 50.0));
}

#[test]
fn environment_insets_are_zero_and_unknown_names_take_the_fallback() {
    let page = page(
        "<style>body{margin:0}#a{padding-left:max(16px,env(safe-area-inset-left));width:10px;height:1px}\
         #b{width:env(titlebar-area-width,30px);height:1px}</style><div id=a></div><div id=b></div>",
    );
    assert_eq!((by_id(&page, "a").width, by_id(&page, "b").width), (26.0, 30.0));
}

#[test]
fn the_lesser_of_a_length_and_a_share_is_taken_in_the_room_there_is() {
    let page = page(
        "<div style=width:240px><div id=a style='min-width:min(360px,100%);width:10px;height:1px'></div></div>\
         <div style=width:500px><div id=b style='width:min(100%,360px);height:1px'></div></div>\
         <div style=width:100px><div id=c style='width:max(40px,50%);height:1px'></div></div>",
    );
    let width = |id| by_id(&page, id).width;
    assert_eq!((width("a"), width("b"), width("c")), (240.0, 360.0, 50.0));
}

#[test]
fn a_share_of_padding_on_an_absolute_box_is_taken_from_its_container() {
    let page = page(
        "<body style=margin:0><div style=position:relative;width:600px>\
         <div id=a style='position:absolute;top:0;right:0;padding-top:calc(50% - 50px)'>\
         <div style=width:40px;height:10px></div></div></div>",
    );
    let placed = by_id(&page, "a");
    assert_eq!((placed.x, placed.width, placed.height), (560.0, 40.0, 260.0));
}

#[test]
fn an_absolute_block_after_words_stands_on_the_next_line() {
    let page = page(
        "<body style=margin:0><div style=width:300px;line-height:20px>words \
         <a id=a style=position:absolute;display:block>b</a><a id=c style=position:absolute>d</a></div>",
    );
    let (block, inline) = (by_id(&page, "a"), by_id(&page, "c"));
    assert_eq!((block.x, block.y, inline.y), (0.0, 20.0, 0.0));
}

#[test]
fn a_modal_dialog_covers_the_page_and_escape_cancels_it() {
    let html = "<!DOCTYPE html><body><dialog id=\"d\" style=\"width: 200px; height: 100px\">x</dialog>\
        <script>d.showModal();d.onclose = () => console.log('closed')</script>";
    let mut tab = opened(html);
    settle(&mut tab);
    let shown = by_id(tab.page().expect("page"), "d");
    assert!(shown.x > 100.0 && shown.y > 100.0, "{shown:?}");
    press(&mut tab, Key::Escape);
    let logged = |r: &Report| matches!(r, Report::Log(t) if t == "closed");
    assert!(tab.take_reports().iter().any(logged));
}

#[test]
fn the_context_menu_is_offered_unless_the_page_takes_it() {
    let html = "<!DOCTYPE html><body><p id=\"own\">own</p><p id=\"plain\">plain</p>\
        <script>own.oncontextmenu = (e) => { e.preventDefault(); console.log('button ' + e.button) }</script>";
    let mut tab = opened(html);
    settle(&mut tab);
    for (id, offers_menu) in [("own", false), ("plain", true)] {
        let area = by_id(tab.page().expect("page"), id);
        tab.take_reports();
        mouse(
            &mut tab,
            Pointer::Context,
            (area.x + 2.0, area.y + area.height / 2.0),
            false,
        );
        let reports = tab.take_reports();
        assert_eq!(reports.contains(&Report::Menu), offers_menu, "{id}");
        let logged = |r: &Report| matches!(r, Report::Log(t) if t == "button 2");
        assert_eq!(reports.iter().any(logged), !offers_menu, "{id}");
    }
}

#[test]
fn chosen_files_reach_the_page_and_download_links_are_saved() {
    let html = "<!DOCTYPE html><body><input type=\"file\" id=\"pick\" multiple><a id=\"keep\" download=\"a.txt\">keep</a>\
        <script>pick.onchange = async () => { const form = new FormData(); for (const f of pick.files) form.append('f', f); \
        console.log([pick.files.length, pick.files[0].name, await pick.files[0].text(), form.getAll('f').length, pick.value].join(' ')); \
        keep.href = URL.createObjectURL(new Blob(['saved'])); pick.value = ''; console.log('left ' + pick.files.length) }</script>";
    let mut tab = opened(html);
    settle(&mut tab);
    tab.take_reports();
    click(&mut tab, "pick");
    let asked = Report::Pick {
        multiple: true,
        folder: false,
    };
    assert!(tab.take_reports().contains(&asked));
    let file = |path: &str| PickedFile {
        path: path.into(),
        kind: "text/plain".into(),
        bytes: b"hi".to_vec(),
    };
    tab.command(Command::Files(vec![file("one.txt"), file("two.txt")]));
    settle(&mut tab);
    let logged: Vec<String> = tab
        .take_reports()
        .into_iter()
        .filter_map(|r| match r {
            Report::Log(text) => Some(text),
            _ => None,
        })
        .collect();
    assert_eq!(logged, ["2 one.txt hi 2 C:\\fakepath\\one.txt", "left 0"]);
    click(&mut tab, "keep");
    assert!(tab.take_requests().is_empty());
    let saved = Report::Save {
        name: "a.txt".into(),
        bytes: b"saved".to_vec(),
    };
    assert!(tab.take_reports().contains(&saved));
}

#[test]
fn a_growing_item_of_a_column_without_a_height_keeps_its_content() {
    let shown = page(
        "<div style=\"display: flex; flex-direction: column\">\
         <div id=\"grows\" style=\"flex: 1; min-height: 0; overflow: auto\"><div style=\"height: 240px\"></div></div></div>",
    );
    assert_eq!(by_id(&shown, "grows").height, 240.0);
}

#[test]
fn an_absolute_child_of_a_flex_container_takes_its_aligned_place() {
    let shown = page(
        "<div style=\"position: relative; display: flex; align-items: center; justify-content: flex-end; width: 200px; \
         height: 40px; margin: 0\"><div id=\"icon\" style=\"position: absolute; width: 10px; height: 10px\"></div></div>",
    );
    let icon = by_id(&shown, "icon");
    assert_eq!((icon.x, icon.y), (8.0 + 190.0, 8.0 + 15.0));
}

#[test]
fn a_textarea_is_as_tall_as_its_rows_whatever_its_padding() {
    let page = "<style>body{margin:0}textarea{line-height:20px;border:none;border-bottom:8px solid transparent;\
        padding:14px 0 0;box-sizing:border-box;display:flex;outline:none}</style><textarea rows=1></textarea>\
        <textarea rows=3></textarea><script>console.log([...document.querySelectorAll('textarea')]\
        .map((t) => t.getBoundingClientRect().height).join())</script>";
    let log = scripted(page, &[], Duration::from_millis(300));
    assert!(log.iter().any(|l| l == "42,82"), "{log:#?}");
}

const LEAKING_PAGE: &str = "<body><img src='https://evil.example/leak.png'>\
    <form action='https://evil.example/take'></form>\
    <script>setTimeout(() => document.querySelector('form').requestSubmit(), 50)</script>";

fn asked_elsewhere(headers: &[(&str, &str)]) -> Vec<String> {
    let mut tab = Tab::new(fonts(), Instant::now());
    tab.command(Command::Open {
        url: "https://example.com/".into(),
        fresh: false,
    });
    let started = Instant::now();
    let mut asked = Vec::new();
    while started.elapsed() < Duration::from_millis(300) {
        for request in tab.take_requests() {
            if request.url.contains("evil") {
                asked.push(request.url.clone());
            }
            tab.reply(answer_with(request.id, &request.url, headers, LEAKING_PAGE));
        }
        tab.advance(Instant::now());
        std::thread::sleep(Duration::from_millis(2));
    }
    asked
}

#[test]
fn a_content_security_policy_keeps_injected_markup_from_sending_data_away() {
    let rules = [("Content-Security-Policy", "img-src 'self'; form-action 'self'")];
    assert!(!asked_elsewhere(&[]).is_empty());
    assert_eq!(asked_elsewhere(&rules), Vec::<String>::new());
}

#[test]
fn an_element_that_stops_or_starts_being_empty_is_restyled() {
    let page = "<body><style>i{display:block;height:7px}div:empty+i{height:3px}main:empty{height:9px}</style>\
        <main></main><div></div><i></i><script>\
        const heights = () => [document.querySelector('i'), document.querySelector('main')]\
            .map((e) => e.getBoundingClientRect().height).join();\
        const box = document.querySelector('div'), main = document.querySelector('main');\
        setTimeout(() => { const seen = [heights()]; box.append('a'); main.append(document.createElement('b'));\
            seen.push(heights()); box.firstChild.data = 'b'; seen.push(heights());\
            box.textContent = ''; main.textContent = ''; seen.push(heights()); console.log(seen.join(' ')); }, 50)\
        </script>";
    let log = scripted(page, &[], Duration::from_millis(300));
    assert!(log.iter().any(|l| l == "3,9 7,0 7,0 3,9"), "{log:#?}");
}

#[test]
fn background_layers_keep_their_own_boxes() {
    let page = "<body><div style='background:linear-gradient(red,red) padding-box, blue border-box'></div><script>\
        const style = getComputedStyle(document.querySelector('div'));\
        console.log(CSS.supports('background-origin', 'border-box') + ' ' + style.backgroundColor)</script>";
    let log = scripted(page, &[], Duration::from_millis(200));
    assert!(log.iter().any(|l| l == "true rgb(0, 0, 255)"), "{log:#?}");
}

#[test]
fn scripts_scroll_boxes_and_hear_about_it() {
    let page = "<body style='margin:0'><div id=box style='height:100px;overflow-y:scroll'>\
        <div style='height:100px'></div><div id=two style='height:100px'></div><div id=three style='height:100px'></div>\
        </div><script>\
        const box = document.getElementById('box'), at = (id) => Math.round(document.getElementById(id)\
            .getBoundingClientRect().top);\
        let heard = 0; box.addEventListener('scroll', () => heard++);\
        setTimeout(() => { const seen = [box.scrollHeight, box.scrollTop];\
            box.scrollBy({ top: 100 }); seen.push(box.scrollTop, at('two'));\
            document.getElementById('three').scrollIntoView(); seen.push(box.scrollTop, at('three'));\
            box.scrollTo(0, 9999); seen.push(box.scrollTop); box.scrollTop = -5; seen.push(box.scrollTop);\
            setTimeout(() => console.log(seen.join() + ' ' + heard), 20); }, 50)\
        </script>";
    let log = scripted(page, &[], Duration::from_millis(300));
    assert!(log.iter().any(|l| l == "300,0,100,0,200,0,200,0 3"), "{log:#?}");
}

#[test]
fn a_page_hears_the_wheel_and_may_keep_it() {
    let page = "<body style='margin:0'><div id=kept style='height:100px'></div><div style='height:100px'></div>\
        <script>document.getElementById('kept').addEventListener('wheel', (e) => e.preventDefault())</script>";
    let mut tab = opened(page);
    tab.take_reports();
    let mut said = |y: i32, scrolled: bool| {
        tab.command(Command::Wheel {
            x: 10,
            y,
            delta: 110,
            scrolled,
        });
        let reports = tab.take_reports().into_iter();
        let heard = reports.filter_map(|r| match r {
            Report::HoldsWheel(holds) => Some(format!("holds {holds}")),
            Report::Unwheeled { delta, .. } => Some(format!("back {delta}")),
            _ => None,
        });
        heard.collect::<Vec<_>>().join(", ")
    };
    assert_eq!(said(50, true), "holds true");
    assert_eq!(said(50, false), "");
    assert_eq!(said(150, false), "holds false, back 110");
    assert_eq!(said(150, true), "");
}

#[test]
fn what_sticks_out_of_a_child_can_be_scrolled_to() {
    let page = "<body style='margin:0'><div id=box style='display:flex;height:100px;overflow-y:scroll'>\
        <div><div style='height:100px'></div><div id=two style='height:100px'></div></div></div><script>\
        const box = document.getElementById('box'), two = document.getElementById('two');\
        setTimeout(() => { two.scrollIntoView({ block: 'nearest' });\
            console.log(box.scrollHeight + ' ' + box.scrollTop + ' ' + two.getBoundingClientRect().top) }, 50)\
        </script>";
    let log = scripted(page, &[], Duration::from_millis(300));
    assert!(log.iter().any(|l| l == "200 100 0"), "{log:#?}");
}

#[test]
fn a_snapping_box_rests_on_its_items() {
    let page = "<body style='margin:0'><style>#box{height:100px;overflow-y:scroll;scroll-snap-type:y mandatory}\
        #box div{height:90px;margin-bottom:10px;scroll-snap-align:start}</style>\
        <div id=box><div></div><div></div><div></div></div><script>const box = document.getElementById('box');\
        setTimeout(() => { const seen = []; for (const top of [80, 130, 190, 20]) { box.scrollTop = top; \
            seen.push(box.scrollTop) } console.log(seen.join()) }, 50)</script>";
    let log = scripted(page, &[], Duration::from_millis(300));
    assert!(log.iter().any(|l| l == "100,100,200,0"), "{log:#?}");
}

#[test]
fn a_click_is_shown_before_the_queued_scripts_run() {
    let page = "<body><button id=go onclick=\"this.textContent = 'done'\">go</button><p id=count>0</p><script>\
        for (let i = 0; i < 3; i++) setTimeout(() => document.getElementById('count').textContent++, 20000)</script>";
    let urgent = Arc::new(AtomicBool::new(false));
    let mut tab = Tab::new(fonts(), Instant::now());
    tab.heed(urgent.clone());
    tab.command(Command::Open {
        url: "https://example.com/start".into(),
        fresh: false,
    });
    let request = tab.take_requests().remove(0);
    answer(&mut tab, &request, page);
    click(&mut tab, "go");
    urgent.store(true, Ordering::Relaxed);
    let counted = |tab: &Tab| {
        let page = tab.page().expect("page");
        let node = page.document.find(crate::dom::ROOT, "p").expect("p");
        page.document.text_content(node)
    };
    let later = Instant::now() + Duration::from_secs(60);
    let seen: Vec<String> = (0..3)
        .map(|_| {
            tab.advance(later);
            counted(&tab)
        })
        .collect();
    assert_eq!(seen, ["1", "2", "3"]);
}

#[test]
fn a_page_that_changes_its_fragment_while_hearing_of_it_does_not_recurse() {
    let log = scripted(
        "<script>let n = 0; addEventListener('hashchange', () => { if (n++ < 3000) location.hash = 'a' + n; else console.log('done ' + n) }); \
         location.hash = 'start'; console.log('set ' + location.hash)</script>",
        &[],
        Duration::from_secs(20),
    );
    assert_eq!(log, ["set #start", "done 3001"]);
}

#[test]
fn a_click_from_a_script_toggles_a_box_before_it_returns() {
    let log = scripted(
        "<input type=checkbox id=c><input type=radio id=r><script>for (const id of ['c', 'r']) { const box = document.getElementById(id); \
         box.addEventListener('input', (e) => console.log(id + ' input ' + e.isTrusted)); box.onchange = () => console.log(id + ' change ' + box.checked); \
         box.click(); console.log(id + ' back'); box.click() }</script>",
        &[],
        Duration::from_secs(5),
    );
    let expected = [
        "c input true",
        "c change true",
        "c back",
        "c input true",
        "c change false",
        "r input true",
        "r change true",
        "r back",
    ];
    assert_eq!(log, expected);
}

#[test]
fn a_list_of_children_is_one_object_until_the_tree_changes() {
    let log = scripted(
        "<body><div id=d><a></a><b></b></div><script>const d = document.getElementById('d'), first = d.childNodes; \
         console.log(first === d.childNodes, first.length); d.appendChild(document.createElement('i')); \
         console.log(first === d.childNodes, d.childNodes.length); d.firstChild.remove(); console.log(d.childNodes[0].localName); \
         const loose = document.createElement('div'); const none = loose.childNodes.length; loose.append('x'); \
         console.log(none, loose.childNodes.length)</script>",
        &[],
        Duration::from_secs(5),
    );
    assert_eq!(log, ["true 2", "false 3", "b", "0 1"]);
}

#[test]
fn an_svg_tells_where_its_points_are_on_the_screen() {
    let log = scripted(
        "<body style='margin:0'><svg width=200 height=100 viewBox='0 0 100 50'><g transform='translate(10,5)'><rect id=r /></g></svg>\
         <script>const r = document.getElementById('r'), m = r.getScreenCTM(); console.log(m.a, m.e, m.f); \
         const p = r.ownerSVGElement.createSVGPoint(); p.x = 40; p.y = 30; const at = p.matrixTransform(m.inverse()); console.log(at.x, at.y)</script>",
        &[],
        Duration::from_secs(5),
    );
    assert_eq!(log, ["2 20 10", "10 10"]);
}

#[test]
fn a_sandboxed_document_asks_as_no_one() {
    let mut tab = opened(
        "<iframe sandbox='allow-scripts' srcdoc=\"<script>fetch('https://example.com/secret')</script>\"></iframe>",
    );
    let mut asked = Vec::new();
    for _ in 0..50 {
        tab.advance(Instant::now() + Duration::from_millis(100));
        asked.extend(tab.take_requests());
    }
    let request = asked
        .iter()
        .find(|r| r.url.ends_with("/secret"))
        .expect("the fetch of the frame");
    assert_eq!(request.page.as_deref(), Some(hxweb_wire::OPAQUE_PAGE));
}

#[test]
fn a_sheet_can_hide_the_marker_of_a_summary() {
    let shown = |css: &str| {
        let page = page(&format!(
            "<style>{css}</style><details><summary>more</summary></details>"
        ));
        page.frames.iter().filter(|f| f.marker.is_some()).count()
    };
    assert_eq!(shown(""), 1);
    assert_eq!(shown("summary::-webkit-details-marker { display: none }"), 0);
    assert_eq!(shown("summary::marker { content: '' }"), 0);
}

#[test]
fn custom_properties_are_inherited_overridden_and_dropped() {
    let many: String = (0..80).map(|i| format!("--v{i}: {i}px;")).collect();
    let page = page(&format!(
        "<style>:root {{ {many} }} div {{ --v1: 100px; --v2: var(--v3); --v4: var(--nothing); --v5: initial }} \
         span {{ --v1: 1px; --own: var(--v1) }}</style><div id=a><span id=b><b id=c></b></span></div>"
    ));
    let value = |id: &str, name: &str| page.variable(page.document.by_id(id).expect("element"), name);
    assert_eq!(value("a", "--v1"), "100px");
    assert_eq!(value("a", "--v2"), "3px");
    assert_eq!(value("a", "--v4"), "");
    assert_eq!(value("a", "--v5"), "5px");
    assert_eq!(value("a", "--v79"), "79px");
    assert_eq!(value("c", "--v1"), "1px");
    assert_eq!(value("c", "--own"), "1px");
    assert_eq!(value("c", "--v2"), "3px");
}

#[test]
fn one_click_opens_one_tab_however_often_a_script_asks() {
    let mut tab = opened("<button id=b onclick=\"open('/a'); open('/b'); setTimeout(() => open('/c'))\">go</button>");
    click(&mut tab, "b");
    tab.advance(Instant::now() + Duration::from_millis(100));
    let opened = tab
        .take_reports()
        .into_iter()
        .filter(|r| matches!(r, Report::OpenTab(_)))
        .count();
    assert_eq!(opened, 1);
}

#[test]
fn the_summary_of_a_closed_details_is_matched_under_it() {
    let marked = |css: &str| {
        let page = page(&format!(
            "<style>{css}</style><x><details><summary>more</summary></details></x>"
        ));
        page.frames.iter().filter(|f| f.marker.is_some()).count()
    };
    assert_eq!(marked(""), 1);
    assert_eq!(marked("x>details>summary { list-style: none }"), 0);
    assert_eq!(marked("x details summary { list-style: none }"), 0);
}

#[test]
fn text_set_as_the_html_of_a_raw_element_stays_text() {
    let tab = opened(
        "<p id=out></p><script>const read = (tag, html) => { const e = document.createElement(tag); e.innerHTML = html; \
         return e.childNodes.length + ':' + e.textContent; }; document.getElementById('out').textContent = \
         [read('script', 'a<b&&c>d &amp;'), read('style', 'p>q{}'), read('textarea', '<i>&amp;'), read('div', '<i>x</i>')]\
         .join('|');</script>",
    );
    let page = tab.page().expect("page");
    let out = page.document.by_id("out").expect("out");
    assert_eq!(page.document.text_content(out), "1:a<b&&c>d &amp;|1:p>q{}|1:<i>&|1:x");
}

#[test]
fn a_picture_from_another_site_stays_unread_without_cors() {
    let html = "<body><script>\
        const read = (image) => new Promise((done) => {\
            image.onload = () => {\
                const context = document.createElement('canvas').getContext('2d');\
                context.drawImage(image, 0, 0);\
                try { context.getImageData(0, 0, 1, 1); done('read') } catch (error) { done(error.name) }\
            };\
        });\
        const plain = new Image(), asked = new Image();\
        asked.crossOrigin = 'anonymous';\
        Promise.all([read(plain), read(asked)]).then((found) => console.log(found.join()));\
        plain.src = 'https://other.example/a.png';\
        asked.src = 'https://other.example/b.png';\
        </script>";
    let mut tab = opened(html);
    let picture = crate::png::encode(1, 1, &[1, 2, 3, 255]);
    let mut asked = Vec::new();
    let mut log = Vec::new();
    for _ in 0..50 {
        for request in tab.take_requests() {
            asked.push((request.url.clone(), request.credentials));
            tab.reply(Reply {
                id: request.id,
                outcome: Ok(Response {
                    status: 200,
                    url: request.url,
                    headers: vec![("Access-Control-Allow-Origin".into(), "*".into())],
                    cookies: None,
                    body: picture.clone(),
                }),
            });
        }
        settle(&mut tab);
        log.extend(tab.take_reports().into_iter().filter_map(|r| match r {
            Report::Log(text) => Some(text),
            _ => None,
        }));
    }
    asked.sort_by(|a, b| a.0.cmp(&b.0));
    assert_eq!(
        asked,
        [
            ("https://other.example/a.png".into(), Credentials::Include),
            ("https://other.example/b.png".into(), Credentials::SameOrigin),
        ]
    );
    assert!(log.iter().any(|l| l == "SecurityError,read"), "{log:?}");
}

#[test]
fn a_missing_variable_unsets_the_property() {
    let log = scripted(
        "<style>body{font-size:14px} #a{font-size:var(--no)} #b{font:var(--no)} #c{margin:var(--no)}\
         #d{--x:12;font-size:var(--x)} #e{--f:normal Arial,serif;font:var(--f)}</style><h2 id=a>a</h2><h2 id=b>b</h2><h2 id=c>c</h2><h2 id=d>d</h2><h2 id=e>e</h2><script>\
         const of = (id) => getComputedStyle(document.getElementById(id));\
         console.log([of('a').fontSize, of('b').fontSize, of('b').fontWeight, of('c').marginTop, of('d').fontSize, of('e').fontSize].join())\
         </script>",
        &[],
        Duration::from_millis(400),
    );
    assert!(log.iter().any(|l| l == "14px,14px,400,0px,14px,14px"), "{log:?}");
}

#[test]
fn a_streamed_template_replaces_its_placeholder() {
    let log = scripted(
        "<body><div id=here></div><template><p>streamed</p></template><script>\
         const part = document.adoptNode(document.querySelector('template').content);\
         customElements.upgrade(part);\
         document.getElementById('here').replaceWith(part);\
         console.log(document.body.querySelector('p').textContent)\
         </script>",
        &[],
        Duration::from_millis(400),
    );
    assert!(log.iter().any(|l| l == "streamed"), "{log:?}");
}

#[test]
fn an_element_is_found_under_a_point() {
    let log = scripted(
        "<body style='margin:0'><div id=under style='height:50px'><span>words</span></div>\
         <div id=host></div><script>\
         const root = document.getElementById('host').attachShadow({ mode: 'open' });\
         root.innerHTML = '<p style=\"margin:0;height:40px\">inside</p>';\
         const at = (x, y) => { const e = document.elementFromPoint(x, y); return e ? e.id || e.tagName : e };\
         console.log([at(5, 5), at(200, 30), at(5, 60), root.elementFromPoint(5, 60).tagName, at(-1, 0),\
           document.elementsFromPoint(200, 30).map((e) => e.id || e.tagName).join()].join(' '))\
         </script>",
        &[],
        Duration::from_millis(400),
    );
    assert!(log.iter().any(|l| l == "SPAN under host P  under,BODY,HTML"), "{log:?}");
}

#[test]
fn a_captured_pointer_stays_with_its_element() {
    let work = || {
        let mut tab = opened(
            "<body style='margin:0'><div id=knob style='height:40px'></div><div style='height:40px'></div><script>\
             const knob = document.getElementById('knob'), heard = [];\
             knob.onpointerdown = (e) => knob.setPointerCapture(e.pointerId);\
             for (const kind of ['pointermove', 'pointerup', 'click', 'lostpointercapture'])\
               knob.addEventListener(kind, () => heard.push(kind + knob.hasPointerCapture(1)));\
             addEventListener('keydown', () => console.log(heard.join()))</script>",
        );
        mouse(&mut tab, Pointer::Press, (5.0, 5.0), false);
        mouse(&mut tab, Pointer::Move, (5.0, 60.0), false);
        mouse(&mut tab, Pointer::Release, (5.0, 60.0), false);
        settle(&mut tab);
        tab.take_reports();
        press(&mut tab, Key::Enter);
        let logged = tab.take_reports().into_iter().find_map(|r| match r {
            Report::Log(text) => Some(text),
            _ => None,
        });
        assert_eq!(
            logged.as_deref(),
            Some("pointermovetrue,pointeruptrue,lostpointercapturefalse,clickfalse")
        );
    };
    let engine = std::thread::Builder::new().stack_size(crate::STACK_SIZE).spawn(work);
    engine.expect("a thread").join().expect("the page works");
}

#[test]
fn a_bottom_sticky_box_rises_into_view() {
    let mut changed = page(
        "<body style='margin:0'><div style='display:flex'><nav style='position:sticky;bottom:0;align-self:flex-end'>\
         <div id=low style='width:50px;height:40px'></div></nav><div style='height:2000px'></div></div>",
    );
    changed.update();
    let painted = &changed.painted;
    let low = changed.document.by_id("low").expect("box");
    let found = |top: i32, y: f32| painted.find(10.0, y, top, &|_| 0).map(|hit| hit.0);
    let bottom = changed.medium.height - 1.0;
    assert_eq!(found(0, bottom), Some(low));
    assert_eq!(found(500, bottom), Some(low));
    assert_ne!(found(0, 1.0), Some(low));
}

#[test]
fn an_empty_box_with_a_ratio_takes_its_room() {
    let shown = page(
        "<body style='margin:0'><div id=all style='width:100px'><div style='aspect-ratio:1/1'></div>\
         <div id=after style='height:20px'></div></div>",
    );
    assert_eq!(by_id(&shown, "after").y, 100.0);
    assert_eq!(by_id(&shown, "all").height, 120.0);
}

const PATCHED: &str = "<style>\
    .flex { display: flex; gap: 4px } .column { flex-direction: column } .grid { display: grid; grid-template-columns: 1fr 2fr 80px }\
    .float { float: left; width: 90px } .right { float: right; width: 30% } .clear { clear: both } .wide { padding: 13px; margin: 7px 0 }\
    .tall { height: 70px } .half { width: 50%; height: 50% } .abs { position: absolute; right: 5px; bottom: 9px }\
    .rel { position: relative; top: 3px } .big { font-size: 23px } .gone { display: none } .line { display: inline-block; vertical-align: middle }\
    .columns { column-count: 2 } .clamp { display: -webkit-box; -webkit-line-clamp: 2; -webkit-box-orient: vertical; overflow: hidden }\
    .cut { white-space: nowrap; overflow: hidden; text-overflow: ellipsis } .middle { vertical-align: middle; height: 60px }\
    .stretch { flex: 1; min-height: 120px } .contents { display: contents } .red { color: red }\
    .numbered { counter-reset: part } h3 { counter-increment: part } h3::before { content: counter(part) '. ' }\
    .quoted::before, q::before { content: open-quote } .quoted::after, q::after { content: close-quote }\
    p:empty { height: 9px } h3 + p { margin-left: 5px } div:has(> h3) { padding-left: 3px }</style>\
    <body><div class=rel><p>one two <b>three</b> four</p><span>aside</span></div>\
    <div class='flex'><div class=stretch><p>first words in a box</p><p>second words</p></div><aside><ul><li>a<li>b</ul></aside></div>\
    <div class=grid><p>cell</p><section><h2>title</h2><p>text of the cell</p></section><p>third</p><p>fourth one</p></div>\
    <div class=float>floating words</div><p>text around the floating box goes here and goes on for some time so that it wraps</p>\
    <table><tr><td class=middle>one<td><p>two</p><p>lines</p></tr><tr><td colspan=2>below</tr></table>\
    <div class=columns><p>alpha</p><div><p>beta</p><p>gamma</p></div><p>delta</p></div>\
    <button>press <i>me</i></button><select><option>one<option>another</select><textarea rows=3>typed</textarea>\
    <fieldset><legend>name</legend><p>inside</p></fieldset><p class=cut>a line that is much too long for the place it has been given here, so it is cut at the end of the page</p>\
    <section class=numbered><h3>first</h3><p>text</p><h3>second</h3><div><h3>third</h3></div></section><ol start=4><li>four<li value=9>nine<li>ten</ol>\
    <details><summary>short</summary><p>long story</p></details><details open><summary>short</summary><p>long story</p></details>\
    <p class=quoted>quoted <q>inner</q></p><svg width=40 height=30><g id=mark><rect width=9 height=9 /></g><use href='#mark' /></svg>\
    <article><template shadowrootmode=open><style>b { color: blue }</style><b><slot name=top></slot></b><p><slot>nothing</slot></p></template>\
    <i slot=top>top</i><span>slotted</span></article><img src=x.png alt=picture><input value=typed><input placeholder=hint>\
    <picture><source srcset=y.png><img src=z.png></picture>";

const CLASSES: [&str; 22] = [
    "",
    "flex",
    "flex column",
    "grid",
    "float",
    "right",
    "clear",
    "wide",
    "tall",
    "half",
    "abs",
    "rel",
    "big",
    "gone",
    "line",
    "columns",
    "clamp",
    "cut",
    "middle",
    "stretch",
    "contents",
    "red",
];

const PATCHES: [(&str, Option<&str>); 10] = [
    ("open", Some("")),
    ("open", None),
    ("start", Some("7")),
    ("value", Some("3")),
    ("slot", Some("top")),
    ("slot", None),
    ("style", Some("margin-top: 6px")),
    ("style", Some("color: green")),
    ("hidden", Some("")),
    ("alt", Some("other")),
];

fn geometry(page: &Page) -> Vec<String> {
    let frames = page.frames.iter().enumerate();
    frames
        .map(|(index, f)| {
            let tag = f.node.map(|n| page.document.tag(n));
            let lines: Vec<_> = f.placed_lines().collect();
            format!(
                "{index} {tag:?} {:?} {:?} {:?} {:?} {lines:?} {:?} {:?}",
                f.bounds(),
                f.content_height,
                f.baseline,
                f.text(),
                f.children,
                f.marker
            )
        })
        .collect()
}

fn patch(page: &mut Page, mut dice: impl FnMut(usize) -> usize) {
    let body = page
        .document
        .descendants(crate::dom::ROOT)
        .find(|n| page.document.is(*n, "body"))
        .expect("body");
    let elements: Vec<_> = page
        .document
        .descendants(body)
        .filter(|n| page.document.element(*n).is_some())
        .collect();
    let picked = elements[dice(elements.len())];
    match dice(6) {
        5 => {
            let (name, value) = PATCHES[dice(PATCHES.len())];
            page.document.set_attribute(picked, name, value);
        }
        0 | 1 => page
            .document
            .set_attribute(picked, "class", Some(CLASSES[dice(CLASSES.len())])),
        2 => {
            let fresh = page.document.create_element(["p", "div", "span", "li", "b"][dice(5)]);
            page.document.append_text(fresh, ["new", "some new words", ""][dice(3)]);
            let before = page.document.children(picked).next();
            page.document.insert_before(picked, fresh, before);
        }
        3 if elements.len() > 25 => page.document.detach(picked),
        3 => {
            page.document.append(body, picked);
        }
        _ => page
            .document
            .append_text(picked, [" more", " and more text at the end", " x"][dice(3)]),
    }
}

#[test]
fn a_patched_layout_equals_a_new_one() {
    const SEEDS: u32 = 60;
    const STEPS: usize = 40;
    for seed in 1..=SEEDS {
        let (mut patched, mut renewed) = (page(PATCHED), page(PATCHED));
        for step in 0..STEPS {
            for (page, renews) in [(&mut patched, false), (&mut renewed, true)] {
                let mut state = seed.wrapping_mul(2_654_435_761) ^ (step as u32).wrapping_mul(40_503) | 1;
                patch(page, |sides| {
                    state ^= state << 13;
                    state ^= state >> 17;
                    state ^= state << 5;
                    state as usize % sides.max(1)
                });
                if renews {
                    page.forget_layout();
                }
                page.update();
            }
            let (now, wanted) = (geometry(&patched), geometry(&renewed));
            let difference = now.iter().zip(&wanted).find(|(a, b)| a != b);
            assert!(difference.is_none(), "seed {seed}, step {step}: {difference:#?}");
            assert_eq!(now.len(), wanted.len());
            let mut dressed = patched.frames.iter().zip(&renewed.frames);
            assert!(dressed.all(|(a, b)| *a.style == *b.style), "seed {seed}, step {step}");
            let (now, wanted) = (&patched.looks.styles, &renewed.looks.styles);
            let extra = now.keys().find(|n| !wanted.contains_key(n));
            let missing = wanted.keys().find(|n| !now.contains_key(n));
            let place = |n: &crate::dom::NodeId| {
                let tags = patched.document.flat_ancestors(*n).map(|a| patched.document.tag(a));
                tags.collect::<Vec<_>>()
            };
            let different = (extra.map(place), missing.map(place));
            assert_eq!(different, (None, None), "seed {seed}, step {step}");
            assert!(wanted.iter().all(|(node, style)| *now[node] == **style));
        }
    }
}

const COPY_PAGE: &str = "<body><button id=modern>Copy</button><button id=old>Copy</button><button id=custom>Copy</button>\
    <input id=typed value='прапор 🇺🇦 тут'><p id=late>Copy</p><script>\
    const early = navigator.clipboard.writeText('stolen').then(() => 'allowed', (e) => e.name);\
    modern.onclick = () => navigator.clipboard.writeText('modern text').then(() => { modern.title = 'done'; });\
    old.onclick = () => { const t = document.createElement('textarea'); t.value = 'старий спосіб'; document.body.append(t);\
      t.select(); old.title = String(document.execCommand('copy')); t.remove(); };\
    custom.onclick = () => { document.addEventListener('copy', (e) => { e.clipboardData.setData('text/plain', 'own'); e.preventDefault(); }, { once: true });\
      document.execCommand('copy'); };\
    late.onclick = async () => { typed.focus(); typed.setSelectionRange(0, 6); late.title = await early; setTimeout(() => { late.title += ' ' + typed.selectionStart + ' ' + typed.selectionEnd; }, 1); };\
    </script>";

#[test]
fn sites_copy_only_after_a_click() {
    let mut tab = opened(COPY_PAGE);
    settle(&mut tab);
    let mut copied_by = |id: &str| {
        tab.take_reports();
        click(&mut tab, id);
        settle(&mut tab);
        let title = {
            let page = tab.page().expect("page");
            let node = page.document.by_id(id).expect("node");
            page.document.attribute(node, "title").unwrap_or("").to_string()
        };
        let copied = tab.take_reports().into_iter().find_map(|r| match r {
            Report::Copied(text) => Some(text),
            _ => None,
        });
        (copied, title)
    };
    assert_eq!(copied_by("modern"), (Some("modern text".into()), "done".into()));
    assert_eq!(copied_by("old"), (Some("старий спосіб".into()), "true".into()));
    assert_eq!(copied_by("custom").0, Some("own".into()));
    assert_eq!(copied_by("late"), (None, "NotAllowedError 0 6".into()));
    assert_eq!(copied(&mut tab, false), Some("прапор".into()));
}

#[test]
fn the_answer_to_a_sent_form_comes_back_without_sending_it_again() {
    let work = || {
        let mut tab = Tab::new(fonts(), Instant::now());
        let open = |tab: &mut Tab, url: &str| {
            tab.command(Command::Open {
                url: url.into(),
                fresh: false,
            });
            tab.take_requests().remove(0)
        };
        let request = open(&mut tab, "https://example.com/find");
        let form = "<form id=f method=post><input name=q value=rust></form><script>f.submit()</script>";
        answer(&mut tab, &request, form);
        settle(&mut tab);
        let sent = tab.take_requests().remove(0);
        assert_eq!((sent.method.as_str(), sent.body.as_slice()), ("POST", &b"q=rust"[..]));
        answer(&mut tab, &sent, "<title>rust found</title>");
        settle(&mut tab);
        let kept = tab.take_reports().into_iter().find_map(|r| match r {
            Report::Kept(answer) => Some(answer),
            _ => None,
        });
        let request = open(&mut tab, "https://example.org/");
        answer(&mut tab, &request, "<title>elsewhere</title>");
        settle(&mut tab);
        tab.take_reports();
        tab.command(Command::Recall {
            answer: kept.expect("the answer is kept"),
            url: "https://example.com/find".into(),
        });
        settle(&mut tab);
        assert!(tab.take_requests().is_empty());
        let reports = tab.take_reports();
        assert!(reports.contains(&Report::Title("rust found".into())));
    };
    let engine = std::thread::Builder::new().stack_size(crate::STACK_SIZE).spawn(work);
    engine.expect("a thread").join().expect("the answer is shown again");
}
