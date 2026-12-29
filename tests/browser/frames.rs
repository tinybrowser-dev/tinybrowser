// https://html.spec.whatwg.org/multipage/document-sequences.html#child-navigable

use std::io::Write;
use std::net::SocketAddr;
use std::sync::mpsc;
use std::thread;
use std::time::Duration;

use serde_json::{Value, json};

use crate::fixture::{
    Fixture, Page, TestServer, attach, create_target, evaluate, load_page, navigate, ok, open_page,
    poll_until, read_request_head, server, start_daemon,
};

const CHILD: &[u8] = b"<!doctype html><p id=child title=kept>child</p>";
const BUSY_CHILD: &[u8] = b"<!doctype html><script>
const end = performance.now() + 50;
while (performance.now() < end);
parent.seen_by_child = parent.frames_seen;
</script>";
const POSTING_CHILD: &[u8] =
    b"<!doctype html><script>onload = () => parent.postMessage('loaded', '*');</script>";

fn blank_server() -> TestServer {
    TestServer::start(
        vec![
            ("/", ok("text/html", b"<!doctype html><body></body>")),
            ("/child", ok("text/html", CHILD)),
            (
                "/form",
                ok("text/html", b"<!doctype html><form action=/child>"),
            ),
            ("/busy", ok("text/html", BUSY_CHILD)),
            ("/posting", ok("text/html", POSTING_CHILD)),
        ],
        Some("/beacon"),
    )
}

fn open_blank(name: &str) -> (TestServer, Fixture, cdp::Client, String) {
    let server = blank_server();
    let (fixture, client, session) = open_page(name, &format!("http://{}/", server.address()));
    (server, fixture, client, session)
}

fn in_frame(client: &mut cdp::Client, session: &str, source: &str) -> Value {
    evaluate(
        client,
        session,
        &format!(
            "(async () => {{
                const frame = document.createElement('iframe');
                const loaded = () => new Promise(resolve => {{ frame.onload = resolve; }});
                document.body.append(frame);
                {source}
            }})()"
        ),
    )
}

// https://www.rfc-editor.org/rfc/rfc9112#section-6.3 — answers `/child` with a body that ends, or with `/cut` breaks off, only when the sender is used.
fn start_split_server() -> (SocketAddr, mpsc::Sender<()>) {
    let (listener, address) = server();
    let (finish, finished) = mpsc::channel();
    thread::spawn(move || {
        for mut stream in listener.incoming().flatten() {
            let Some(head) = read_request_head(&mut stream) else {
                continue;
            };
            let first = "<!doctype html><p id=first>one</p>";
            let last = "<p id=last>two</p>";
            let framed = head.starts_with("GET /child") || head.starts_with("GET /cut");
            let length = if framed { first.len() + last.len() } else { 0 };
            let _ = write!(
                stream,
                "HTTP/1.1 200 OK\r\nContent-Type: text/html;charset=utf-8\r\nConnection: close\r\n\
                 Content-Length: {length}\r\n\r\n"
            );
            if framed {
                let _ = stream.write_all(first.as_bytes());
                let _ = finished.recv();
                if head.starts_with("GET /child") {
                    let _ = stream.write_all(last.as_bytes());
                }
            }
        }
    });
    (address, finish)
}

// https://html.spec.whatwg.org/multipage/document-lifecycle.html#navigate-html
#[test]
fn an_iframe_parses_its_body_as_the_bytes_arrive() {
    for (path, whole) in [("/child", true), ("/cut", false)] {
        let (address, finish) = start_split_server();
        let (_fixture, mut client, session) =
            open_page("tinybrowser-frame-stream", &format!("http://{address}/"));
        evaluate(
            &mut client,
            &session,
            &format!(
                "void (window.loads = 0, window.frame = document.createElement('iframe'),
                 frame.src = '{path}', frame.onload = () => loads++, document.body.append(frame))"
            ),
        );
        let state = "[!!frame.contentDocument.getElementById('first'),
            !!frame.contentDocument.getElementById('last'),
            frame.contentDocument.readyState, loads,
            performance.getEntriesByType('resource').length]";
        poll_until("the first part of the iframe", || {
            (evaluate(&mut client, &session, state) == json!([true, false, "loading", 0, 0]))
                .then_some(())
        });
        finish.send(()).expect("the server waits");
        poll_until("the end of the iframe", || {
            (evaluate(&mut client, &session, state) == json!([true, whole, "complete", 1, 1]))
                .then_some(())
        });
    }
}

// https://webidl.spec.whatwg.org/#internally-create-a-new-object-implementing-the-interface
#[test]
fn nodes_of_an_untouched_iframe_belong_to_its_own_window() {
    let (_server, _fixture, mut client, session) = open_blank("tinybrowser-frame-realm");
    assert_eq!(
        in_frame(
            &mut client,
            &session,
            "frame.src = '/child';
             await loaded();
             const child = frame.contentDocument.getElementById('child');
             const title = child.getAttributeNode('title');
             const inner = frame.contentWindow;
             return [title.value, title instanceof inner.Attr, title instanceof Attr,
                 child instanceof inner.HTMLParagraphElement, frame.contentDocument.location.pathname,
                 inner instanceof inner.Window, inner.constructor === inner.Window];"
        ),
        json!(["kept", true, false, true, "/child", true, true])
    );
}

// https://html.spec.whatwg.org/multipage/browsing-the-web.html#unload
#[test]
fn removing_an_iframe_runs_the_unload_listeners_of_the_page_that_removes_it() {
    let (_server, _fixture, mut client, session) = open_blank("tinybrowser-frame-unload");
    assert_eq!(
        in_frame(
            &mut client,
            &session,
            "const seen = [];
             frame.contentWindow.addEventListener('pagehide', () => {
                 seen.push('pagehide');
                 document.body.append('changed');
             });
             frame.contentWindow.onunload = () => seen.push('unload');
             frame.remove();
             return [seen, document.body.textContent];"
        ),
        json!([["pagehide", "unload"], "changed"])
    );
}

// https://html.spec.whatwg.org/multipage/iframe-embed-object.html#the-iframe-element:html-element-removing-steps
// https://dom.spec.whatwg.org/#concept-node-adopt
// https://dom.spec.whatwg.org/#dom-parentnode-movebefore
#[test]
fn a_moved_iframe_gets_a_new_window_unless_move_before_moves_it() {
    let (_server, _fixture, mut client, session) = open_blank("tinybrowser-frame-move");
    assert_eq!(
        in_frame(
            &mut client,
            &session,
            "const parent = document.body;
             const other = parent.appendChild(document.createElement('div'));
             const outer = document.createElement('div');
             parent.append(outer);
             const moves = {
                 append: () => parent.append(frame),
                 appendChild: () => parent.appendChild(frame),
                 insertBefore: () => parent.insertBefore(frame, other),
                 before: () => other.before(frame),
                 several: () => parent.append(frame, 'text'),
                 otherParent: () => other.appendChild(frame),
                 ancestor: () => { outer.append(frame); parent.append(outer); },
                 replaceChild: () => parent.replaceChild(frame, parent.appendChild(document.createElement('p'))),
                 replaceItself: () => parent.replaceChild(frame, frame),
                 replaceWith: () => { const p = parent.appendChild(document.createElement('p')); p.replaceWith(frame); },
                 replaceChildren: () => other.replaceChildren(frame),
                 range: () => { const range = new Range(); range.setStart(parent, 0); range.insertNode(frame); },
                 moveBefore: () => parent.moveBefore(frame, null),
             };
             const kept = [];
             for (const [name, move] of Object.entries(moves)) {
                 parent.append(frame);
                 const before = frame.contentWindow;
                 let hidden = 0;
                 before.addEventListener('pagehide', () => hidden++);
                 move();
                 if (frame.contentWindow === null) kept.push(name + ' lost the window');
                 if (frame.contentWindow === before || hidden !== 1) kept.push(name);
             }
             return kept;"
        ),
        json!(["moveBefore"])
    );
}

// https://url.spec.whatwg.org/#concept-url-blob-entry
// https://w3c.github.io/FileAPI/#dfn-revokeObjectURL
// https://html.spec.whatwg.org/multipage/nav-history-apis.html#dom-opener
#[test]
fn a_navigation_keeps_the_blob_its_url_named_when_the_url_is_revoked() {
    let (_server, _fixture, mut client, session) = open_blank("tinybrowser-blob-revoke");
    assert_eq!(
        in_frame(
            &mut client,
            &session,
            "const channel = new BroadcastChannel('blob');
             const starts = {
                 src: url => { frame.src = url; },
                 inserted: url => {
                     const inserted = document.createElement('iframe');
                     inserted.src = url;
                     document.body.append(inserted);
                 },
                 location: url => { frame.contentWindow.location = url; },
                 open: url => { open(url); },
                 disowned: url => {
                     const popup = open();
                     popup.opener = null;
                     if (popup.opener !== null) throw new Error('the popup keeps its opener');
                     popup.location = url;
                 },
                 link: url => {
                     const link = document.createElement('a');
                     link.href = url;
                     link.target = '_blank';
                     document.body.append(link);
                     link.click();
                 },
             };
             const shown = [];
             for (const [name, start] of Object.entries(starts)) {
                 const message = new Promise(resolve => {
                     channel.onmessage = event => resolve(event.data);
                     setTimeout(resolve, 3000, name + ' showed nothing');
                 });
                 const page = `<script>new BroadcastChannel('blob').postMessage('${name}')</script>`;
                 const url = URL.createObjectURL(new Blob([page], { type: 'text/html' }));
                 start(url);
                 URL.revokeObjectURL(url);
                 shown.push(await message);
             }
             return shown;"
        ),
        json!(["src", "inserted", "location", "open", "disowned", "link"])
    );
}

// https://html.spec.whatwg.org/multipage/iframe-embed-object.html#potentially-delays-the-load-event
// https://html.spec.whatwg.org/multipage/parsing.html#ready-for-post-load-tasks
#[test]
fn a_page_loads_after_its_iframes_also_when_one_opens_its_stream_in_its_load_event() {
    let (_server, _fixture, mut client, session) = open_blank("tinybrowser-load-order");
    assert_eq!(
        in_frame(
            &mut client,
            &session,
            "const pages = {
                 src: '<iframe src=/child onload=parent.order.push(1)></iframe>',
                 srcdoc: '<iframe srcdoc=x onload=parent.order.push(1)></iframe>',
                 opened: '<iframe srcdoc=\"<body onload=document.open()>\" onload=parent.order.push(1)></iframe>',
             };
             const orders = {};
             for (const [name, page] of Object.entries(pages)) {
                 window.order = [];
                 frame.srcdoc = `<body onload='parent.order.push(2)'>${page}`;
                 await Promise.race([loaded(), new Promise(resolve => setTimeout(resolve, 3000))]);
                 orders[name] = order;
             }
             return orders;"
        ),
        json!({ "src": [1, 2], "srcdoc": [1, 2], "opened": [1, 2] })
    );
}

// https://github.com/whatwg/html/issues/11562
#[test]
fn the_later_of_a_reload_and_a_navigation_wins() {
    let (_server, _fixture, mut client, session) = open_blank("tinybrowser-reload-order");
    assert_eq!(
        in_frame(
            &mut client,
            &session,
            "const show = async () => {
                 frame.src = '/form';
                 await loaded();
                 return frame.contentWindow;
             };
             const orders = {
                 submitLast: page => { page.location.reload(); page.document.forms[0].submit(); },
                 reloadLast: page => { page.document.forms[0].submit(); page.location.reload(); },
                 locationLast: page => { page.history.go(0); page.location = '/child'; },
                 srcThenReload: page => { frame.src = '/child'; page.location.reload(); },
             };
             const ended = {};
             for (const [name, order] of Object.entries(orders)) {
                 order(await show());
                 await loaded();
                 await new Promise(resolve => setTimeout(resolve, 100));
                 ended[name] = frame.contentWindow.location.pathname;
             }
             return ended;"
        ),
        json!({
            "submitLast": "/child",
            "reloadLast": "/form",
            "locationLast": "/child",
            "srcThenReload": "/form"
        })
    );
}

// https://w3c.github.io/beacon/#sec-sendBeacon-method
// https://html.spec.whatwg.org/multipage/document-lifecycle.html#destroy-a-document
#[test]
fn many_short_lived_iframes_fit_in_one_task_and_send_their_beacons() {
    let server = blank_server();
    let (_fixture, mut client) =
        start_daemon("tinybrowser-frame-reuse", &["--js-heap-limit", "80"]);
    let url = format!("http://{}/", server.address());
    let session = load_page(&mut client, &url, Duration::from_secs(10));
    server.release();
    assert_eq!(
        evaluate(
            &mut client,
            &session,
            "(() => {
                let sent = 0;
                for (let index = 0; index < 60; index++) {
                    const frame = document.body.appendChild(document.createElement('iframe'));
                    const body = index < 20 ? new ArrayBuffer(4) : null;
                    if (body !== null) sent += frame.contentWindow.navigator.sendBeacon('/beacon', body);
                    frame.contentDocument.body.append(String(index));
                    frame.remove();
                }
                return sent;
            })()",
        ),
        json!(20)
    );
    poll_until("every beacon of a removed iframe", || {
        (server.history("/beacon").len() == 20).then_some(())
    });
}

// https://html.spec.whatwg.org/multipage/iframe-embed-object.html#iframe-load-event-steps
#[test]
fn a_blob_document_fires_one_load() {
    let (_server, _fixture, mut client, session) = open_blank("tinybrowser-frame-blob");
    assert_eq!(
        in_frame(
            &mut client,
            &session,
            "let loads = 0;
             frame.onload = () => { loads++; };
             frame.src = URL.createObjectURL(new Blob(['<p>blob'], { type: 'text/html' }));
             await new Promise(resolve => setTimeout(resolve, 200));
             return [loads, frame.contentDocument.body.textContent];"
        ),
        json!([1, "blob"])
    );
}

// https://html.spec.whatwg.org/multipage/window-object.html#windowproxy-delete
#[test]
fn deleting_through_a_window_proxy_deletes_from_its_window() {
    let (_server, _fixture, mut client, session) = open_blank("tinybrowser-frame-delete");
    assert_eq!(
        in_frame(
            &mut client,
            &session,
            "frame.src = '/child';
             await loaded();
             frame.contentWindow.marker = 1;
             const deleted = delete frame.contentWindow.marker;
             return [deleted, 'marker' in frame.contentWindow, delete frame.contentWindow[0]];"
        ),
        json!([true, false, true])
    );
}

// https://html.spec.whatwg.org/multipage/browsers.html#crossoriginset-(-o,-p,-v,-receiver-)
#[test]
fn a_cross_origin_window_takes_a_new_location_and_nothing_else() {
    let (server, _fixture, mut client, session) = open_blank("tinybrowser-frame-location");
    let other = format!("http://localhost:{}", server.address().port());
    assert_eq!(
        in_frame(
            &mut client,
            &session,
            &format!(
                "frame.src = '{other}/child';
                 await loaded();
                 const refused = [];
                 for (const attempt of [
                     () => {{ frame.contentWindow.other = 1; }},
                     () => frame.contentWindow.location.reload(),
                     () => frame.contentWindow.location.href,
                     () => {{ delete frame.contentWindow.other; }},
                 ]) {{
                     try {{ attempt(); }} catch (error) {{ refused.push(error.name); }}
                 }}
                 frame.contentWindow.location = location.origin + '/child';
                 await loaded();
                 return [refused, frame.contentDocument.location.pathname];"
            )
        ),
        json!([
            [
                "SecurityError",
                "SecurityError",
                "SecurityError",
                "SecurityError"
            ],
            "/child"
        ])
    );
}

// https://html.spec.whatwg.org/multipage/document-lifecycle.html#completely-finish-loading — the load of an iframe is a task of its own, so a rendering update that is already due runs before it.
#[test]
fn a_due_frame_runs_before_the_load_of_an_iframe() {
    let (_server, _fixture, mut client, session) = open_blank("tinybrowser-frame-load-task");
    assert_eq!(
        evaluate(
            &mut client,
            &session,
            "(async () => {
              window.frames_seen = 0;
              const count = () => { frames_seen++; requestAnimationFrame(count); };
              requestAnimationFrame(count);
              const iframe = document.createElement('iframe');
              iframe.src = '/busy';
              const loaded = new Promise(resolve => { iframe.onload = () => resolve(frames_seen); });
              document.body.append(iframe);
              return await loaded > seen_by_child;
            })()",
        ),
        json!(true),
    );
}

// https://html.spec.whatwg.org/multipage/iframe-embed-object.html#iframe-load-event-steps
#[test]
fn the_load_of_an_iframe_comes_before_a_message_its_document_posted() {
    let (_server, _fixture, mut client, session) = open_blank("tinybrowser-frame-load-message");
    assert_eq!(
        evaluate(
            &mut client,
            &session,
            "new Promise(resolve => {
              const order = [];
              const seen = name => { order.push(name); if (order.length === 2) resolve(order); };
              const iframe = document.createElement('iframe');
              iframe.src = '/posting';
              iframe.onload = () => seen('load');
              onmessage = () => seen('message');
              document.body.append(iframe);
            })",
        ),
        json!(["load", "message"]),
    );
}

// https://tc39.es/ecma262/#sec-weak-ref.prototype.deref
#[test]
fn a_quiet_page_releases_the_objects_of_an_iframe_it_removed() {
    let (_server, _fixture, mut client, session) = open_blank("tinybrowser-frame-collection");
    assert_eq!(
        in_frame(
            &mut client,
            &session,
            "const kept = new WeakRef(frame.contentWindow.Array);
             const alive = kept.deref() !== undefined;
             frame.remove();
             await new Promise(resolve => setTimeout(resolve, 1000));
             return [alive, kept.deref() === undefined];"
        ),
        json!([true, true])
    );
}

// https://html.spec.whatwg.org/multipage/webappapis.html#concept-n-noscript
#[test]
fn a_page_cannot_run_scripts_in_an_iframe_sandboxed_without_allow_scripts() {
    let (_server, _fixture, mut client, session) = open_blank("tinybrowser-frame-sandbox-scripts");
    let mut ran_in = |sandbox: &str| {
        in_frame(
            &mut client,
            &session,
            &format!(
                "frame.sandbox = '{sandbox}';
                 frame.remove();
                 document.body.append(frame);
                 const inner = frame.contentWindow, page = frame.contentDocument;
                 inner.ran = [];
                 const script = page.createElement('script');
                 script.textContent = 'ran.push(\"element\")';
                 page.body.append(script);
                 page.body.append(page.createRange()
                     .createContextualFragment('<script>ran.push(\"fragment\")</' + 'script>'));
                 inner.setTimeout('ran.push(\"timeout\")', 0);
                 const interval = inner.setInterval('ran.push(\"interval\")', 1);
                 await new Promise(resolve => inner.setTimeout(resolve, 50));
                 inner.clearInterval(interval);
                 return [...new Set(inner.ran)];"
            ),
        )
    };
    assert_eq!(ran_in("allow-same-origin"), json!([]));
    assert_eq!(
        ran_in("allow-same-origin allow-scripts"),
        json!(["element", "fragment", "timeout", "interval"])
    );
}

const BLOB_READER: &[u8] = b"<!doctype html><script>
onmessage = async event => {
  const fetched = await fetch(event.data).then(() => true, () => false);
  const child = document.createElement('iframe');
  child.src = event.data;
  await new Promise(resolve => { child.onload = resolve; document.body.append(child); });
  const loaded = child.contentDocument !== null;
  URL.revokeObjectURL(event.data);
  event.source.postMessage([fetched, loaded], '*');
};
</script><body>";

const READ_BLOB_IN_FRAME: &str = "(async (frame_url, blob_url) => {
  const frame = document.createElement('iframe');
  frame.src = frame_url;
  await new Promise(resolve => { frame.onload = resolve; document.body.append(frame); });
  const answer = new Promise(resolve => { onmessage = event => resolve(event.data); });
  frame.contentWindow.postMessage(blob_url, '*');
  return answer;
})";

// https://w3c.github.io/FileAPI/#check-for-same-partition-blob-url-usage
#[test]
fn a_blob_url_works_only_under_the_top_level_site_that_created_it() {
    let server = TestServer::start(
        vec![
            ("/", ok("text/html", b"<!doctype html><body>")),
            ("/reader", ok("text/html", BLOB_READER)),
        ],
        None,
    );
    let port = server.address().port();
    let owner_origin = format!("http://127.0.0.1:{port}");
    let (_fixture, mut client, owner) =
        open_page("tinybrowser-blob-partition", &format!("{owner_origin}/"));
    let other_target = create_target(&mut client, "about:blank");
    let other = attach(&mut client, &other_target);
    navigate(
        &mut client,
        &other,
        &format!("http://localhost:{port}/"),
        Duration::from_secs(10),
    );
    let blob_url = evaluate(
        &mut client,
        &owner,
        "URL.createObjectURL(new Blob(['<p>kept'], {type: 'text/html'}))",
    );
    let read = format!("{READ_BLOB_IN_FRAME}('{owner_origin}/reader', {blob_url})");
    assert_eq!(evaluate(&mut client, &other, &read), json!([false, false]));
    assert_eq!(evaluate(&mut client, &owner, &read), json!([true, true]));
    assert_eq!(
        evaluate(
            &mut client,
            &owner,
            &format!("fetch({blob_url}).then(() => 'kept', () => 'revoked')"),
        ),
        json!("revoked")
    );
}

const INPUT_HOST: &[u8] = b"<!doctype html><style>\
    body { margin: 0; height: 2000px }\
    iframe { display: block; border: 10px solid; padding: 5px; width: 200px; height: 60px }\
    </style>\
    <script>\
    globalThis.log = [];\
    addEventListener('message', event => log.push(event.data));\
    for (const type of ['pointerdown', 'mouseover', 'mouseout'])\
      addEventListener(type, event => log.push(`top:${type}:${event.target.id}`), true);\
    </script>\
    <iframe id=a name=a></iframe><iframe id=b name=b src=/child></iframe>\
    <iframe id=c name=c></iframe><iframe id=d name=d></iframe>\
    <input id=own>\
    <script>\
    for (const type of ['focus', 'change', 'blur', 'focusout'])\
      own.addEventListener(type, () => log.push(`own:${type}`));\
    </script>\
    <script>\
    const child = url => fetch(url).then(response => response.text());\
    const frame = id => document.getElementById(id);\
    child('/child').then(text => frame('a').srcdoc = text);\
    frame('c').src = `http://localhost:${location.port}/child`;\
    frame('d').srcdoc = `<style>body{margin:0}iframe{border:0;width:200px;height:60px}</style><iframe name=e src=/child></iframe>`;\
    </script>";

const INPUT_CHILD: &[u8] = b"<!doctype html><style>\
    body { margin: 0; height: 100px }\
    button, input { display: block; box-sizing: border-box; margin: 0; height: 20px; width: 100px }\
    </style><button>b</button><input>\
    <script>\
    const report = message => top.postMessage(`${name}:${message}`, '*');\
    onload = () => report('load');\
    for (const type of ['pointerdown', 'click'])\
      addEventListener(type, event => report(`${type}:${event.target.localName}:${event.clientX},${event.clientY}:${event.screenX},${event.screenY}`));\
    for (const type of ['mouseover', 'mouseout', 'wheel'])\
      addEventListener(type, event => report(`${type}:${event.target.localName}`));\
    addEventListener('input', event => report(`input:${event.target.value}:${document.hasFocus()}`));\
    addEventListener('focus', event => report(`focus:${event.target.localName ?? 'window'}`), true);\
    addEventListener('blur', event => report(`blur:${event.target.localName ?? 'window'}`), true);\
    addEventListener('change', event => report(`change:${event.target.value}`));\
    addEventListener('focusout', event => report(`focusout:${event.target.localName}`));\
    </script>";

fn reports(page: &mut Page, prefix: &str) -> Value {
    page.evaluate(&format!(
        "new Promise(resolve => setTimeout(() => {{ \
         resolve(log.filter(entry => entry.startsWith('{prefix}'))); log.length = 0; }}, 50))"
    ))
}

fn contains(log: &Value, entry: &str) -> bool {
    log.as_array()
        .is_some_and(|log| log.contains(&json!(entry)))
}

fn key(page: &mut Page, key: &str, modifiers: u32) {
    for kind in ["keyDown", "keyUp"] {
        page.input(
            "Input.dispatchKeyEvent",
            &json!({"type": kind, "key": key, "modifiers": modifiers}),
        );
    }
}

fn click_at(page: &mut Page, x: u32, y: u32) {
    for kind in ["mousePressed", "mouseReleased"] {
        page.mouse_at(kind, &json!([x, y]), 1);
    }
}

fn wheel(page: &mut Page, x: u32, y: u32, delta: u32) {
    page.input(
        "Input.dispatchMouseEvent",
        &json!({"type": "mouseWheel", "x": x, "y": y, "deltaX": 0, "deltaY": delta}),
    );
}

fn open_input_frames(prefix: &str) -> Page {
    let mut page = Page::serve(
        prefix,
        vec![
            ("/", ok("text/html", INPUT_HOST)),
            ("/child", ok("text/html", INPUT_CHILD)),
        ],
    );
    page.evaluate(
        "new Promise(resolve => { const loaded = () => \
         log.filter(entry => entry.endsWith(':load')).length === 4 ? resolve() : setTimeout(loaded, 10); \
         loaded(); })",
    );
    reports(&mut page, "");
    page
}

// https://w3c.github.io/uievents/#event-flow
#[test]
fn input_reaches_the_document_of_the_frame_under_the_pointer_or_with_the_focus() {
    let mut page = open_input_frames("tinybrowser-frame-input");
    for (frame, id, x, y) in [
        ("a", "a", 25, 25),
        ("b", "b", 25, 115),
        ("c", "c", 25, 205),
        ("e", "d", 25, 295),
    ] {
        click_at(&mut page, x, y);
        let log = reports(&mut page, &format!("{frame}:"));
        for expected in [
            format!("{frame}:pointerdown:button:10,10:{x},{y}"),
            format!("{frame}:click:button:10,10:{x},{y}"),
            format!("{frame}:focus:window"),
            format!("{frame}:focus:button"),
        ] {
            assert!(contains(&log, &expected), "{expected} in {log}");
        }
        assert_eq!(page.evaluate("document.activeElement.id"), json!(id));
        click_at(&mut page, x, y + 20);
        key(&mut page, "x", 0);
        assert_eq!(
            reports(&mut page, &format!("{frame}:input")),
            json!([format!("{frame}:input:x:true")])
        );
    }

    click_at(&mut page, 25, 45);
    reports(&mut page, "");
    key(&mut page, "Tab", 0);
    assert_eq!(
        reports(&mut page, ""),
        json!([
            "a:blur:input",
            "a:focusout:input",
            "a:blur:window",
            "b:focus:window",
            "b:focus:button"
        ])
    );
    assert_eq!(page.evaluate("document.activeElement.id"), json!("b"));
    key(&mut page, "Tab", 8);
    assert_eq!(page.evaluate("document.activeElement.id"), json!("a"));
    reports(&mut page, "");
    assert_eq!(
        page.evaluate("document.getElementById('c').focus(); document.activeElement.id"),
        json!("c")
    );
    assert_eq!(reports(&mut page, "c:focus"), json!(["c:focus:window"]));
    assert_eq!(
        page.evaluate("document.getElementById('c').blur(); document.activeElement.localName"),
        json!("body")
    );
    assert_eq!(reports(&mut page, "c:blur"), json!(["c:blur:window"]));
    click_at(&mut page, 5, 95);
    assert_eq!(
        reports(&mut page, "top:pointerdown"),
        json!(["top:pointerdown:b"])
    );

    page.mouse_at("mouseMoved", &json!([5, 5]), 0);
    reports(&mut page, "");
    page.mouse_at("mouseMoved", &json!([25, 25]), 0);
    let entered = reports(&mut page, "");
    assert_eq!(entered, json!(["a:mouseover:button"]));
    page.mouse_at("mouseMoved", &json!([300, 25]), 0);
    let left = reports(&mut page, "");
    assert_eq!(
        left,
        json!(["top:mouseout:a", "top:mouseover:", "a:mouseout:button"])
    );

    wheel(&mut page, 25, 25, 20);
    assert_eq!(reports(&mut page, "a:wheel"), json!(["a:wheel:button"]));
    click_at(&mut page, 25, 25);
    assert_eq!(
        reports(&mut page, "a:click"),
        json!(["a:click:input:10,10:25,25"])
    );
    wheel(&mut page, 25, 25, 1000);
    assert_eq!(page.evaluate("scrollY"), json!(0));
    wheel(&mut page, 25, 25, 30);
    assert_eq!(
        page.evaluate("[scrollY, document.getElementById('a').contentWindow.scrollY]"),
        json!([30, 40])
    );
}

// https://html.spec.whatwg.org/multipage/interaction.html#focus-update-steps
#[test]
fn a_field_losing_focus_to_another_frame_gets_change_and_blur() {
    let mut page = open_input_frames("tinybrowser-frame-blur");
    let cases: [(&str, [u32; 2]); 2] = [("a", [25, 45]), ("b", [25, 135])];
    let own = page.center("document.getElementById('own')");
    for (frame, [x, y]) in cases {
        click_at(&mut page, x, y);
        key(&mut page, "y", 0);
        reports(&mut page, "");
        page.mouse_at("mousePressed", &own, 1);
        page.mouse_at("mouseReleased", &own, 1);
        let log = reports(&mut page, "");
        for expected in [
            format!("{frame}:blur:input"),
            format!("{frame}:focusout:input"),
            "own:focus".to_owned(),
        ] {
            assert!(contains(&log, &expected), "{expected} in {log}");
        }
        assert!(
            log.as_array()
                .is_some_and(|log| log.iter().any(|entry| entry
                    .as_str()
                    .is_some_and(|entry| entry.starts_with(&format!("{frame}:change:"))))),
            "{frame}: {log}"
        );
        key(&mut page, "z", 0);
        reports(&mut page, "");
        click_at(&mut page, x, y);
        let log = reports(&mut page, "own:");
        assert_eq!(log, json!(["own:change", "own:blur", "own:focusout"]));
    }
}

const REALMS: &[u8] = b"<!doctype html><input id=own><iframe id=child></iframe><script>\
    globalThis.log = [];\
    function watch(global, name) {\
      const field = global.document.getElementById(name);\
      for (const [target, label] of [[global, 'window'], [field, name]])\
        for (const type of ['focus', 'focusin', 'blur', 'focusout', 'change'])\
          target.addEventListener(type, event => {\
            if (event.target !== target) return;\
            const local = type === 'change' ? global.Event : global.FocusEvent;\
            const view = type === 'change' || event.view.document === global.document;\
            log.push(`${label}:${type}:${event instanceof local && view}`);\
          });\
    }\
    const child = document.getElementById('child');\
    child.onload = () => {\
      watch(window, 'own');\
      watch(child.contentWindow, 'field');\
      globalThis.ready = true;\
    };\
    child.srcdoc = '<input id=field><script>globalThis.run = () => parent.document.getElementById(\"own\").focus()</' + 'script>';\
    </script>";

// https://dom.spec.whatwg.org/#concept-event-fire
#[test]
fn focus_events_are_created_in_the_realm_of_their_target() {
    let mut page = Page::open("tinybrowser-event-realms", REALMS);
    page.evaluate(
        "new Promise(resolve => { const wait = () => globalThis.ready ? resolve(0) : setTimeout(wait, 10); wait(); })",
    );
    page.evaluate(
        "document.getElementById('child').contentDocument.getElementById('field').focus(); 0",
    );
    page.input("Input.insertText", &json!({"text": "typed"}));
    page.evaluate("document.getElementById('child').contentWindow.run(); 0");
    let log = page.evaluate("log.join(' ')");
    let log = log.as_str().unwrap_or_default();
    for expected in [
        "window:focus:true",
        "field:focus:true",
        "field:focusin:true",
        "field:change:true",
        "field:blur:true",
        "field:focusout:true",
        "window:blur:true",
        "own:focus:true",
    ] {
        assert!(log.contains(expected), "{expected} in {log}");
    }
    assert!(!log.contains("false"), "{log}");
}

// https://html.spec.whatwg.org/multipage/webappapis.html#concept-relevant-realm
#[test]
fn an_event_at_an_adopted_element_is_created_in_the_realm_the_element_came_from() {
    let mut page = Page::open(
        "tinybrowser-adopted-event-realm",
        b"<!doctype html><iframe id=source srcdoc='<form id=form></form>'></iframe><iframe id=home></iframe>\
          <script>globalThis.loaded = new Promise(resolve => { onload = () => resolve(0); });</script>",
    );
    assert_eq!(
        page.evaluate(
            "loaded.then(() => {\
               const from = source.contentWindow;\
               const form = from.document.getElementById('form');\
               home.contentDocument.body.append(form);\
               return new Promise(resolve => {\
                 form.onreset = event => resolve([event instanceof from.Event, event instanceof Event]);\
                 form.reset();\
               });\
             })"
        ),
        json!([true, false])
    );
}

// https://html.spec.whatwg.org/multipage/urls-and-fetching.html#lazy-loading-attributes
// https://html.spec.whatwg.org/multipage/iframe-embed-object.html#process-the-iframe-attributes
#[test]
fn a_lazy_iframe_loads_when_it_comes_near_the_viewport_or_becomes_eager() {
    let (_server, _fixture, mut client, session) = open_blank("tinybrowser-lazy-iframe");
    assert_eq!(
        in_frame(
            &mut client,
            &session,
            "const resumptions = {
                 scrolled: iframe => iframe.scrollIntoView(),
                 eager: iframe => { iframe.loading = 'eager'; },
                 unset: iframe => iframe.removeAttribute('loading'),
                 navigated: iframe => { iframe.contentWindow.location = '/form'; },
             };
             const wait = time => new Promise(resolve => setTimeout(resolve, time));
             const seen = {};
             for (const [name, resume] of Object.entries(resumptions)) {
                 const events = [];
                 frame.srcdoc = `<div style='height: 1000vh'></div>
                     <iframe loading=lazy src=/child></iframe>`;
                 await loaded();
                 const page = frame.contentDocument;
                 const iframe = page.querySelector('iframe');
                 iframe.onload = () => events.push(iframe.contentWindow.location.pathname);
                 await wait(150);
                 events.push('resume');
                 resume(iframe);
                 while (events.length < 2) await wait(10);
                 iframe.scrollIntoView();
                 await wait(150);
                 seen[name] = events;
             }
             return seen;"
        ),
        json!({
            "scrolled": ["resume", "/child"],
            "eager": ["resume", "/child"],
            "unset": ["resume", "/child"],
            "navigated": ["resume", "/form"],
        })
    );
}

// https://html.spec.whatwg.org/multipage/document-lifecycle.html#destroy-a-document
#[test]
fn a_document_that_script_holds_stays_usable_after_its_frame_goes_on() {
    let (_server, _fixture, mut client, session) = open_blank("tinybrowser-held-document");
    assert_eq!(
        in_frame(
            &mut client,
            &session,
            "const leave = {
                 removed: child => child.remove(),
                 srcdoc: child => { child.srcdoc = '<b>new</b>'; return load(child); },
                 navigated: child => { child.contentWindow.location = '/child'; return load(child); },
             };
             const load = child => new Promise(resolve => { child.onload = resolve; });
             const seen = {};
             for (const [name, act] of Object.entries(leave)) {
                 const child = document.createElement('iframe');
                 child.srcdoc = '<p id=p>old</p><template id=t><i>inside</i></template>';
                 document.body.append(child);
                 await load(child);
                 const page = child.contentDocument;
                 const inside = page.getElementById('t').content;
                 await act(child);
                 page.body.append(page.createElement('em'));
                 seen[name] = [
                     page.getElementById('p').textContent,
                     inside.textContent,
                     page.activeElement === page.body,
                     page.defaultView,
                     page.URL,
                     page.body.lastChild.localName,
                     child.contentDocument === page,
                 ];
                 document.body.append(page.getElementById('p'));
                 seen[name].push(document.body.lastChild.textContent);
             }
             return seen;"
        ),
        json!({
            "removed": ["old", "inside", true, null, "about:srcdoc", "em", false, "old"],
            "srcdoc": ["old", "inside", true, null, "about:srcdoc", "em", false, "old"],
            "navigated": ["old", "inside", true, null, "about:srcdoc", "em", false, "old"],
        })
    );
}

// https://html.spec.whatwg.org/multipage/webappapis.html#concept-realm-settings-object
// https://html.spec.whatwg.org/multipage/browsers.html#same-origin
#[test]
fn a_function_of_an_old_window_cannot_read_the_page_that_replaced_it() {
    const STORING: &[u8] = b"<!doctype html><script>
localStorage.key = 'other';
sessionStorage.key = 'other';
</script>";
    let other = TestServer::start(vec![("/", ok("text/html", STORING))], None);
    let (_server, _fixture, mut client, session) = open_blank("tinybrowser-old-window");
    assert_eq!(
        in_frame(
            &mut client,
            &session,
            &format!(
                "localStorage.key = 'own';
                 sessionStorage.key = 'own';
                 frame.srcdoc = '<p>old</p>';
                 await loaded();
                 const read = frame.contentWindow.eval(`({{
                     local: () => localStorage.getItem('key'),
                     session: () => sessionStorage.getItem('key'),
                     realm: () => location.toString.constructor === Function,
                     href: () => location.href,
                     window: () => {{ try {{ return window.localStorage.key; }} catch (error) {{ return error.name; }} }},
                 }})`);
                 frame.removeAttribute('srcdoc');
                 frame.src = 'http://{}/';
                 await loaded();
                 return Object.fromEntries(Object.entries(read).map(([name, get]) => [name, get()]));",
                other.address()
            )
        ),
        json!({ "local": "own", "session": "own", "realm": true, "href": "about:srcdoc", "window": "SecurityError" })
    );
}

// https://html.spec.whatwg.org/multipage/parsing.html#the-end — the removal of the last iframe that loads ends the wait for the load event, also when the page inserts it again at once
#[test]
fn a_page_loads_when_its_only_iframe_moves_in_each_of_its_loads() {
    const PAGE: &[u8] = b"<!doctype html><body><script>
let moves = 0;
const move = () => {
    if (++moves < 100) document.body.append(document.querySelector('iframe'));
};
onload = () => { globalThis.moves_before_load = moves; };
</script>
<iframe srcdoc=\"<script>onload = () => parent.eval('move()');</script>\"></iframe>";
    let server = TestServer::start(vec![("/", ok("text/html", PAGE))], None);
    let (_fixture, mut client, session) = open_page(
        "tinybrowser-frame-moves",
        &format!("http://{}/", server.address()),
    );
    let before = evaluate(&mut client, &session, "moves_before_load");
    assert!(before.as_u64().is_some_and(|moves| moves < 5), "{before}");
}

// https://html.spec.whatwg.org/multipage/web-messaging.html#window-post-message-steps
#[test]
fn a_message_names_the_window_whose_function_posted_it() {
    let (_server, _fixture, mut client, session) = open_blank("tinybrowser-message-incumbent");
    let seen = evaluate(
        &mut client,
        &session,
        "new Promise(resolve => {
             const frame = document.body.appendChild(document.createElement('iframe'));
             frame.contentWindow.eval(`
                 globalThis.post = (target, data) => target.postMessage(data, '*');
                 globalThis.postLater = (target, data) => Promise.resolve().then(() => post(target, data));
                 globalThis.listen = (target, message) => target.addEventListener('ping', message);
             `);
             const sources = {};
             addEventListener('message', event => {
                 sources[event.data] = event.source === window ? 'page'
                     : event.source === frame.contentWindow ? 'frame' : String(event.source);
                 if (event.data === 'last') resolve(sources);
             });
             postMessage('own', '*');
             frame.contentWindow.post(window, 'called');
             frame.contentWindow.postLater(window, 'job');
             frame.contentWindow.parent.postMessage('proxy', '*');
             frame.contentWindow.listen(document.body, postMessage.bind(window, 'listener', '*', undefined));
             document.body.dispatchEvent(new Event('ping'));
             setTimeout(() => postMessage('last', '*'));
         })",
    );
    assert_eq!(
        seen,
        json!({
            "own": "page", "called": "frame", "job": "frame", "proxy": "page", "listener": "frame", "last": "page",
        })
    );
}
