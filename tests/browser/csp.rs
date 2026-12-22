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
