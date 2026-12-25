use serde_json::json;

use crate::fixture::{
    Fixture, PIXEL, Page, TestServer, evaluate, ok, open_page, poll_until, redirect,
    request_header, server,
};

// https://html.spec.whatwg.org/multipage/images.html#updating-the-image-data
#[test]
fn an_empty_src_fires_error_and_does_not_hold_load() {
    let page = r#"<!doctype html><body>
<img id="img" src="">
<script>
window.__events = [];
const image = document.getElementById('img');
image.addEventListener('error', () => window.__events.push('error'));
image.addEventListener('load', () => window.__events.push('load'));
</script>
"#;
    let (listener, origin) = server();
    TestServer::serve_on(listener, vec![("/", ok("text/html", page.as_bytes()))]);
    let (_fixture, mut client, session) =
        open_page("tinybrowser-image-empty-src", &format!("http://{origin}/"));
    assert_eq!(
        evaluate(&mut client, &session, "window.__events.join(',')"),
        json!("error")
    );
    assert_eq!(
        evaluate(
            &mut client,
            &session,
            "String(document.getElementById('img').complete)"
        ),
        json!("true")
    );
}

// https://html.spec.whatwg.org/multipage/images.html#reacting-to-dom-mutations
#[test]
fn moving_a_loaded_image_does_not_reload_it() {
    let foreign = TestServer::start(vec![("/pixel.png", ok("image/png", PIXEL))], None);
    let page = format!(
        r#"<!doctype html><body>
<div id="first"></div><div id="second"></div>
<img id="img" src="http://{0}/pixel.png">
<script>
window.__loads = 0;
const image = document.getElementById('img');
image.addEventListener('load', () => window.__loads++);
</script>
"#,
        foreign.address()
    );
    let (listener, origin) = server();
    TestServer::serve_on(listener, vec![("/", ok("text/html", page.as_bytes()))]);
    let (_fixture, mut client, session) =
        open_page("tinybrowser-image-move", &format!("http://{origin}/"));
    poll_until("the first load", || {
        (evaluate(&mut client, &session, "window.__loads") == json!(1)).then_some(())
    });

    evaluate(
        &mut client,
        &session,
        "document.getElementById('second').append(document.getElementById('img'))",
    );
    assert_eq!(evaluate(&mut client, &session, "window.__loads"), json!(1));
    assert_eq!(
        foreign.history("/pixel.png").len(),
        1,
        "a move must not dial again"
    );
}

// https://html.spec.whatwg.org/multipage/embedded-content.html#dom-img-currentsrc
// https://html.spec.whatwg.org/multipage/images.html#updating-the-image-data
#[test]
fn current_src_follows_the_response_redirect() {
    let page = r#"<!doctype html><body>
<img id="img" src="/first.png">
<script>
window.__current = "";
const image = document.getElementById('img');
image.addEventListener('load', () => window.__current = image.currentSrc);
</script>
"#;
    let server = TestServer::start(
        vec![
            ("/", ok("text/html", page.as_bytes())),
            ("/first.png", redirect("/final.png")),
            ("/final.png", ok("image/png", PIXEL)),
        ],
        None,
    );
    let origin = server.address();
    let (_fixture, mut client, session) =
        open_page("tinybrowser-image-currentsrc", &format!("http://{origin}/"));
    poll_until("the redirected load", || {
        (evaluate(&mut client, &session, "window.__current") != json!("")).then_some(())
    });
    assert_eq!(
        evaluate(&mut client, &session, "window.__current"),
        json!(format!("http://{origin}/final.png")),
        "currentSrc must report the response URL, not the requested one"
    );
}

// https://html.spec.whatwg.org/multipage/images.html#updating-the-image-data
#[test]
fn reassigning_the_same_source_fires_one_load() {
    let page = r#"<!doctype html><body><img id="img">"#;
    let server = TestServer::start(
        vec![
            ("/", ok("text/html", page.as_bytes())),
            ("/slow.png", ok("image/png", PIXEL)),
        ],
        Some("/slow.png"),
    );
    let origin = server.address();
    let (_fixture, mut client, session) = open_page(
        "tinybrowser-image-same-source",
        &format!("http://{origin}/"),
    );
    evaluate(
        &mut client,
        &session,
        "window.__loads = 0; const image = document.getElementById('img'); image.addEventListener('load', () => window.__loads++); image.src = '/slow.png'; image.src = image.src;",
    );
    server.wait("/slow.png");
    server.release();
    poll_until("the load", || {
        (evaluate(&mut client, &session, "window.__loads") == json!(1)).then_some(())
    });
    std::thread::sleep(std::time::Duration::from_millis(200));
    assert_eq!(evaluate(&mut client, &session, "window.__loads"), json!(1));
}

// https://html.spec.whatwg.org/multipage/embedded-content.html#dom-img-complete
// https://html.spec.whatwg.org/multipage/images.html#updating-the-image-data
#[test]
fn complete_reads_the_source_and_the_live_request() {
    let page = r#"<!doctype html><body><img id="img"><script>
window.__errors = 0;
document.getElementById('img').addEventListener('error', () => window.__errors++);
</script>"#;
    let server = TestServer::start(
        vec![
            ("/", ok("text/html", page.as_bytes())),
            ("/slow.png", ok("image/png", PIXEL)),
        ],
        None,
    );
    let origin = server.address();
    let (_fixture, mut client, session) =
        open_page("tinybrowser-image-complete", &format!("http://{origin}/"));
    let set = |client: &mut cdp::Client, session: &str, script: &str| {
        evaluate(
            client,
            session,
            &format!(
                "(() => {{ const image = document.getElementById('img'); {script} return String(image.complete); }})()"
            ),
        )
    };

    assert_eq!(
        set(&mut client, &session, "image.src = '/slow.png';"),
        json!("false")
    );
    assert_eq!(
        set(&mut client, &session, "image.removeAttribute('src');"),
        json!("true")
    );
    std::thread::sleep(std::time::Duration::from_millis(200));
    assert_eq!(
        evaluate(&mut client, &session, "window.__errors"),
        json!(0),
        "aborting a source-less update fires no error"
    );

    assert_eq!(
        set(&mut client, &session, "image.src = 'http://malformed:url';"),
        json!("false")
    );
    poll_until("the malformed failure", || {
        (evaluate(&mut client, &session, "window.__errors") == json!(1)).then_some(())
    });
    assert_eq!(
        evaluate(
            &mut client,
            &session,
            "String(document.getElementById('img').complete)"
        ),
        json!("true")
    );

    assert_eq!(set(&mut client, &session, "image.src = '';"), json!("true"));
}

// https://html.spec.whatwg.org/multipage/images.html#updating-the-image-data
// https://html.spec.whatwg.org/multipage/images.html#parsing-a-srcset-attribute
#[test]
fn an_unselectable_source_set_does_not_hold_the_document_load() {
    let page = r#"<!doctype html><body>
<img id="set"><img id="slow">
<script>
document.getElementById('set').srcset = '/pixel.png 1w';
document.getElementById('slow').src = '/slow.png';
</script>"#;
    let (listener, origin) = server();
    TestServer::serve_on_after(
        listener,
        vec![
            ("/", ok("text/html", page.as_bytes())),
            ("/pixel.png", ok("image/png", PIXEL)),
            ("/slow.png", ok("image/png", PIXEL)),
        ],
        std::time::Duration::from_millis(300),
    );
    let (_fixture, mut client, session) = open_page(
        "tinybrowser-image-srcset-load",
        &format!("http://{origin}/"),
    );
    assert_eq!(
        evaluate(&mut client, &session, "document.readyState"),
        json!("complete")
    );
    assert_eq!(
        evaluate(
            &mut client,
            &session,
            "String(document.getElementById('set').complete)"
        ),
        json!("true")
    );
    assert_eq!(
        evaluate(
            &mut client,
            &session,
            "document.getElementById('set').currentSrc"
        ),
        json!("")
    );
    assert_eq!(
        evaluate(
            &mut client,
            &session,
            "String(document.getElementById('slow').complete)"
        ),
        json!("true")
    );
}

// https://html.spec.whatwg.org/multipage/images.html#selecting-an-image-source
#[test]
fn srcset_selects_the_candidate_for_the_device_pixel_ratio() {
    let page = r#"<!doctype html><body>
<img id="set"><img id="fallback">
<script>
window.__current = "";
const set = document.getElementById('set');
set.addEventListener('load', () => window.__current = set.currentSrc);
set.srcset = '/one.png 1x, /two.png 2x';
const fallback = document.getElementById('fallback');
fallback.addEventListener('load', () => window.__fallback = fallback.currentSrc);
fallback.src = '/three.png';
fallback.srcset = '/four.png 2x';
</script>"#;
    let server = TestServer::start(
        vec![
            ("/", ok("text/html", page.as_bytes())),
            ("/one.png", ok("image/png", PIXEL)),
            ("/two.png", ok("image/png", PIXEL)),
            ("/three.png", ok("image/png", PIXEL)),
            ("/four.png", ok("image/png", PIXEL)),
        ],
        None,
    );
    let origin = server.address();
    let (_fixture, mut client, session) =
        open_page("tinybrowser-image-srcset", &format!("http://{origin}/"));
    poll_until("both selected sources to load", || {
        (evaluate(&mut client, &session, "window.__current") != json!("")
            && evaluate(&mut client, &session, "window.__fallback") != json!(""))
        .then_some(())
    });
    assert_eq!(
        evaluate(&mut client, &session, "window.__current"),
        json!(format!("http://{origin}/one.png")),
        "the 1x candidate wins at a device pixel ratio of 1"
    );
    assert_eq!(
        evaluate(&mut client, &session, "window.__fallback"),
        json!(format!("http://{origin}/three.png")),
        "src is the 1x fallback when the set has no 1x entry"
    );
}

// https://html.spec.whatwg.org/multipage/images.html#selecting-an-image-source
// https://drafts.csswg.org/cssom-view/#dom-window-devicepixelratio
#[test]
fn srcset_follows_the_tab_device_scale_factor_and_reselects_on_change() {
    let page = "<!doctype html><body></body>";
    let server = TestServer::start(
        vec![
            ("/", ok("text/html", page.as_bytes())),
            ("/one.png", ok("image/png", PIXEL)),
            ("/two.png", ok("image/png", PIXEL)),
        ],
        None,
    );
    let origin = server.address();
    let (_fixture, mut client, session) =
        open_page("tinybrowser-image-srcset-dsf", &format!("http://{origin}/"));

    client
        .call(
            "Emulation.setDeviceMetricsOverride",
            &json!({
                "width": 800,
                "height": 600,
                "deviceScaleFactor": 2,
                "mobile": false,
            }),
            Some(&session),
        )
        .expect("set device metrics");
    evaluate(
        &mut client,
        &session,
        "window.__current = '';\
         const image = document.createElement('img');\
         image.addEventListener('load', () => window.__current = image.currentSrc);\
         image.srcset = '/one.png 1x, /two.png 2x';\
         document.body.append(image);",
    );
    poll_until("the 2x candidate to load", || {
        (evaluate(&mut client, &session, "window.__current") != json!("")).then_some(())
    });
    assert_eq!(
        evaluate(&mut client, &session, "window.__current"),
        json!(format!("http://{origin}/two.png")),
        "the 2x candidate wins at a device pixel ratio of 2"
    );

    client
        .call(
            "Emulation.setDeviceMetricsOverride",
            &json!({
                "width": 800,
                "height": 600,
                "deviceScaleFactor": 1,
                "mobile": false,
            }),
            Some(&session),
        )
        .expect("set device metrics at 1x");
    poll_until("the reselected 1x candidate to load", || {
        (evaluate(&mut client, &session, "window.__current")
            == json!(format!("http://{origin}/one.png")))
        .then_some(())
    });
}

// https://html.spec.whatwg.org/multipage/images.html#updating-the-image-data
#[test]
fn a_stale_source_failure_does_not_fail_the_next_request() {
    let page = r"<!doctype html><body><script>
window.__events = [];
const image = document.createElement('img');
image.addEventListener('load', () => window.__events.push('load'));
image.addEventListener('error', () => window.__events.push('error'));
image.src = 'http://';
image.src = '/pixel.png';
document.body.append(image);
</script>";
    let server = TestServer::start(
        vec![
            ("/", ok("text/html", page.as_bytes())),
            ("/pixel.png", ok("image/png", PIXEL)),
        ],
        None,
    );
    let origin = server.address();
    let (_fixture, mut client, session) =
        open_page("tinybrowser-image-stale", &format!("http://{origin}/"));
    poll_until("the surviving request's load", || {
        (evaluate(&mut client, &session, "window.__events.length") == json!(1)).then_some(())
    });
    std::thread::sleep(std::time::Duration::from_millis(200));
    assert_eq!(
        evaluate(&mut client, &session, "window.__events.join(',')"),
        json!("load"),
        "the malformed source's failure must not fail the request that replaced it"
    );
}

// https://html.spec.whatwg.org/multipage/images.html#updating-the-image-data
#[test]
fn a_source_replaced_in_the_same_task_is_not_requested() {
    let images = TestServer::start(vec![("/pixel.png", ok("image/png", PIXEL))], None);
    let (listener, origin) = server();
    TestServer::serve_on(
        listener,
        vec![("/", ok("text/html", b"<!doctype html><body>"))],
    );
    let (_fixture, mut client, session) = open_page(
        "tinybrowser-image-replaced-request",
        &format!("http://{origin}/"),
    );
    assert_eq!(
        evaluate(
            &mut client,
            &session,
            &format!(
                "new Promise((resolve, reject) => {{
                  const image = new Image();
                  image.onload = () => resolve('loaded');
                  image.onerror = () => reject(new Error('image failed'));
                  image.src = 'http://{}/pixel.png';
                  image.crossOrigin = 'anonymous';
                  document.body.append(image);
                }})",
                images.address()
            ),
        ),
        json!("loaded")
    );
    let requests = images.history("/pixel.png");
    assert_eq!(requests.len(), 1, "{requests:?}");
    assert_eq!(
        request_header(&requests[0], "origin"),
        Some(format!("http://{origin}").as_str())
    );
}

// https://html.spec.whatwg.org/multipage/images.html#updating-the-image-data
#[test]
fn a_loading_image_that_becomes_lazy_and_far_away_releases_the_document_load() {
    let page = br"<!doctype html><body><div style='height: 20000px'></div>
<img id=img src='/slow.png'>
<script>
setTimeout(() => {
  img.loading = 'lazy';
  img.src = '/far.png';
}, 100);
</script>";
    let server = TestServer::start(
        vec![
            ("/", ok("text/html", page)),
            ("/slow.png", ok("image/png", PIXEL)),
            ("/far.png", ok("image/png", PIXEL)),
        ],
        Some("/slow.png"),
    );
    let (_fixture, mut client, session) = open_page(
        "tinybrowser-image-becomes-lazy",
        &format!("http://{}/", server.address()),
    );
    assert!(!server.requested("/far.png"), "the image is far away");
    evaluate(&mut client, &session, "img.scrollIntoView()");
    server.wait("/far.png");
}

const BACKGROUND_TILES: &[u8] = br#"<!doctype html><style>
body { margin: 0 }
div { position: absolute; width: 288px; height: 32px; background-color: #ccc; image-rendering: pixelated }
</style><body><script>
const canvas = Object.assign(document.createElement('canvas'), {width: 16, height: 16});
canvas.getContext('2d').fillRect(0, 0, 8, 8);
const svg = 'data:image/svg+xml,' + encodeURIComponent(
  '<svg xmlns="http://www.w3.org/2000/svg" width="16" height="16"><rect width="8" height="8"/></svg>');
globalThis.cases = [
  'background-size: 16px',
  'background-position: 5px 3px',
  'background-repeat: repeat-x; background-position: 0 7px',
  'background-repeat: repeat-y; background-position: 9px 0',
  'background-repeat: no-repeat; background-position: 50% 50%',
  'background-repeat: space; background-size: 20px',
  'background-repeat: round; background-size: 31px',
  'background-size: 8px',
  'border: 4px solid transparent; padding: 3px; background-origin: content-box',
  'border: 4px solid transparent; padding: 3px; background-clip: content-box',
];
cases.forEach((style, row) => [svg, canvas.toDataURL()].forEach((url, column) => {
  const box = document.body.appendChild(document.createElement('div'));
  box.style.cssText = `left: ${column * 320}px; top: ${row * 50}px; ${style}`;
  box.style.backgroundImage = `url("${url}")`;
}));
</script>"#;

// https://drafts.csswg.org/css-backgrounds-3/#background-repeat
#[test]
fn svg_backgrounds_tile_like_raster_backgrounds() {
    const CASES: u32 = 10;
    const BLACK: [u8; 4] = [0, 0, 0, 255];
    let mut page = Page::open("tinybrowser-svg-background-tiles", BACKGROUND_TILES);
    let shot = poll_until("both images painted", || {
        let shot = page.screenshot();
        (shot.pixel(2, 2) == BLACK && shot.pixel(322, 2) == BLACK).then_some(shot)
    });
    assert_eq!(shot.pixel(16 * 17 + 2, 16 + 2), BLACK, "the last tile");
    for row in 0..CASES {
        let top = row * 50;
        let svg = shot.region(0, top, 302, 46);
        let raster = shot.region(320, top, 302, 46);
        let differing = svg.iter().zip(&raster).filter(|(a, b)| a != b).count();
        assert_eq!(differing, 0, "case {row}");
    }
}

const OBJECT_PAGE: &str = r#"<!doctype html><body>
<style>img { width: 50px; height: 50px }</style>
<script>
window.__events = {};
window.record = event => (window.__events[event.target.id] ??= []).push(event.type);
document.addEventListener('load', event => event.target.tagName === 'OBJECT' && record(event), true);
document.addEventListener('error', event => event.target.tagName === 'OBJECT' && record(event), true);
window.svg = "data:image/svg+xml,<svg xmlns='http://www.w3.org/2000/svg' width='100' height='80'/>";
</script>
<object id="svg" type="image/svg+xml" data="data:image/svg+xml,<svg xmlns='http://www.w3.org/2000/svg' width='100' height='80'/>"><img></object>
<object id="png" data="/pixel.png"><img></object>
<object id="block" style="display: block" data="/pixel.png"><img></object>
<object id="untyped" data="/unknown.png"><img></object>
<object id="missing" data="/missing.png"><img></object>
<object id="html" data="/page.html"><img></object>
<object id="unsupported" type="text/html" data="/pixel.png?unsupported"><img></object>
<object id="empty" data=""><img></object>
<object id="outer" data="/missing.png"><object id="inner" data="/pixel.png?inner"><img></object></object>
<object id="shown" data="/pixel.png"><object id="hidden" data="/pixel.png?hidden"><img></object></object>
<object id="nested" data="/pixel.png"><div><p style="width: 40px">text</p></div></object>
<video><object id="media" data="/pixel.png?media"></object></video>
<script>
const blob = URL.createObjectURL(new Blob([Uint8Array.from(atob(
  'iVBORw0KGgoAAAANSUhEUgAAAAEAAAABCAYAAAAfFcSJAAAADUlEQVR42mNk+M9QDwADhgGAWjR9awAAAABJRU5ErkJggg=='
), c => c.charCodeAt(0))], { type: 'image/png' }));
const fromBlob = document.createElement('object');
fromBlob.id = 'blob';
fromBlob.data = blob;
document.body.append(fromBlob);
window.shape = id => {
  const object = document.getElementById(id);
  const fallback = object.querySelector('img');
  return [object.getBoundingClientRect().width, fallback ? fallback.getBoundingClientRect().width : null];
};
</script>
"#;

fn open_object_page(prefix: &str) -> (TestServer, Fixture, cdp::Client, String) {
    let (listener, origin) = server();
    let server = TestServer::serve_on(
        listener,
        vec![
            ("/", ok("text/html", OBJECT_PAGE.as_bytes())),
            ("/pixel.png", ok("image/png", PIXEL)),
            ("/pixel.png?inner", ok("image/png", PIXEL)),
            ("/pixel.png?hidden", ok("image/png", PIXEL)),
            ("/unknown.png", ok("", PIXEL)),
            ("/page.html", ok("text/html", b"<p>page")),
        ],
    );
    let (fixture, client, session) = open_page(prefix, &format!("http://{origin}/"));
    (server, fixture, client, session)
}

fn object_state(client: &mut cdp::Client, session: &str, id: &str) -> serde_json::Value {
    evaluate(
        client,
        session,
        &format!("[window.__events['{id}'] ?? [], ...shape('{id}')]"),
    )
}

// https://html.spec.whatwg.org/multipage/iframe-embed-object.html#the-object-element
#[test]
fn an_object_represents_its_image_and_otherwise_its_children() {
    let (server, _fixture, mut client, session) = open_object_page("tinybrowser-object-image");
    for (id, expected) in [
        ("svg", json!([["load"], 100, 0])),
        ("png", json!([["load"], 1, 0])),
        ("block", json!([["load"], 1, 0])),
        ("untyped", json!([["load"], 1, 0])),
        ("missing", json!([["error"], 50, 50])),
        ("html", json!([["error"], 50, 50])),
        ("unsupported", json!([[], 50, 50])),
        ("empty", json!([[], 50, 50])),
        ("outer", json!([["error"], 1, 0])),
        ("inner", json!([["load"], 1, 0])),
        ("shown", json!([["load"], 1, 0])),
        ("blob", json!([["load"], 1, null])),
    ] {
        assert_eq!(object_state(&mut client, &session, id), expected, "{id}");
    }
    assert_eq!(
        evaluate(
            &mut client,
            &session,
            "[window.__events.media ?? [], window.__events.hidden?.includes('load') ?? false]"
        ),
        json!([[], false])
    );
    assert!(!server.requested("/pixel.png?unsupported"));
    assert!(!server.requested("/pixel.png?media"));
}

// https://html.spec.whatwg.org/multipage/iframe-embed-object.html#the-object-element
#[test]
fn an_object_determines_what_it_represents_again_when_its_data_changes() {
    let (_server, _fixture, mut client, session) = open_object_page("tinybrowser-object-changes");
    let paragraph = "document.querySelector('#nested p').getBoundingClientRect().width";
    for (data, width) in [("/pixel.png", 0), ("/missing.png", 40), ("/pixel.png", 0)] {
        evaluate(
            &mut client,
            &session,
            &format!("document.getElementById('nested').data = '{data}'"),
        );
        poll_until(&format!("the paragraph with {data}"), || {
            (evaluate(&mut client, &session, paragraph) == json!(width)).then_some(())
        });
    }

    let mut change = |script: &str, id: &str, expected: serde_json::Value| {
        evaluate(&mut client, &session, script);
        let what = format!("{id} after {script}");
        poll_until(&what, || {
            (object_state(&mut client, &session, id) == expected).then_some(())
        });
    };
    change(
        "delete window.__events.svg; document.getElementById('svg').data = '/missing.png'",
        "svg",
        json!([["error"], 50, 50]),
    );
    change(
        "delete window.__events.svg; document.getElementById('svg').data = window.svg",
        "svg",
        json!([["load"], 100, 0]),
    );
    change(
        "delete window.__events.svg; document.getElementById('svg').removeAttribute('data')",
        "svg",
        json!([[], 50, 50]),
    );
    change(
        "document.getElementById('empty').setAttribute('data', '/pixel.png')",
        "empty",
        json!([["load"], 1, 0]),
    );
    change(
        "document.getElementById('shown').data = '/missing.png'",
        "hidden",
        json!([["load"], 1, 0]),
    );
    change(
        "window.removed = document.getElementById('png'); removed.remove();
         document.body.append(removed); delete window.__events.png",
        "png",
        json!([["load"], 1, 0]),
    );
}

// https://html.spec.whatwg.org/multipage/iframe-embed-object.html#the-object-element
#[test]
fn an_object_that_is_not_being_rendered_does_not_load_its_image() {
    let (listener, origin) = server();
    let page = b"<!doctype html><style>.gone { display: none }</style>\
        <object id=own class=gone data='/pixel.png?own'></object>\
        <div class=gone><object id=inherited data='/pixel.png?inherited'></object></div>\
        <object id=contents style='display: contents' data='/pixel.png?contents'></object>\
        <object id=hidden style='visibility: hidden' data='/pixel.png?hidden'></object>\
        <script>window.__events = [];\
        for (const object of document.querySelectorAll('object')) {\
        object.onload = () => __events.push(object.id); }</script>";
    let server = TestServer::serve_on(
        listener,
        vec![
            ("/", ok("text/html", page)),
            ("/pixel.png?own", ok("image/png", PIXEL)),
            ("/pixel.png?inherited", ok("image/png", PIXEL)),
            ("/pixel.png?contents", ok("image/png", PIXEL)),
            ("/pixel.png?hidden", ok("image/png", PIXEL)),
            ("/pixel.png?late", ok("image/png", PIXEL)),
        ],
    );
    let (_fixture, mut client, session) =
        open_page("tinybrowser-object-rendered", &format!("http://{origin}/"));
    assert_eq!(
        evaluate(&mut client, &session, "__events"),
        json!(["hidden"])
    );
    for query in ["own", "inherited", "contents"] {
        assert!(!server.requested(&format!("/pixel.png?{query}")), "{query}");
    }

    evaluate(
        &mut client,
        &session,
        "const late = document.createElement('object'); late.id = 'late';\
         late.onload = () => __events.push('late'); late.data = '/pixel.png?late';\
         setTimeout(() => document.body.append(late))",
    );
    poll_until("the object added by a task", || {
        (evaluate(&mut client, &session, "__events") == json!(["hidden", "late"])).then_some(())
    });

    evaluate(
        &mut client,
        &session,
        "document.querySelector('div').className = ''",
    );
    poll_until("the object that started being rendered", || {
        (evaluate(&mut client, &session, "__events") == json!(["hidden", "late", "inherited"]))
            .then_some(())
    });
}

// https://w3c.github.io/webappsec-csp/#directive-object-src
#[test]
fn an_object_is_fetched_under_object_src() {
    let page = r#"<!doctype html><body>
<script>
window.__violations = [];
addEventListener('securitypolicyviolation', event => __violations.push(event.effectiveDirective));
</script>
<img id="img" src="/pixel.png">
<object id="object" data="/pixel.png?object"><p style="width: 40px">fallback</p></object>
"#;
    let (listener, origin) = server();
    let server = TestServer::serve_on(
        listener,
        vec![
            (
                "/",
                ok("text/html", page.as_bytes())
                    .header("content-security-policy", "object-src 'none'"),
            ),
            ("/pixel.png", ok("image/png", PIXEL)),
        ],
    );
    let (_fixture, mut client, session) =
        open_page("tinybrowser-object-csp", &format!("http://{origin}/"));
    poll_until("the violation", || {
        (evaluate(&mut client, &session, "__violations") == json!(["object-src"])).then_some(())
    });
    assert_eq!(
        evaluate(
            &mut client,
            &session,
            "[document.getElementById('img').naturalWidth,
              document.querySelector('p').getBoundingClientRect().width]"
        ),
        json!([1, 40])
    );
    assert!(!server.requested("/pixel.png?object"));
}
