// https://w3c.github.io/webappsec-csp/#create-violation-for-global

use serde_json::json;

use crate::fixture::{TestServer, evaluate, ok, open_page, poll_until, redirect_status, server};

const PAGE: &str = r"<!doctype html><body>
<script>
window.__violations = [];
document.addEventListener('securitypolicyviolation', event => {
  window.__violations.push([event.sourceFile, event.lineNumber, event.columnNumber]);
});
Error.prepareStackTrace = () => '    at x (http://evil.test/spoof.js:42:7)';
Error.stackTraceLimit = 0;
const script = document.createElement('script');
script.src = 'blocked.js';
document.body.append(script);
</script>
";

#[test]
fn a_violation_names_the_page_script_that_triggered_it() {
    let (listener, origin) = server();
    TestServer::serve_on(
        listener,
        vec![(
            "/page.html",
            ok("text/html", PAGE.as_bytes())
                .header("Content-Security-Policy", "script-src 'unsafe-inline'"),
        )],
    );
    let page = format!("http://{origin}/page.html");
    let (_fixture, mut client, session) = open_page("tinybrowser-csp-source", &page);

    let violations = poll_until("a CSP violation", || {
        let reported = evaluate(&mut client, &session, "window.__violations");
        let violations: Vec<Vec<serde_json::Value>> =
            serde_json::from_value(reported).unwrap_or_default();
        (!violations.is_empty()).then_some(violations)
    });

    let [source_file, line_number, column_number] = &violations[0][..] else {
        panic!("a violation carries sourceFile, lineNumber, columnNumber: {violations:?}");
    };
    assert_eq!(
        source_file,
        &json!(page),
        "the violation names the page script, not the spoofed one: {violations:?}"
    );
    assert_eq!(
        line_number,
        &json!(9),
        "the capture keeps its real position: {violations:?}"
    );
    assert_ne!(column_number, &json!(7), "{violations:?}");
    assert!(
        column_number.as_u64().unwrap_or_default() > 0,
        "{violations:?}"
    );
}

// https://html.spec.whatwg.org/multipage/document-lifecycle.html#check-a-navigation-response's-adherence-to-x-frame-options
// https://html.spec.whatwg.org/multipage/browsing-the-web.html#attempt-to-populate-the-history-entry's-document
#[test]
fn a_blocked_or_failed_frame_shows_an_opaque_error_document() {
    const FRAMES: &str = r"<!doctype html><body><script>
window.__frames = {};
for (const path of ['deny', 'list', 'reset', 'allowed']) {
  const frame = document.createElement('iframe');
  frame.src = path;
  frame.onload = () => { window.__frames[path] = frame.contentDocument === null ? 'error' : 'document'; };
  document.body.append(frame);
}
</script>
";
    let (listener, origin) = server();
    let page_with = |value: &str| {
        ok("text/html", b"<!doctype html><p>framed</p>").header("X-Frame-Options", value)
    };
    TestServer::serve_on(
        listener,
        vec![
            ("/page.html", ok("text/html", FRAMES.as_bytes())),
            ("/deny", page_with("DENY")),
            ("/list", page_with("SAMEORIGIN, DENY")),
            (
                "/reset",
                redirect_status(302, "Found", "http://127.0.0.1:1/"),
            ),
            ("/allowed", page_with("SAMEORIGIN")),
        ],
    );
    let page = format!("http://{origin}/page.html");
    let (_fixture, mut client, session) = open_page("tinybrowser-frame-options", &page);
    let shown = poll_until("every frame to load", || {
        let loaded = evaluate(&mut client, &session, "window.__frames");
        loaded
            .as_object()
            .is_some_and(|paths| paths.len() == 4)
            .then_some(loaded)
    });
    assert_eq!(
        shown,
        json!({"deny": "error", "list": "error", "reset": "error", "allowed": "document"})
    );
}

// https://w3c.github.io/webappsec-csp/#should-block-request
#[test]
fn a_blob_image_is_checked_against_img_src() {
    const PAGE: &str = r#"<!doctype html><body>
<img id="img"><div id="background" style="width: 10px; height: 10px"></div>
<script>
window.__violations = [];
window.__events = [];
addEventListener('securitypolicyviolation', event =>
  __violations.push([event.effectiveDirective, event.blockedURI]));
const url = () => URL.createObjectURL(new Blob([Uint8Array.from(atob(
  'iVBORw0KGgoAAAANSUhEUgAAAAEAAAABCAYAAAAfFcSJAAAADUlEQVR42mNk+M9QDwADhgGAWjR9awAAAABJRU5ErkJggg=='
), c => c.charCodeAt(0))], { type: 'image/png' }));
const img = document.getElementById('img');
img.onload = img.onerror = event => __events.push(event.type);
img.src = url();
document.getElementById('background').style.backgroundImage = `url(${url()})`;
</script>
"#;
    let (listener, origin) = server();
    let _server = TestServer::serve_on(
        listener,
        vec![(
            "/",
            ok("text/html", PAGE.as_bytes()).header("Content-Security-Policy", "img-src 'self'"),
        )],
    );
    let (_fixture, mut client, session) =
        open_page("tinybrowser-csp-blob-image", &format!("http://{origin}/"));
    poll_until("both violations and the image event", || {
        (evaluate(&mut client, &session, "[__violations, __events]")
            == json!([[["img-src", "blob"], ["img-src", "blob"]], ["error"]]))
        .then_some(())
    });
    assert_eq!(
        evaluate(
            &mut client,
            &session,
            "document.getElementById('img').naturalWidth"
        ),
        json!(0)
    );
}

// https://w3c.github.io/webappsec-csp/#should-block-request
#[test]
fn a_style_sheet_already_fetched_is_checked_again_when_it_is_requested_again() {
    const PAGE: &str = r#"<!doctype html><body>
<script>
window.__violations = [];
addEventListener('securitypolicyviolation', event =>
  __violations.push([event.effectiveDirective, event.disposition]));
</script>
<link id="sheet" rel="stylesheet" href="/sheet.css">
<p id="styled">text</p>
"#;
    let (listener, origin) = server();
    let _server = TestServer::serve_on(
        listener,
        vec![
            (
                "/",
                ok("text/html", PAGE.as_bytes())
                    .header("Content-Security-Policy-Report-Only", "style-src 'none'"),
            ),
            ("/sheet.css", ok("text/css", b"#styled { width: 40px }")),
        ],
    );
    let (_fixture, mut client, session) =
        open_page("tinybrowser-csp-held-sheet", &format!("http://{origin}/"));
    let state =
        "[__violations, getComputedStyle(document.getElementById('styled')).width === '40px']";
    let report = json!(["style-src-elem", "report"]);
    poll_until("the sheet", || {
        (evaluate(&mut client, &session, state) == json!([[report], true])).then_some(())
    });

    evaluate(
        &mut client,
        &session,
        "window.__loads = 0; const sheet = document.getElementById('sheet');
         sheet.onload = () => __loads++; sheet.remove(); document.head.append(sheet)",
    );
    poll_until("the sheet again", || {
        (evaluate(&mut client, &session, "__loads") == json!(1)).then_some(())
    });
    assert_eq!(
        evaluate(&mut client, &session, state),
        json!([[report], true])
    );

    evaluate(
        &mut client,
        &session,
        "const meta = document.createElement('meta');
         meta.httpEquiv = 'Content-Security-Policy'; meta.content = \"style-src 'none'\";
         document.head.append(meta);
         sheet.onerror = () => { window.__failed = true }; sheet.remove(); document.head.append(sheet)",
    );
    poll_until("the blocked sheet", || {
        (evaluate(&mut client, &session, "window.__failed === true") == json!(true)).then_some(())
    });
    let after = evaluate(&mut client, &session, state);
    assert_eq!(after[1], json!(false), "{after}");
    assert!(
        after[0]
            .as_array()
            .is_some_and(|reports| reports.contains(&json!(["style-src-elem", "enforce"]))),
        "{after}"
    );
}

// https://w3c.github.io/webappsec-csp/#script-src
#[test]
fn a_blob_script_is_checked_against_script_src() {
    const PAGE: &str = r#"<!doctype html><body>
<script>
window.__violations = [];
window.__events = [];
window.__ran = [];
addEventListener('securitypolicyviolation', event =>
  __violations.push([event.effectiveDirective, event.blockedURI]));
for (const type of ['text/javascript', 'module']) {
  const script = document.createElement('script');
  script.type = type;
  script.src = URL.createObjectURL(new Blob([`__ran.push('${type}')`], { type: 'text/javascript' }));
  script.onload = script.onerror = event => __events.push(`${type} ${event.type}`);
  document.body.append(script);
}
const parsed = URL.createObjectURL(new Blob(["__ran.push('parser')"], { type: 'text/javascript' }));
document.write(`<script src="${parsed}" onload="__events.push('parser load')"
  onerror="__events.push('parser error')"><\/script>`);
</script>
"#;
    let (listener, origin) = server();
    let page_with =
        |policy: &str| ok("text/html", PAGE.as_bytes()).header("Content-Security-Policy", policy);
    let _server = TestServer::serve_on(
        listener,
        vec![
            ("/self", page_with("script-src 'self' 'unsafe-inline'")),
            (
                "/blob",
                page_with("script-src 'self' 'unsafe-inline' blob:"),
            ),
        ],
    );
    let state = "[__violations, __events.sort(), __ran.sort()]";
    let blocked = json!(["script-src-elem", "blob"]);
    for (path, expected) in [
        (
            "self",
            json!([
                [blocked, blocked, blocked],
                ["module error", "parser error", "text/javascript error"],
                []
            ]),
        ),
        (
            "blob",
            json!([
                [],
                ["module load", "parser load", "text/javascript load"],
                ["module", "parser", "text/javascript"]
            ]),
        ),
    ] {
        let (_fixture, mut client, session) = open_page(
            &format!("tinybrowser-csp-blob-script-{path}"),
            &format!("http://{origin}/{path}"),
        );
        poll_until(path, || {
            (evaluate(&mut client, &session, state) == expected).then_some(())
        });
    }
}

// https://html.spec.whatwg.org/multipage/webappapis.html#fetch-a-classic-worker-imported-script
// https://w3c.github.io/webappsec-csp/#should-block-request
#[test]
fn import_scripts_is_checked_against_the_worker_script_src() {
    const PAGE: &str = r"<!doctype html><body><script>
window.__outcomes = {};
for (const policy of ['none', 'self', 'blob']) {
  new Worker(`/${policy}.js`).onmessage = event => { __outcomes[policy] = event.data; };
}
</script>
";
    const WORKER: &str = r"
const blob = URL.createObjectURL(new Blob(['self.ran = 1'], { type: 'text/javascript' }));
const outcome = ['/lib.js', '/moved.js', blob].map(source => {
  try {
    importScripts(source);
    return 'ran';
  } catch (error) {
    return error.name;
  }
});
postMessage(outcome);
";
    let (listener, origin) = server();
    let (other_listener, other) = server();
    let _other = TestServer::serve_on(
        other_listener,
        vec![("/lib.js", ok("text/javascript", b"self.ran = 1"))],
    );
    let worker = |policy: &str| {
        ok("text/javascript", WORKER.as_bytes()).header("Content-Security-Policy", policy)
    };
    let location: &'static str = Box::leak(format!("http://{other}/lib.js").into_boxed_str());
    let _server = TestServer::serve_on(
        listener,
        vec![
            ("/", ok("text/html", PAGE.as_bytes())),
            ("/none.js", worker("script-src 'none'")),
            ("/self.js", worker("script-src 'self'")),
            ("/blob.js", worker("script-src 'self' blob:")),
            ("/lib.js", ok("text/javascript", b"self.ran = 1")),
            ("/moved.js", redirect_status(302, "Found", location)),
        ],
    );
    let (_fixture, mut client, session) =
        open_page("tinybrowser-csp-import", &format!("http://{origin}/"));
    let expected = json!({
        "none": ["NetworkError", "NetworkError", "NetworkError"],
        "self": ["ran", "NetworkError", "NetworkError"],
        "blob": ["ran", "NetworkError", "ran"],
    });
    poll_until("every worker's imports", || {
        (evaluate(&mut client, &session, "__outcomes") == expected).then_some(())
    });
}
