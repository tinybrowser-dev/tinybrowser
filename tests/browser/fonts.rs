// https://drafts.csswg.org/css-font-loading/#dom-fontfaceset-ready

use crate::fixture::{TestServer, evaluate, ok, open_page, poll_until};

const PAGE: &str = "<!doctype html><span id=probe>XXXX</span><span id=missing>XXXX</span>";
const INJECT: &str = "window.__ready = null;\
const s = document.createElement('style');\
s.textContent = \"@font-face { font-family: held; src: url('/ahem.ttf'); }\
@font-face { font-family: gone; src: url('/missing.ttf'); } #probe { font: 50px held; }\
#missing { font: 50px gone; }\";\
document.head.appendChild(s);\
document.body.offsetWidth;\
document.fonts.ready.then(() => { window.__ready = JSON.stringify({\
  width: document.getElementById('probe').getBoundingClientRect().width,\
  faces: [...document.fonts].map(f => f.family + ':' + f.status).sort() }); });\
1";

#[test]
fn fonts_ready_waits_for_the_engine_fetch_of_a_css_face() {
    let ahem = std::fs::read(concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/third_party/wpt/fonts/Ahem.ttf"
    ))
    .expect("ahem");
    let ahem: &'static [u8] = Box::leak(ahem.into_boxed_slice());
    let server = TestServer::start(
        vec![
            ("/start", ok("text/html", PAGE.as_bytes())),
            ("/ahem.ttf", ok("font/ttf", ahem)),
        ],
        Some("/ahem.ttf"),
    );
    let (_fixture, mut client, session) = open_page(
        "tinybrowser-fonts-ready",
        &format!("http://{}/start", server.address()),
    );
    evaluate(&mut client, &session, INJECT);
    server.wait("/ahem.ttf");
    std::thread::sleep(std::time::Duration::from_millis(300));
    assert_eq!(
        evaluate(
            &mut client,
            &session,
            "[window.__ready, document.fonts.status]"
        ),
        serde_json::json!([null, "loading"]),
        "ready must not resolve while the CSS face's fetch is in flight"
    );
    server.release();
    let answer = poll_until("document.fonts.ready", || {
        evaluate(&mut client, &session, "window.__ready")
            .as_str()
            .map(str::to_owned)
    });
    assert_eq!(
        answer, r#"{"width":200,"faces":["gone:error","held:loaded"]}"#,
        "ready resolves after the face is registered, and a failed source settles too"
    );

    let late = evaluate(
        &mut client,
        &session,
        "new Promise(done => { const s = document.createElement('style');\
         s.textContent = \"@font-face { font-family: late; src: url('/ahem.ttf'); } #probe { font: 50px late; }\";\
         document.head.appendChild(s);\
         document.body.offsetWidth;\
         document.fonts.ready.then(() => done([...document.fonts].filter(f => f.family === 'late').map(f => f.status))); })",
    );
    assert_eq!(late, serde_json::json!(["loaded"]));
}

// https://html.spec.whatwg.org/multipage/canvas.html#dom-context-2d-font
// https://drafts.csswg.org/css-fonts-4/#family-name-syntax
#[test]
fn a_canvas_measures_with_a_loaded_face_named_by_a_quoted_generic_keyword() {
    let ahem = std::fs::read(concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/third_party/wpt/fonts/Ahem.ttf"
    ))
    .expect("ahem");
    let ahem: &'static [u8] = Box::leak(ahem.into_boxed_slice());
    let server = TestServer::start(
        vec![
            (
                "/start",
                ok(
                    "text/html",
                    b"<!doctype html><style>@font-face { font-family: 'math'; src: url(/ahem.ttf) }</style>",
                ),
            ),
            ("/ahem.ttf", ok("font/ttf", ahem)),
        ],
        None,
    );
    let (_fixture, mut client, session) = open_page(
        "tinybrowser-canvas-quoted-generic",
        &format!("http://{}/start", server.address()),
    );
    assert_eq!(
        evaluate(
            &mut client,
            &session,
            "document.fonts.load('25px \"math\"').then(faces => { \
             const context = document.createElement('canvas').getContext('2d'); \
             const width = font => { context.font = font; return context.measureText('XXXX').width; }; \
             return [faces.length, width('25px \"math\"'), width('25px math') === 100]; })",
        ),
        serde_json::json!([1, 100, false])
    );
}

// https://drafts.csswg.org/css-font-loading/#font-face-load
#[test]
fn a_loaded_face_keeps_its_font_after_the_page_transfers_the_source_buffer() {
    let ahem = std::fs::read(concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/third_party/wpt/fonts/Ahem.ttf"
    ))
    .expect("ahem");
    let ahem: &'static [u8] = Box::leak(ahem.into_boxed_slice());
    let server = TestServer::start(
        vec![
            (
                "/start",
                ok(
                    "text/html",
                    b"<!doctype html><span id=probe style='font: 50px held'>XXXX</span>",
                ),
            ),
            ("/ahem.ttf", ok("font/ttf", ahem)),
        ],
        None,
    );
    let (_fixture, mut client, session) = open_page(
        "tinybrowser-fonts-transferred-source",
        &format!("http://{}/start", server.address()),
    );
    assert_eq!(
        evaluate(
            &mut client,
            &session,
            "(async () => { \
             const buffer = await (await fetch('/ahem.ttf')).arrayBuffer(); \
             const face = new FontFace('held', buffer); \
             await face.load(); \
             structuredClone(buffer, { transfer: [buffer] }); \
             document.fonts.add(face); \
             await document.fonts.ready; \
             const context = document.createElement('canvas').getContext('2d'); \
             const width = () => document.getElementById('probe').getBoundingClientRect().width; \
             const drawn = () => { context.font = '50px held'; return context.measureText('XXXX').width; }; \
             const added = [width(), drawn()]; \
             face.family = 'renamed'; \
             document.getElementById('probe').style.fontFamily = 'renamed'; \
             const renamed = width(); \
             document.fonts.delete(face); \
             return [buffer.byteLength, face.status, added, renamed, width() === 200]; })()",
        ),
        serde_json::json!([0, "loaded", [200, 200], 200, false])
    );
}

// https://html.spec.whatwg.org/multipage/canvas.html#dom-context-2d-filltext
// https://drafts.csswg.org/css-fonts-4/#font-weight-prop
#[test]
fn a_canvas_draws_a_variable_font_at_its_weight() {
    let font = std::fs::read(concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/third_party/wpt/css/css-fonts/variations/resources/Inter.var.subset.ttf"
    ))
    .expect("variable font");
    let font: &'static [u8] = Box::leak(font.into_boxed_slice());
    let server = TestServer::start(
        vec![
            (
                "/start",
                ok(
                    "text/html",
                    b"<!doctype html><style>@font-face { font-family: V; src: url(/v.ttf); font-weight: 100 900 }</style>",
                ),
            ),
            ("/v.ttf", ok("font/ttf", font)),
        ],
        None,
    );
    let (_fixture, mut client, session) = open_page(
        "tinybrowser-canvas-variable-font",
        &format!("http://{}/start", server.address()),
    );
    assert_eq!(
        evaluate(
            &mut client,
            &session,
            "Promise.all([200, 800].map(weight => document.fonts.load(`${weight} 60px V`))).then(() => { \
             const ink = weight => { \
               const context = document.createElement('canvas').getContext('2d'); \
               context.font = `${weight} 60px V`; \
               context.fillText('a', 10, 70); \
               return context.getImageData(0, 0, 100, 100).data.filter((_, index) => index % 4 === 3) \
                 .reduce((sum, alpha) => sum + alpha, 0); }; \
             return ink(200) > 0 && ink(800) > ink(200) * 2; })",
        ),
        serde_json::json!(true)
    );
}
