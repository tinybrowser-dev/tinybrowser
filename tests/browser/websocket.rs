use std::time::{Duration, Instant};

use serde_json::json;

use crate::fixture::{TestServer, evaluate, ok, open_page, redirect, server};

const PAGE: &str = r"<!doctype html><body>
<script>
window.__events = [];
const socket = new WebSocket('ws://__ORIGIN__/socket');
socket.addEventListener('open', () => window.__events.push(['open']));
socket.addEventListener('error', () => window.__events.push(['error']));
socket.addEventListener('close', event => {
  window.__events.push(['close', event.code, event.wasClean]);
});
</script>
";

// https://websockets.spec.whatwg.org/#concept-websocket-establish
// https://fetch.spec.whatwg.org/#http-redirect-fetch — redirect mode "error" makes a 3xx handshake response a network error
#[test]
fn a_redirected_handshake_fires_error_then_close_1006() {
    let (listener, origin) = server();
    let page = PAGE.replace("__ORIGIN__", &origin.to_string());
    let server = TestServer::serve_on(
        listener,
        vec![
            ("/page.html", ok("text/html", page.as_bytes())),
            ("/socket", redirect("/elsewhere")),
        ],
    );
    let (_fixture, mut client, session) = open_page(
        "tinybrowser-websocket-redirect",
        &format!("http://{origin}/page.html"),
    );

    let started = Instant::now();
    let deadline = started + Duration::from_secs(10);
    let events = loop {
        let reported = evaluate(&mut client, &session, "window.__events");
        let events: Vec<serde_json::Value> =
            serde_json::from_value(reported.clone()).unwrap_or_default();
        if events.iter().any(|event| event[0] == json!("close")) {
            break events;
        }
        assert!(
            Instant::now() < deadline,
            "a redirected handshake never failed the socket: {reported}"
        );
        std::thread::sleep(Duration::from_millis(20));
    };

    assert_eq!(
        events,
        vec![json!(["error"]), json!(["close", 1006, false])],
        "a 3xx handshake reports error and then an abnormal close"
    );
    assert!(
        server.requested("/socket"),
        "the handshake reached the redirecting server"
    );
    assert!(
        !server.requested("/elsewhere"),
        "redirect mode \"error\" never follows the Location"
    );
    assert!(
        started.elapsed() < Duration::from_secs(5),
        "the failure must be prompt, not a timeout"
    );
}
