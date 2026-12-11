use std::io::{Read as _, Write as _};
use std::net::TcpListener;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use base64::Engine as _;
use serde_json::json;
use sha1::{Digest as _, Sha1};

use crate::fixture::{Fixture, TestServer, evaluate, load_page, ok, open_page, redirect, server};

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

// https://www.rfc-editor.org/rfc/rfc6455#section-1.3
const WEBSOCKET_GUID: &str = "258EAFA5-E914-47DA-95CA-C5AB0DC85B11";

fn header_value<'a>(head: &'a str, name: &str) -> Option<&'a str> {
    head.lines().find_map(|line| {
        let (field, value) = line.split_once(':')?;
        field.eq_ignore_ascii_case(name).then(|| value.trim())
    })
}

// https://www.rfc-editor.org/rfc/rfc6455#section-4.2.2
fn accept_key(key: &str) -> String {
    let mut digest = Sha1::new();
    digest.update(key.as_bytes());
    digest.update(WEBSOCKET_GUID.as_bytes());
    base64::engine::general_purpose::STANDARD.encode(digest.finalize())
}

struct LoopbackSocketServer {
    port: u16,
    requests: Arc<Mutex<Vec<String>>>,
}

impl LoopbackSocketServer {
    fn on_ipv4_only() -> Self {
        let listener = TcpListener::bind("127.0.0.1:0").expect("websocket bind");
        let port = listener.local_addr().expect("websocket addr").port();
        let requests = Arc::new(Mutex::new(Vec::new()));
        let seen = Arc::clone(&requests);
        std::thread::spawn(move || {
            for stream in listener.incoming().flatten() {
                let seen = Arc::clone(&seen);
                std::thread::spawn(move || serve_websocket(stream, &seen));
            }
        });
        Self { port, requests }
    }

    fn requests(&self) -> Vec<String> {
        self.requests.lock().expect("websocket log").clone()
    }
}

fn serve_websocket(mut stream: std::net::TcpStream, requests: &Arc<Mutex<Vec<String>>>) {
    let _timeout = stream.set_read_timeout(Some(Duration::from_secs(10)));
    let mut head = Vec::new();
    let mut chunk = [0_u8; 512];
    while !head.windows(4).any(|window| window == b"\r\n\r\n") {
        match stream.read(&mut chunk) {
            Ok(0) | Err(_) => return,
            Ok(n) => head.extend_from_slice(&chunk[..n]),
        }
    }
    let head = String::from_utf8_lossy(&head).into_owned();
    let key = header_value(&head, "sec-websocket-key").map(str::to_owned);
    requests.lock().expect("websocket log").push(head);
    let Some(key) = key else {
        return;
    };
    let response = format!(
        "HTTP/1.1 101 Switching Protocols\r\nUpgrade: websocket\r\nConnection: Upgrade\r\nSec-WebSocket-Accept: {}\r\n\r\n",
        accept_key(&key)
    );
    if stream.write_all(response.as_bytes()).is_err() {
        return;
    }
    let _ = stream.flush();
    let mut sink = [0_u8; 64];
    while stream.read(&mut sink).is_ok() {}
}

fn localhost_script(port: u16) -> String {
    format!(
        r"window.__events = [];
const socket = new WebSocket('ws://localhost:{port}/socket');
socket.addEventListener('open', () => window.__events.push(['open']));
socket.addEventListener('error', () => window.__events.push(['error']));
socket.addEventListener('close', event => {{
  window.__events.push(['close', event.code, event.wasClean]);
}});
"
    )
}

fn localhost_page(port: u16) -> String {
    format!(
        "<!doctype html><body><script>{}</script>",
        localhost_script(port)
    )
}

fn wait_for_events(
    client: &mut cdp::Client,
    session: &str,
    deadline: Duration,
) -> Vec<serde_json::Value> {
    let started = Instant::now();
    loop {
        let reported = evaluate(client, session, "window.__events");
        let events: Vec<serde_json::Value> =
            serde_json::from_value(reported.clone()).unwrap_or_default();
        if events
            .iter()
            .any(|event| event[0] == json!("open") || event[0] == json!("close"))
        {
            return events;
        }
        assert!(
            started.elapsed() < deadline,
            "the socket never opened or failed: {reported}"
        );
        std::thread::sleep(Duration::from_millis(20));
    }
}

// https://www.rfc-editor.org/rfc/rfc6761#section-6.3
// https://www.rfc-editor.org/rfc/rfc8305#section-3
#[test]
fn a_local_page_reaches_an_ipv4_only_server_through_localhost() {
    let sockets = LoopbackSocketServer::on_ipv4_only();
    let page = localhost_page(sockets.port);
    let (listener, origin) = server();
    let server = TestServer::serve_on(
        listener,
        vec![("/page.html", ok("text/html", page.as_bytes()))],
    );
    let (_fixture, mut client, session) = open_page(
        "tinybrowser-websocket-localhost-page",
        &format!("http://localhost:{}/page.html", origin.port()),
    );

    let events = wait_for_events(&mut client, &session, Duration::from_secs(10));
    assert_eq!(events, vec![json!(["open"])]);
    let requests = sockets.requests();
    assert_eq!(requests.len(), 1, "{requests:?}");
    assert!(
        requests[0].contains(&format!("localhost:{}", sockets.port)),
        "the handshake used localhost: {}",
        requests[0]
    );
    assert!(server.requested("/page.html"));
}

// https://www.rfc-editor.org/rfc/rfc6761#section-6.3
// https://chromium.googlesource.com/chromium/src/+/main/net/base/url_util.cc
#[test]
fn an_extension_page_reaches_an_ipv4_only_server_through_localhost() {
    let sockets = LoopbackSocketServer::on_ipv4_only();
    let mut fixture = Fixture::new("tinybrowser-websocket-extension-page");
    let root = fixture.data().join("websocket-extension");
    std::fs::create_dir_all(&root).expect("extension dir");
    std::fs::write(
        root.join("manifest.json"),
        br#"{"manifest_version": 3, "name": "Socket Extension", "version": "1.0",
            "host_permissions": ["http://localhost/*", "<all_urls>"],
            "action": {"default_popup": "page.html"}}"#,
    )
    .expect("manifest");
    std::fs::write(
        root.join("page.html"),
        b"<!doctype html><title>Socket page</title><script src=\"page.js\"></script>",
    )
    .expect("page");
    std::fs::write(
        root.join("page.js"),
        localhost_script(sockets.port).as_bytes(),
    )
    .expect("script");
    fixture.spawn_daemon();
    let _ = fixture.wait_json();
    let mut client = fixture.connect();
    let installed = client
        .call("Extensions.loadUnpacked", &json!({"path": root}), None)
        .expect("loadUnpacked");
    let id = installed["id"].as_str().expect("id").to_owned();
    let session = load_page(
        &mut client,
        &format!("chrome-extension://{id}/page.html"),
        Duration::from_secs(10),
    );

    let events = wait_for_events(&mut client, &session, Duration::from_secs(10));
    assert_eq!(events, vec![json!(["open"])]);
    assert_eq!(sockets.requests().len(), 1);
}
