use std::io::{Read, Write};
use std::net::{TcpListener, TcpStream};
use std::process::{Command, Stdio};
use std::thread;
use std::time::{Duration, Instant};

use crate::fixture::{
    BidiSocket, Fixture, PIXEL, TLS_CA_FLAG, TestServer, archive_extension, attach, base64_decode,
    bidi_call, bidi_runtime, ok, png_dimensions, poll_until,
};
use base64::Engine as _;
use base64::engine::general_purpose::STANDARD as BASE64_STANDARD;
use serde_json::{Value, json};

pub(crate) fn start(extra_args: Vec<String>) -> (String, Fixture) {
    start_in(Fixture::new("tinybrowser-webdriver"), extra_args)
}

fn start_in(mut fixture: Fixture, extra_args: Vec<String>) -> (String, Fixture) {
    let listener = TcpListener::bind("127.0.0.1:0").expect("bind");
    let port = listener.local_addr().expect("addr").port();
    drop(listener);
    let mut command = Command::new(env!("CARGO_BIN_EXE_tinybrowser"));
    command.args(["daemon", "serve"]);
    command.arg(format!("--port={port}"));
    command.args(extra_args);
    let child = command
        .env("XDG_RUNTIME_DIR", fixture.runtime())
        .env("XDG_DATA_HOME", fixture.data())
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn()
        .expect("spawn WebDriver");
    fixture.append_child(child);
    (format!("127.0.0.1:{port}"), fixture)
}

struct HttpResponse {
    status: u16,
    content_type: Option<String>,
    body: Vec<u8>,
}

fn send(addr: &str, method: &str, path: &str, body: Option<&str>) -> HttpResponse {
    let payload = body.unwrap_or("");
    test_support::wait_until(
        "the webdriver socket to accept",
        Duration::from_secs(5),
        || {
            let mut stream = TcpStream::connect(addr).ok()?;
            stream
                .set_read_timeout(Some(Duration::from_secs(10)))
                .expect("read timeout is settable");
            let req = format!(
                "{method} {path} HTTP/1.1\r\nHost: 127.0.0.1\r\nContent-Type: application/json; charset=utf-8\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{payload}",
                payload.len()
            );
            stream.write_all(req.as_bytes()).expect("write");
            let mut buf = Vec::new();
            stream.read_to_end(&mut buf).expect("read");
            let split = buf
                .windows(4)
                .position(|window| window == b"\r\n\r\n")
                .expect("http header terminator");
            let head = String::from_utf8_lossy(&buf[..split]);
            let mut lines = head.split("\r\n");
            let status = lines
                .next()
                .and_then(|line| line.split_whitespace().nth(1))
                .and_then(|code| code.parse().ok())
                .expect("status line");
            let content_type = lines.find_map(|line| {
                let (name, value) = line.split_once(':')?;
                name.eq_ignore_ascii_case("content-type")
                    .then(|| value.trim().to_owned())
            });
            Some(HttpResponse {
                status,
                content_type,
                body: buf[split + 4..].to_vec(),
            })
        },
    )
}

pub(crate) fn request(addr: &str, method: &str, path: &str, body: Option<&str>) -> Value {
    serde_json::from_slice(&send(addr, method, path, body).body).expect("json")
}

pub(crate) fn https_server() -> (String, TestServer) {
    let server = TestServer::start_tls(|_| {
        ok(
            "text/html",
            b"<!doctype html><script>\
              if (parent !== window) parent.postMessage(String(isSecureContext), '*');\
              </script><title>trusted</title>",
        )
    });
    (format!("https://{}/", server.address()), server)
}

fn navigate_new_session(addr: &str, url: &str) -> Value {
    let id = create_session(addr);
    request(
        addr,
        "POST",
        &format!("/session/{id}/url"),
        Some(&json!({ "url": url }).to_string()),
    )
}

#[test]
fn a_tls_ca_from_the_command_line_makes_an_https_navigation_load() {
    let (url, _server) = https_server();

    let untrusted = Fixture::new("tinybrowser-webdriver-tls-ca-untrusted");
    let (addr, _fixture) = start_in(untrusted, Vec::new());
    let refused = navigate_new_session(&addr, &url);
    assert!(
        refused["value"]["error"].is_string(),
        "an unknown certificate must fail the navigation: {refused}"
    );

    let trusted = Fixture::new("tinybrowser-webdriver-tls-ca-trusted");
    let (addr, _fixture) = start_in(trusted, vec![TLS_CA_FLAG.to_owned()]);
    let loaded = navigate_new_session(&addr, &url);
    assert_eq!(loaded["value"], Value::Null, "{loaded}");
}

// https://html.spec.whatwg.org/multipage/webappapis.html#secure-contexts
#[test]
fn an_https_child_of_an_insecure_parent_is_not_a_secure_context() {
    let (url, _server) = https_server();
    let parent = TestServer::start(
        vec![(
            "/",
            ok(
                "text/html",
                format!(
                    "<!doctype html><iframe src=\"{url}\"></iframe>\
                     <script>addEventListener('message', event => window.__child = event.data)</script>"
                )
                .as_bytes(),
            ),
        )],
        None,
    );

    let fixture = Fixture::new("tinybrowser-webdriver-secure-context");
    let (addr, _fixture) = start_in(
        fixture,
        vec![
            TLS_CA_FLAG.to_owned(),
            "--resolve=*.test=127.0.0.1".to_owned(),
        ],
    );
    let id = create_session(&addr);
    navigate(
        &addr,
        &id,
        &format!("http://example.test:{}/", parent.address().port()),
    );

    poll_until("the https child to report its bit", || {
        let reported = request(
            &addr,
            "POST",
            &format!("/session/{id}/execute/sync"),
            Some(r#"{"script":"return window.__child ?? 'pending'","args":[]}"#),
        );
        (reported["value"] == json!("false")).then_some(())
    });
}

#[test]
fn session_execute_script_roundtrip() {
    let (addr, _fixture) = start(Vec::new());

    let status = request(&addr, "GET", "/status", None);
    assert_eq!(status["value"]["ready"], json!(true));

    let id = create_session(&addr);

    let added = request(
        &addr,
        "POST",
        &format!("/session/{id}/execute/sync"),
        Some(r#"{"script":"return 1+1","args":[]}"#),
    );
    assert_eq!(added["value"].as_f64(), Some(2.0));

    let nested = request(
        &addr,
        "POST",
        &format!("/session/{id}/execute/sync"),
        Some(r#"{"script":"return [1,['x']]","args":[]}"#),
    );
    assert_eq!(nested["value"], json!([1.0, ["x"]]));

    let async_result = request(
        &addr,
        "POST",
        &format!("/session/{id}/execute/async"),
        Some(r#"{"script":"arguments[0](3)","args":[]}"#),
    );
    assert_eq!(async_result["value"].as_f64(), Some(3.0));

    let delayed = request(
        &addr,
        "POST",
        &format!("/session/{id}/execute/async"),
        Some(
            r#"{"script":"var cb = arguments[0]; setTimeout(function() { cb(4); }, 0);","args":[]}"#,
        ),
    );
    assert_eq!(delayed["value"].as_f64(), Some(4.0));

    let nan = request(
        &addr,
        "POST",
        &format!("/session/{id}/execute/sync"),
        Some(r#"{"script":"return NaN","args":[]}"#),
    );
    assert_eq!(nan["value"], json!(null));

    let enumerated = request(
        &addr,
        "POST",
        &format!("/session/{id}/execute/sync"),
        Some(
            r#"{"script":"return Object.keys(globalThis).filter(function(k){return k.indexOf('__tb_webdriver')===0||k.indexOf('__wd_')===0})","args":[]}"#,
        ),
    );
    assert_eq!(enumerated["value"], json!([]));
    let click_type = request(
        &addr,
        "POST",
        &format!("/session/{id}/execute/sync"),
        Some(r#"{"script":"return typeof __tb_webdriver_click","args":[]}"#),
    );
    assert_eq!(click_type["value"], json!("undefined"));
}

#[test]
fn execute_sync_waits_for_returned_promise_or_script_timeout() {
    let (addr, _fixture) = start(Vec::new());

    let id = create_session(&addr);

    let resolved = request(
        &addr,
        "POST",
        &format!("/session/{id}/execute/sync"),
        Some(r#"{"script":"return Promise.resolve(7)","args":[]}"#),
    );
    assert_eq!(resolved["value"].as_f64(), Some(7.0));

    let delayed = request(
        &addr,
        "POST",
        &format!("/session/{id}/execute/sync"),
        Some(
            r#"{"script":"return new Promise(function(resolve) { setTimeout(function() { resolve(8); }, 0); })","args":[]}"#,
        ),
    );
    assert_eq!(delayed["value"].as_f64(), Some(8.0));

    let rejected = request(
        &addr,
        "POST",
        &format!("/session/{id}/execute/sync"),
        Some(r#"{"script":"return Promise.reject()","args":[]}"#),
    );
    assert_eq!(rejected["value"]["error"], json!("javascript error"));

    let empty_reject = request(
        &addr,
        "POST",
        &format!("/session/{id}/execute/sync"),
        Some(r#"{"script":"return Promise.reject('')","args":[]}"#),
    );
    assert_eq!(empty_reject["value"]["error"], json!("javascript error"));

    let wait_object = request(
        &addr,
        "POST",
        &format!("/session/{id}/execute/sync"),
        Some(r#"{"script":"return { __wd_wait: true }","args":[]}"#),
    );
    assert_eq!(wait_object["value"], json!({"__wd_wait": true}));

    request(
        &addr,
        "POST",
        &format!("/session/{id}/timeouts"),
        Some(r#"{"script":200}"#),
    );
    let started = Instant::now();
    let timed_out = request(
        &addr,
        "POST",
        &format!("/session/{id}/execute/sync"),
        Some(
            r#"{"script":"return new Promise(function(resolve) { setTimeout(function() { resolve(1); }, 30000); })","args":[]}"#,
        ),
    );
    assert_eq!(timed_out["value"]["error"], json!("script timeout"));
    assert!(
        started.elapsed() < Duration::from_secs(2),
        "script timeout waited {:?}",
        started.elapsed()
    );

    request(
        &addr,
        "POST",
        &format!("/session/{id}/timeouts"),
        Some(r#"{"script":400}"#),
    );
    let started = Instant::now();
    let remaining_budget = request(
        &addr,
        "POST",
        &format!("/session/{id}/execute/sync"),
        Some(
            r#"{"script":"var t = Date.now(); while (Date.now() - t < 250) {} return new Promise(function(resolve) { setTimeout(function() { resolve(1); }, 250); });","args":[]}"#,
        ),
    );
    assert_eq!(remaining_budget["value"]["error"], json!("script timeout"));
    assert!(
        started.elapsed() < Duration::from_secs(2),
        "shared script timeout waited {:?}",
        started.elapsed()
    );
}

#[test]
fn navigate_returns_after_load_not_after_timers() {
    let server = spawn_page(
        "<!doctype html><script>window.early = 1; setTimeout(function() { window.late = 1; }, 30000);</script>",
    );
    let server_addr = server.address();

    let (addr, _fixture) = start(Vec::new());

    let id = create_session(&addr);

    let started = Instant::now();
    navigate(&addr, &id, &format!("http://{server_addr}/"));
    assert!(
        started.elapsed() < Duration::from_secs(2),
        "navigate waited for host timers"
    );

    let early = request(
        &addr,
        "POST",
        &format!("/session/{id}/execute/sync"),
        Some(r#"{"script":"return window.early","args":[]}"#),
    );
    assert_eq!(early["value"].as_f64(), Some(1.0));

    let late = request(
        &addr,
        "POST",
        &format!("/session/{id}/execute/sync"),
        Some(r#"{"script":"return typeof window.late","args":[]}"#),
    );
    assert_eq!(late["value"], json!("undefined"));
}

// https://w3c.github.io/webdriver/#navigation
#[test]
fn navigating_to_a_fragment_applies_before_the_command_returns() {
    let server = spawn_page("<!doctype html><div id=target>target</div>");
    let origin = format!("http://{}", server.address());
    let (addr, _fixture) = start(Vec::new());
    let id = create_session(&addr);
    navigate(&addr, &id, &format!("{origin}/"));

    let target = format!("{origin}/#target");
    navigate(&addr, &id, &target);

    let probe = request(
        &addr,
        "POST",
        &format!("/session/{id}/execute/sync"),
        Some(
            &json!({
                "script": "return JSON.stringify({href: location.href, target: document.querySelector(':target')?.id ?? null})",
                "args": [],
            })
            .to_string(),
        ),
    );
    assert_eq!(
        probe["value"],
        json!(format!(r#"{{"href":"{target}","target":"target"}}"#)),
        "the fragment URL and :target apply by the time navigate replies: {probe}"
    );
}

#[test]
fn image_load_capture_stops_at_the_document() {
    let server = TestServer::start(
        vec![
            (
                "/",
                ok(
                    "text/html",
                    b"<!doctype html><title>load path</title><script>\
window.windowHits = [];\
window.documentHits = [];\
window.addEventListener('load', (event) => { window.windowHits.push(event.target === window ? 'window' : event.target.tagName); }, true);\
document.addEventListener('load', (event) => { window.documentHits.push(event.target.tagName); }, true);\
</script><img src=\"/pixel.png\">",
                ),
            ),
            ("/pixel.png", ok("image/png", PIXEL)),
        ],
        None,
    );
    let server_addr = server.address();

    let (addr, _fixture) = start(Vec::new());
    let id = create_session(&addr);
    navigate(&addr, &id, &format!("http://{server_addr}/"));

    let hits = request(
        &addr,
        "POST",
        &format!("/session/{id}/execute/sync"),
        Some(
            r#"{"script":"return JSON.stringify({window: window.windowHits, document: window.documentHits})","args":[]}"#,
        ),
    );
    let hits: Value =
        serde_json::from_str(hits["value"].as_str().expect("hits string")).expect("hits json");
    // https://dom.spec.whatwg.org/#get-the-parent
    assert_eq!(
        hits["window"],
        json!(["window"]),
        "image load reached window"
    );
    assert_eq!(
        hits["document"],
        json!(["IMG"]),
        "image load skipped document"
    );
}

#[test]
fn new_window_uses_builder_resolve_map() {
    let server = spawn_page("<!doctype html><title>mapped</title>");
    let server_addr = server.address();

    let (addr, _fixture) = start(vec!["--resolve=*.test=127.0.0.1".to_owned()]);

    let id = create_session(&addr);

    let opened = request(
        &addr,
        "POST",
        &format!("/session/{id}/window/new"),
        Some("{}"),
    );
    let handle = opened["value"]["handle"]
        .as_str()
        .expect("handle")
        .to_owned();
    request(
        &addr,
        "POST",
        &format!("/session/{id}/window"),
        Some(&format!(r#"{{"handle":"{handle}"}}"#)),
    );

    navigate(
        &addr,
        &id,
        &format!("http://web-platform.test:{}/", server_addr.port()),
    );

    let current = request(&addr, "GET", &format!("/session/{id}/url"), None);
    assert_eq!(
        current["value"].as_str().expect("url"),
        format!("http://web-platform.test:{}/", server_addr.port())
    );
}

#[test]
fn one_session_delete_closes_tabs_close_last_window_invalidates() {
    let (addr, _fixture) = start(Vec::new());

    let id = create_session(&addr);
    let second = request(&addr, "POST", "/session", Some("{}"));
    assert_eq!(second["value"]["error"], json!("session not created"));

    request(
        &addr,
        "POST",
        &format!("/session/{id}/window/new"),
        Some("{}"),
    );
    request(&addr, "DELETE", &format!("/session/{id}"), None);
    let gone = request(&addr, "GET", &format!("/session/{id}/window"), None);
    assert_eq!(gone["value"]["error"], json!("invalid session id"));

    let id = create_session(&addr);
    let handles = request(&addr, "GET", &format!("/session/{id}/window/handles"), None);
    assert_eq!(
        handles["value"].as_array().map(Vec::len),
        Some(1),
        "a new session starts with one window after DELETE closed the old tabs"
    );
    let closed = request(&addr, "DELETE", &format!("/session/{id}/window"), None);
    assert_eq!(closed["value"], json!([]));
    let invalid = request(&addr, "GET", &format!("/session/{id}/window"), None);
    assert_eq!(invalid["value"]["error"], json!("invalid session id"));
}

// https://html.spec.whatwg.org/multipage/window-object.html#dom-window-close
#[test]
fn a_page_close_during_execute_returns() {
    let page = spawn_page("<!doctype html><title>closer</title>");
    let (addr, _fixture) = start(Vec::new());
    let id = create_session(&addr);
    navigate(
        &addr,
        &id,
        &format!("http://127.0.0.1:{}/", page.address().port()),
    );

    let closed = request(
        &addr,
        "POST",
        &format!("/session/{id}/execute/sync"),
        Some(r#"{"script":"window.close(); return 1","args":[]}"#),
    );
    assert_eq!(closed["value"].as_f64(), Some(1.0), "{closed}");
}

// https://w3c.github.io/webdriver/#get-window-handles
// https://w3c.github.io/webdriver/#switch-to-window
#[test]
fn a_script_popup_is_a_switchable_window_handle() {
    let page = b"<!doctype html><title>opener</title>";
    let popup = b"<!doctype html><title>popup</title>";
    let server = TestServer::start(
        vec![
            ("/", ok("text/html", page)),
            ("/popup", ok("text/html", popup)),
        ],
        None,
    );
    let origin = format!("http://{}", server.address());
    let (addr, _fixture) = start(Vec::new());
    let id = create_session(&addr);
    navigate(&addr, &id, &origin);

    let before = request(&addr, "GET", &format!("/session/{id}/window/handles"), None);
    assert_eq!(before["value"].as_array().map(Vec::len), Some(1));
    let current = request(&addr, "GET", &format!("/session/{id}/window"), None);
    let opener = current["value"].as_str().expect("handle").to_owned();

    let popup_url = format!("http://localhost:{}/popup", server.address().port());
    let opened_popup = request(
        &addr,
        "POST",
        &format!("/session/{id}/execute/sync"),
        Some(
            &json!({
                "script": format!("return window.open({popup_url:?}, '_blank') !== null"),
                "args": [],
            })
            .to_string(),
        ),
    );
    assert_eq!(opened_popup["value"], json!(true), "{opened_popup}");

    let handles = wait_for_handles(&addr, &id, 2);
    let popup_handle = handles
        .iter()
        .find(|handle| **handle != opener)
        .cloned()
        .expect("the popup handle");
    let switched = request(
        &addr,
        "POST",
        &format!("/session/{id}/window"),
        Some(&json!({"handle": popup_handle}).to_string()),
    );
    assert_eq!(switched["value"], Value::Null, "{switched}");
    wait_for_url(&addr, &id, &popup_url);

    let closed = request(&addr, "DELETE", &format!("/session/{id}/window"), None);
    assert_eq!(
        closed["value"].as_array().map(Vec::len),
        Some(1),
        "the opener's handle remains: {closed}"
    );
    wait_for_handles(&addr, &id, 1);
}

fn wait_for_handles(addr: &str, id: &str, count: usize) -> Vec<String> {
    poll_until(
        &format!("the session to have {count} window handles"),
        || {
            let reply = request(addr, "GET", &format!("/session/{id}/window/handles"), None);
            let handles: Vec<String> = reply["value"].as_array().map_or_default(|values| {
                values
                    .iter()
                    .filter_map(Value::as_str)
                    .map(str::to_owned)
                    .collect()
            });
            (handles.len() == count).then_some(handles)
        },
    )
}

fn wait_for_url(addr: &str, id: &str, expected: &str) {
    poll_until(&format!("the current window to reach {expected}"), || {
        let reply = request(addr, "GET", &format!("/session/{id}/url"), None);
        (reply["value"] == json!(expected)).then_some(())
    });
}

const ELEMENT_KEY: &str = "element-6066-11e4-a52e-4f735466cecf";
fn spawn_page(html: &'static str) -> TestServer {
    TestServer::start(
        vec![("/", ok("text/html; charset=utf-8", html.as_bytes()))],
        None,
    )
}

pub(crate) fn create_session(addr: &str) -> String {
    let created = request(addr, "POST", "/session", Some("{}"));
    created["value"]["sessionId"]
        .as_str()
        .expect("session id")
        .to_owned()
}

pub(crate) fn navigate(addr: &str, id: &str, url: &str) {
    let navigated = request(
        addr,
        "POST",
        &format!("/session/{id}/url"),
        Some(&json!({ "url": url }).to_string()),
    );
    assert_eq!(navigated["value"], Value::Null);
}

fn find(addr: &str, id: &str, selector: &str) -> String {
    let body = json!({"using": "css selector", "value": selector}).to_string();
    let found = request(addr, "POST", &format!("/session/{id}/element"), Some(&body));
    found["value"][ELEMENT_KEY]
        .as_str()
        .expect("element id")
        .to_owned()
}

// https://w3c.github.io/webdriver/#element-send-keys
#[test]
fn send_keys_types_at_the_selection_a_page_left_in_an_unfocused_editing_host() {
    let page = spawn_page("<!doctype html><div id=host contenteditable>abcd</div>");
    let page_port = page.address().port();
    let (addr, _fixture) = start(Vec::new());
    let id = create_session(&addr);
    navigate(&addr, &id, &format!("http://127.0.0.1:{page_port}/"));
    let execute = |script: &str| {
        request(
            &addr,
            "POST",
            &format!("/session/{id}/execute/sync"),
            Some(&json!({"script": script, "args": []}).to_string()),
        )["value"]
            .clone()
    };
    execute("getSelection().collapse(document.getElementById('host').firstChild, 2)");
    let host = find(&addr, &id, "#host");
    let sent = request(
        &addr,
        "POST",
        &format!("/session/{id}/element/{host}/value"),
        Some(r#"{"text":"XY"}"#),
    );
    assert_eq!(sent["value"], Value::Null);
    assert_eq!(
        execute("return document.getElementById('host').textContent"),
        json!("abXYcd")
    );
}

#[test]
fn element_roundtrip() {
    let page = spawn_page("<!doctype html><button id=b>B</button><input id=i>");
    let page_port = page.address().port();
    let (addr, _fixture) = start(Vec::new());
    let id = create_session(&addr);
    navigate(&addr, &id, &format!("http://127.0.0.1:{page_port}/"));

    let held = request(
        &addr,
        "POST",
        &format!("/session/{id}/execute/sync"),
        Some(
            r#"{"script":"window.__clicks=0; document.getElementById('b').addEventListener('click', e => { window.__clicks += e.isTrusted ? 10 : 1 }); window.__input = document.getElementById('i'); return 1","args":[]}"#,
        ),
    );
    assert_eq!(held["value"].as_f64(), Some(1.0));

    let button = find(&addr, &id, "#b");
    let clicked = request(
        &addr,
        "POST",
        &format!("/session/{id}/element/{button}/click"),
        Some("{}"),
    );
    assert_eq!(clicked["value"], Value::Null);
    let clicks = request(
        &addr,
        "POST",
        &format!("/session/{id}/execute/sync"),
        Some(r#"{"script":"return window.__clicks","args":[]}"#),
    );
    assert_eq!(clicks["value"].as_f64(), Some(10.0));

    let input = find(&addr, &id, "#i");
    let sent = request(
        &addr,
        "POST",
        &format!("/session/{id}/element/{input}/value"),
        Some(r#"{"text":"hi"}"#),
    );
    assert_eq!(sent["value"], Value::Null);
    let value = request(
        &addr,
        "POST",
        &format!("/session/{id}/execute/sync"),
        Some(r#"{"script":"return window.__input.value","args":[]}"#),
    );
    assert_eq!(value["value"], json!("hi"));

    let script_ref = request(
        &addr,
        "POST",
        &format!("/session/{id}/execute/sync"),
        Some(r#"{"script":"return document.getElementById('b')","args":[]}"#),
    );
    let script_ref = script_ref["value"][ELEMENT_KEY]
        .as_str()
        .expect("script element id")
        .to_owned();
    let clicked_again = request(
        &addr,
        "POST",
        &format!("/session/{id}/element/{script_ref}/click"),
        Some("{}"),
    );
    assert_eq!(clicked_again["value"], Value::Null);

    let many = request(
        &addr,
        "POST",
        &format!("/session/{id}/elements"),
        Some(r#"{"using":"css selector","value":"*"}"#),
    );
    assert!(
        many["value"]
            .as_array()
            .is_some_and(|items| items.len() > 1)
    );

    let bad = request(
        &addr,
        "POST",
        &format!("/session/{id}/element"),
        Some(r#"{"using":"css selector","value":"??"}"#),
    );
    assert_eq!(bad["value"]["error"], json!("invalid selector"));

    let rect = request(
        &addr,
        "GET",
        &format!("/session/{id}/element/{button}/rect"),
        None,
    );
    assert!(
        rect["value"]["width"]
            .as_f64()
            .is_some_and(|width| width > 0.0)
    );
}

// https://w3c.github.io/webdriver/#element-click
#[test]
fn an_element_click_in_a_frame_leaves_the_tab_pointer_there() {
    let page = spawn_page(
        "<!doctype html><body style=\"margin:0\">\
         <iframe id=child style=\"display:block;border:0;width:300px;height:100px\" \
         srcdoc=\"<button id=b onclick='parent.log.push(&quot;click&quot;)' \
         onmouseout='parent.log.push(&quot;mouseout&quot;)'>B</button>\"></iframe>\
         <script>globalThis.log = [];</script>",
    );
    let page_port = page.address().port();
    let (addr, _fixture) = start(Vec::new());
    let id = create_session(&addr);
    navigate(&addr, &id, &format!("http://127.0.0.1:{page_port}/"));
    let post = |command: &str, body: &str| {
        request(
            &addr,
            "POST",
            &format!("/session/{id}/{command}"),
            Some(body),
        )
    };

    post("frame", r#"{"id":0}"#);
    let button = find(&addr, &id, "#b");
    let clicked = post(&format!("element/{button}/click"), "{}");
    assert_eq!(clicked["value"], Value::Null);
    post("frame/parent", "{}");
    post(
        "actions",
        r#"{"actions":[{"type":"pointer","id":"mouse","actions":[{"type":"pointerMove","x":200,"y":200}]}]}"#,
    );

    let log = post("execute/sync", r#"{"script":"return log","args":[]}"#);
    assert_eq!(log["value"], json!(["click", "mouseout"]));
}

#[test]
fn cookie_roundtrip() {
    let page = spawn_page("<!doctype html><title>cookies</title>");
    let page_port = page.address().port();
    let (addr, _fixture) = start(Vec::new());
    let id = create_session(&addr);
    navigate(&addr, &id, &format!("http://127.0.0.1:{page_port}/"));

    let script_set = request(
        &addr,
        "POST",
        &format!("/session/{id}/execute/sync"),
        Some(r#"{"script":"document.cookie='a=1; path=/'; return document.cookie","args":[]}"#),
    );
    assert_eq!(script_set["value"], json!("a=1"));
    let named = request(&addr, "GET", &format!("/session/{id}/cookie/a"), None);
    assert_eq!(named["value"]["value"], json!("1"));
    assert_eq!(named["value"]["sameSite"], json!("None"));
    let added = request(
        &addr,
        "POST",
        &format!("/session/{id}/cookie"),
        Some(r#"{"cookie":{"name":"h","value":"2","path":"/","httpOnly":true}}"#),
    );
    assert_eq!(added["value"], Value::Null);
    let http_only = request(&addr, "GET", &format!("/session/{id}/cookie/h"), None);
    assert_eq!(http_only["value"]["httpOnly"], json!(true));
    let all = request(&addr, "GET", &format!("/session/{id}/cookie"), None);
    assert_eq!(all["value"].as_array().map(Vec::len), Some(2));
    let deleted_one = request(&addr, "DELETE", &format!("/session/{id}/cookie/a"), None);
    assert_eq!(deleted_one["value"], Value::Null);
    let after_one = request(&addr, "GET", &format!("/session/{id}/cookie"), None);
    let remaining_names: Vec<&str> = after_one["value"]
        .as_array()
        .expect("cookie list")
        .iter()
        .filter_map(|cookie| cookie["name"].as_str())
        .collect();
    assert_eq!(remaining_names, vec!["h"]);
    let cleared = request(&addr, "DELETE", &format!("/session/{id}/cookie"), None);
    assert_eq!(cleared["value"], Value::Null);
    let remaining = request(&addr, "GET", &format!("/session/{id}/cookie"), None);
    assert_eq!(remaining["value"], json!([]));
}

// https://w3c.github.io/webdriver/#dfn-associated-cookies
#[test]
fn cookie_commands_use_the_current_frame_document() {
    let parent = ok(
        "text/html; charset=utf-8",
        b"<!doctype html><iframe src=\"/two/\"></iframe>",
    );
    let child = ok(
        "text/html; charset=utf-8",
        b"<!doctype html><title>child</title>",
    );
    let server = TestServer::start(vec![("/one/", parent), ("/two/", child)], None);
    let port = server.address().port();
    let (addr, _fixture) = start(Vec::new());
    let id = create_session(&addr);
    navigate(&addr, &id, &format!("http://127.0.0.1:{port}/one/"));
    let cookies = |method: &str| request(&addr, method, &format!("/session/{id}/cookie"), None);
    let switch = |path: &str, body: &str| {
        let switched = request(&addr, "POST", &format!("/session/{id}/{path}"), Some(body));
        assert_eq!(switched["value"], Value::Null, "{switched}");
    };

    switch("frame", r#"{"id":0}"#);
    let added = request(
        &addr,
        "POST",
        &format!("/session/{id}/cookie"),
        Some(r#"{"cookie":{"name":"p","value":"1","path":"/two"}}"#),
    );
    assert_eq!(added["value"], Value::Null, "{added}");
    let in_frame = cookies("GET");
    assert_eq!(in_frame["value"][0]["name"], json!("p"), "{in_frame}");

    switch("frame/parent", "{}");
    assert_eq!(cookies("GET")["value"], json!([]));
    assert_eq!(cookies("DELETE")["value"], Value::Null);
    switch("frame", r#"{"id":0}"#);
    assert_eq!(
        cookies("GET")["value"].as_array().map(Vec::len),
        Some(1),
        "a delete from /one/ must not reach the /two cookie"
    );

    assert_eq!(cookies("DELETE")["value"], Value::Null);
    assert_eq!(cookies("GET")["value"], json!([]));
}

#[test]
fn window_rect_roundtrip() {
    let (addr, _fixture) = start(Vec::new());
    let id = create_session(&addr);

    let initial = request(&addr, "GET", &format!("/session/{id}/window/rect"), None);
    assert_eq!(initial["value"]["width"], json!(800));
    let set = request(
        &addr,
        "POST",
        &format!("/session/{id}/window/rect"),
        Some(r#"{"x":150,"y":175}"#),
    );
    assert_eq!(set["value"]["x"], json!(150));
    assert_eq!(set["value"]["y"], json!(175));
    let got = request(&addr, "GET", &format!("/session/{id}/window/rect"), None);
    assert_eq!(got["value"]["x"], json!(150));
    assert_eq!(got["value"]["y"], json!(175));

    let bad = request(
        &addr,
        "POST",
        &format!("/session/{id}/window/rect"),
        Some(r#"{"width":-1}"#),
    );
    assert_eq!(bad["value"]["error"], json!("invalid argument"));
    let unchanged = request(&addr, "GET", &format!("/session/{id}/window/rect"), None);
    assert_eq!(unchanged["value"]["width"], json!(800));
}

#[test]
fn execute_sync_interrupts_infinite_loop() {
    let (addr, _fixture) = start(Vec::new());
    let id = create_session(&addr);
    request(
        &addr,
        "POST",
        &format!("/session/{id}/timeouts"),
        Some(r#"{"script":200}"#),
    );
    let started = Instant::now();
    let timed_out = request(
        &addr,
        "POST",
        &format!("/session/{id}/execute/sync"),
        Some(r#"{"script":"while(true){}","args":[]}"#),
    );
    assert_eq!(timed_out["value"]["error"], json!("script timeout"));
    assert!(
        started.elapsed() < Duration::from_secs(2),
        "interrupt waited {:?}",
        started.elapsed()
    );
}

#[test]
fn unknown_element_click_and_perform_actions_validation() {
    let (addr, _fixture) = start(Vec::new());
    let id = create_session(&addr);
    let click = request(
        &addr,
        "POST",
        &format!("/session/{id}/element/1/click"),
        Some("{}"),
    );
    assert_eq!(click["value"]["error"], json!("no such element"));
    let actions = request(&addr, "POST", &format!("/session/{id}/actions"), Some("{}"));
    assert_eq!(actions["value"]["error"], json!("invalid argument"));
    let empty = request(
        &addr,
        "POST",
        &format!("/session/{id}/actions"),
        Some(r#"{"actions":[]}"#),
    );
    assert_eq!(empty["value"], Value::Null);
    let released = request(&addr, "DELETE", &format!("/session/{id}/actions"), None);
    assert_eq!(released["value"], Value::Null);
}

#[test]
fn bidi_session_roundtrip() {
    let (addr, _fixture) = start(Vec::new());
    let created = request(
        &addr,
        "POST",
        "/session",
        Some(r#"{"capabilities":{"alwaysMatch":{"webSocketUrl":true}}}"#),
    );
    let id = created["value"]["sessionId"]
        .as_str()
        .expect("session id")
        .to_owned();
    let url = created["value"]["capabilities"]["webSocketUrl"]
        .as_str()
        .expect("webSocketUrl capability")
        .to_owned();
    assert!(url.ends_with(&id), "{url} must name the session");

    let runtime = bidi_runtime();
    runtime.block_on(async {
        let (mut socket, _response) = tokio_tungstenite::connect_async(&url)
            .await
            .expect("bidi websocket");
        let mut next_id = 1_u64;
        let status = bidi_call(&mut socket, &mut next_id, "session.status", json!({})).await;
        assert_eq!(status["result"]["ready"], json!(true), "{status}");
        assert_eq!(status["result"]["message"], json!("ready"));

        let tree = bidi_call(&mut socket, &mut next_id, "browsingContext.getTree", json!({})).await;
        let contexts = tree["result"]["contexts"]
            .as_array()
            .expect("context list");
        assert!(!contexts.is_empty(), "{tree}");
        let context = contexts[0]["context"]
            .as_str()
            .expect("context id")
            .to_owned();

        let navigated = bidi_call(
            &mut socket,
            &mut next_id,
            "browsingContext.navigate",
            json!({"context": context, "url": "data:text/html,<title>bidi</title>", "wait": "complete"}),
        )
        .await;
        assert_eq!(
            navigated["result"]["url"],
            json!("data:text/html,<title>bidi</title>")
        );

        let evaluated = bidi_call(
            &mut socket,
            &mut next_id,
            "script.evaluate",
            json!({
                "expression": "document.title",
                "target": {"context": context},
                "awaitPromise": false,
                "resultOwnership": "none",
            }),
        )
        .await;
        assert_eq!(
            evaluated["result"]["result"]["value"],
            json!("bidi"),
            "{evaluated}"
        );
    });
}

// https://w3c.github.io/webdriver-bidi/#handle-an-incoming-message
// https://w3c.github.io/webdriver-bidi/#command-session-status
// https://w3c.github.io/webdriver-bidi/#command-session-new
#[test]
fn bidi_sessionless_commands_are_static_or_rejected() {
    let (addr, _fixture) = start(Vec::new());
    let ready = request(&addr, "GET", "/status", None);
    assert_eq!(ready["value"]["ready"], json!(true), "{ready}");
    let runtime = bidi_runtime();
    runtime.block_on(async {
        let (mut socket, _response) =
            tokio_tungstenite::connect_async(format!("ws://{addr}/session"))
                .await
                .expect("bidi websocket");
        let mut next_id = 1_u64;

        let status = bidi_call(&mut socket, &mut next_id, "session.status", json!({})).await;
        assert_eq!(status["result"]["ready"], json!(true), "{status}");

        for method in [
            "browser.close",
            "browsingContext.getTree",
            "tinybrowser:webExtension.getExtensions",
        ] {
            let reply = bidi_call(&mut socket, &mut next_id, method, json!({})).await;
            assert_eq!(
                reply["error"],
                json!("invalid session id"),
                "{method}: {reply}"
            );
        }

        let created = bidi_call(
            &mut socket,
            &mut next_id,
            "session.new",
            json!({"capabilities": {}}),
        )
        .await;
        assert!(created["result"]["sessionId"].is_string(), "{created}");

        let again = bidi_call(
            &mut socket,
            &mut next_id,
            "session.new",
            json!({"capabilities": {}}),
        )
        .await;
        assert_eq!(again["error"], json!("session not created"), "{again}");

        let tree = bidi_call(
            &mut socket,
            &mut next_id,
            "browsingContext.getTree",
            json!({}),
        )
        .await;
        assert!(tree["result"]["contexts"].is_array(), "{tree}");
    });
}

// https://w3c.github.io/webdriver-bidi/#command-script-addPreloadScript
// https://w3c.github.io/webdriver-bidi/#run-webdriver-bidi-preload-scripts
#[test]
fn bidi_preload_scripts_run_in_popups_iframes_and_sandboxes() {
    let page = b"<!doctype html><iframe src=/child></iframe><script>window.open('/popup')</script>";
    let server = TestServer::start(
        vec![
            ("/", ok("text/html", page)),
            ("/child", ok("text/html", b"<!doctype html><p>child</p>")),
            ("/popup", ok("text/html", b"<!doctype html><p>popup</p>")),
        ],
        None,
    );
    let origin = format!("http://{}", server.address());
    let (addr, _fixture) = start(Vec::new());
    bidi_runtime().block_on(async {
        let mut bidi = Bidi::connect(&addr).await;
        let main = bidi.context().await;
        bidi.subscribe(&["script.message"]).await;
        bidi.ok(
            "script.addPreloadScript",
            json!({
                "arguments": [{"type": "channel", "value": {"channel": "preload"}}],
                "functionDeclaration": "(channel) => { window.fromPreload = 'browser'; channel(document); }",
            }),
        )
        .await;
        bidi.ok(
            "script.addPreloadScript",
            json!({
                "sandbox": "preload",
                "arguments": [{"type": "channel", "value": {"channel": "sandbox"}}],
                "functionDeclaration": "(channel) => { window.fromSandbox = 'sandbox'; channel(document); }",
            }),
        )
        .await;
        bidi.navigate(&main, &format!("{origin}/")).await;
        let frame = bidi.child_context(&main).await;
        let popup = bidi.second_top_level_context(&main).await;
        for context in [&main, &frame, &popup] {
            bidi.wait_for_value(context, "window.fromPreload", "browser")
                .await;
        }
        assert_eq!(
            bidi.evaluate(&main, "String(window.fromSandbox)").await,
            "undefined",
            "a sandbox preload must not reach the window realm"
        );
        let sandbox = bidi
            .ok(
                "script.evaluate",
                json!({
                    "expression": "String(window.fromSandbox)",
                    "target": {"context": main, "sandbox": "preload"},
                    "awaitPromise": false,
                    "resultOwnership": "none",
                }),
            )
            .await;
        assert_eq!(
            sandbox["result"]["value"],
            json!("sandbox"),
            "a sandbox preload runs in its own realm: {sandbox}"
        );

        let messages = bidi.events(&["script.message"], Duration::from_millis(500)).await;
        let mut sandbox_realm = None;
        for (_, params) in &messages {
            let context = params["source"]["context"].as_str().expect("context");
            let shared = params["data"]["sharedId"].as_str().expect("sharedId");
            assert!(
                shared.starts_with(&format!("{context}_n_")),
                "a preload channel serializes nodes against its own context: {shared} in {context}"
            );
            if params["channel"] == json!("sandbox") && context == main {
                sandbox_realm = params["source"]["realm"].as_str().map(str::to_owned);
            }
        }
        assert!(
            messages.iter().any(|(_, params)| params["channel"] == json!("preload")),
            "a preload channel emits script.message: {messages:?}"
        );
        let realm = sandbox_realm.expect("a sandbox preload channel emits its realm");
        let realms = bidi
            .ok("script.getRealms", json!({"context": main}))
            .await;
        assert!(
            realms["realms"].as_array().is_some_and(|realms| realms
                .iter()
                .any(|info| info["realm"] == json!(realm) && info["sandbox"] == json!("preload"))),
            "a sandbox channel reports the realm it ran in: {realm} in {realms}"
        );
    });
}

// https://w3c.github.io/webdriver-bidi/#command-browsingContext-navigate
// https://w3c.github.io/webdriver-bidi/#event-browsingContext-fragmentNavigated
#[test]
fn bidi_navigate_to_a_fragment_completes_for_every_wait_and_frame() {
    let page = b"<!doctype html><iframe id=f src=/child></iframe>";
    let child = b"<!doctype html><p>child</p>";
    let server = TestServer::start(
        vec![
            ("/", ok("text/html", page)),
            ("/child", ok("text/html", child)),
        ],
        None,
    );
    let origin = format!("http://{}", server.address());
    let (addr, _fixture) = start(Vec::new());
    bidi_runtime().block_on(async {
        let mut bidi = Bidi::connect(&addr).await;
        let tree = bidi.ok("browsingContext.getTree", json!({})).await;
        let main = tree["contexts"][0]["context"]
            .as_str()
            .expect("main context")
            .to_owned();
        bidi.navigate(&main, &format!("{origin}/")).await;
        let frame = bidi.child_context(&main).await;
        for wait in ["none", "interactive", "complete"] {
            let target = format!("{origin}/#{wait}");
            let reply = tokio::time::timeout(
                Duration::from_secs(10),
                bidi.ok(
                    "browsingContext.navigate",
                    json!({"context": main.as_str(), "url": target, "wait": wait}),
                ),
            )
            .await
            .expect("a main-frame fragment navigation must not time out");
            assert_eq!(reply["url"], json!(target), "{wait}: {reply}");
            bidi.wait_for_value(&main, "location.hash", &format!("#{wait}"))
                .await;

            let target = format!("{origin}/child#{wait}");
            let reply = tokio::time::timeout(
                Duration::from_secs(10),
                bidi.ok(
                    "browsingContext.navigate",
                    json!({"context": frame.as_str(), "url": target, "wait": wait}),
                ),
            )
            .await
            .expect("an iframe fragment navigation must not time out");
            assert_eq!(reply["url"], json!(target), "{wait}: {reply}");
            bidi.wait_for_value(&frame, "location.hash", &format!("#{wait}"))
                .await;
        }
    });
}

// https://w3c.github.io/webdriver-bidi/#event-browsingContext-navigationStarted
#[test]
fn bidi_a_page_navigation_is_reported_once() {
    let server = TestServer::start(
        vec![
            ("/", ok("text/html", b"<!doctype html><p>a</p>")),
            ("/b", ok("text/html", b"<!doctype html><p>b</p>")),
        ],
        None,
    );
    let origin = format!("http://{}", server.address());
    let (addr, _fixture) = start(Vec::new());
    bidi_runtime().block_on(async {
        let mut bidi = Bidi::connect(&addr).await;
        let main = bidi.context().await;
        bidi.navigate(&main, &format!("{origin}/")).await;
        bidi.subscribe(&["browsingContext.navigationStarted"]).await;
        bidi.ok(
            "script.evaluate",
            json!({
                "expression": "setTimeout(() => { location.href = '/b'; }, 100)",
                "target": {"context": main},
                "awaitPromise": false,
                "resultOwnership": "none",
            }),
        )
        .await;
        bidi.wait_for_value(&main, "location.pathname", "/b").await;
        let started = bidi
            .expect_events(
                &["browsingContext.navigationStarted"],
                1,
                Duration::from_secs(1),
            )
            .await;
        assert_eq!(started.len(), 1, "{started:?}");
        assert_eq!(
            started[0].1["url"],
            json!(format!("{origin}/b")),
            "{started:?}"
        );
    });
}

// https://w3c.github.io/webdriver-bidi/#event-browsingContext-navigationStarted
#[test]
fn bidi_a_second_navigation_to_the_same_url_starts_again() {
    let server = TestServer::start(
        vec![
            ("/", ok("text/html", b"<!doctype html><p>a</p>")),
            ("/b", ok("text/html", b"<!doctype html><p>b</p>")),
        ],
        None,
    );
    let origin = format!("http://{}", server.address());
    let (addr, _fixture) = start(Vec::new());
    bidi_runtime().block_on(async {
        let mut bidi = Bidi::connect(&addr).await;
        let main = bidi.context().await;
        bidi.navigate(&main, &format!("{origin}/")).await;
        bidi.subscribe(&["browsingContext.navigationStarted"]).await;
        bidi.navigate(&main, &format!("{origin}/b")).await;
        bidi.navigate(&main, &format!("{origin}/b")).await;
        let started = bidi
            .expect_events(
                &["browsingContext.navigationStarted"],
                2,
                Duration::from_secs(1),
            )
            .await;
        assert_eq!(started.len(), 2, "{started:?}");
        assert_eq!(
            started[0].1["url"],
            json!(format!("{origin}/b")),
            "{started:?}"
        );
        assert_eq!(
            started[1].1["url"],
            json!(format!("{origin}/b")),
            "{started:?}"
        );
        assert_ne!(
            started[0].1["navigation"], started[1].1["navigation"],
            "{started:?}"
        );
    });
}

// https://w3c.github.io/webdriver-bidi/#event-browsingContext-navigationAborted
// https://w3c.github.io/webdriver-bidi/#command-browsingContext-navigate
#[test]
fn bidi_a_navigation_aborted_after_commit_returns_the_aborted_url() {
    let page = b"<!doctype html><script>setTimeout(() => { location.href = '/fast'; }, 300)</script><img src=/held>";
    let server = TestServer::start(
        vec![
            ("/", ok("text/html", page)),
            ("/fast", ok("text/html", b"<!doctype html><p>fast</p>")),
            ("/held", ok("image/png", b"held")),
        ],
        Some("/held"),
    );
    let origin = format!("http://{}", server.address());
    let (addr, _fixture) = start(Vec::new());
    bidi_runtime().block_on(async {
        let mut bidi = Bidi::connect(&addr).await;
        let main = bidi.context().await;
        bidi.subscribe(&[
            "browsingContext.navigationAborted",
            "browsingContext.navigationFailed",
        ])
        .await;
        let reply = tokio::time::timeout(
            Duration::from_secs(10),
            bidi.ok(
                "browsingContext.navigate",
                json!({"context": main, "url": format!("{origin}/"), "wait": "complete"}),
            ),
        )
        .await
        .expect("an aborted navigation must end the wait");
        assert_eq!(reply["url"], json!(format!("{origin}/")), "{reply}");
        let ended = bidi
            .expect_events(
                &[
                    "browsingContext.navigationAborted",
                    "browsingContext.navigationFailed",
                ],
                1,
                Duration::from_secs(1),
            )
            .await;
        assert_eq!(ended.len(), 1, "{ended:?}");
        assert_eq!(ended[0].0, "browsingContext.navigationAborted", "{ended:?}");
        assert_eq!(ended[0].1["url"], json!(format!("{origin}/")), "{ended:?}");
    });
    server.release();
}

// https://w3c.github.io/webdriver-bidi/#event-browsingContext-navigationStarted
#[test]
fn bidi_a_committed_navigation_clears_stale_navigation_reports() {
    let site_a = TestServer::start(
        vec![
            ("/", ok("text/html", b"<!doctype html><p>start</p>")),
            ("/other", ok("text/html", b"<!doctype html><p>other</p>")),
            ("/slow", ok("text/html", b"<!doctype html><p>slow</p>")),
        ],
        Some("/slow"),
    );
    let site_b = TestServer::start(
        vec![("/bridge", ok("text/html", b"<!doctype html><p>bridge</p>"))],
        None,
    );
    let origin_a = format!("http://localhost:{}", site_a.address().port());
    let origin_b = format!("http://127.0.0.1:{}", site_b.address().port());
    let slow_url = format!("{origin_a}/slow");
    let other_url = format!("{origin_a}/other");
    let bridge_url = format!("{origin_b}/bridge");
    let (addr, _fixture) = start(Vec::new());
    bidi_runtime().block_on(async {
        let mut bidi = Bidi::connect(&addr).await;
        let main = bidi.context().await;
        bidi.navigate(&main, &format!("{origin_a}/")).await;
        bidi.subscribe(&["browsingContext.navigationStarted"]).await;

        bidi.ok(
            "script.evaluate",
            json!({
                "expression": "location.href = '/slow'",
                "target": {"context": main},
                "awaitPromise": false,
            }),
        )
        .await;
        site_a.wait("/slow");
        let first_started = bidi
            .expect_events(
                &["browsingContext.navigationStarted"],
                1,
                Duration::from_millis(500),
            )
            .await;
        assert!(
            first_started
                .iter()
                .any(|(_, params)| params["url"] == json!(slow_url)),
            "first navigation to /slow must emit navigationStarted: {first_started:?}"
        );

        bidi.ok(
            "script.evaluate",
            json!({
                "expression": "location.href = '/other'",
                "target": {"context": main},
                "awaitPromise": false,
            }),
        )
        .await;
        bidi.wait_for_value(&main, "location.href", &other_url)
            .await;
        bidi.navigate(&main, &bridge_url).await;
        site_a.release();

        let _ = bidi
            .events(
                &["browsingContext.navigationStarted"],
                Duration::from_millis(100),
            )
            .await;

        bidi.ok(
            "script.evaluate",
            json!({
                "expression": format!("location.href = {slow_url:?}"),
                "target": {"context": main},
                "awaitPromise": false,
            }),
        )
        .await;
        site_a.wait_count("/slow", 2);
        let second_started = bidi
            .expect_events(
                &["browsingContext.navigationStarted"],
                1,
                Duration::from_millis(500),
            )
            .await;
        assert!(
            second_started
                .iter()
                .any(|(_, params)| params["url"] == json!(slow_url)),
            "second navigation to /slow must emit navigationStarted: {second_started:?}"
        );
    });
}

// https://w3c.github.io/webdriver-bidi/#event-browsingContext-navigationStarted
#[test]
fn bidi_a_stopped_navigation_clears_stale_navigation_reports() {
    let site_a = TestServer::start(
        vec![
            ("/", ok("text/html", b"<!doctype html><p>start</p>")),
            ("/slow", ok("text/html", b"<!doctype html><p>slow</p>")),
        ],
        Some("/slow"),
    );
    let site_b = TestServer::start(
        vec![("/bridge", ok("text/html", b"<!doctype html><p>bridge</p>"))],
        None,
    );
    let origin_a = format!("http://localhost:{}", site_a.address().port());
    let origin_b = format!("http://127.0.0.1:{}", site_b.address().port());
    let slow_url = format!("{origin_a}/slow");
    let bridge_url = format!("{origin_b}/bridge");
    let (addr, _fixture) = start(Vec::new());
    bidi_runtime().block_on(async {
        let mut bidi = Bidi::connect(&addr).await;
        let main = bidi.context().await;
        bidi.navigate(&main, &format!("{origin_a}/")).await;
        bidi.subscribe(&["browsingContext.navigationStarted"]).await;

        bidi.ok(
            "script.evaluate",
            json!({
                "expression": "location.href = '/slow'",
                "target": {"context": main},
                "awaitPromise": false,
            }),
        )
        .await;
        site_a.wait("/slow");
        let first_started = bidi
            .expect_events(
                &["browsingContext.navigationStarted"],
                1,
                Duration::from_millis(500),
            )
            .await;
        assert!(
            first_started
                .iter()
                .any(|(_, params)| params["url"] == json!(slow_url)),
            "first navigation to /slow must emit navigationStarted: {first_started:?}"
        );

        bidi.ok(
            "script.evaluate",
            json!({
                "expression": "window.stop()",
                "target": {"context": main},
                "awaitPromise": false,
            }),
        )
        .await;
        bidi.navigate(&main, &bridge_url).await;
        site_a.release();

        let _ = bidi
            .events(
                &["browsingContext.navigationStarted"],
                Duration::from_millis(100),
            )
            .await;

        bidi.ok(
            "script.evaluate",
            json!({
                "expression": format!("location.href = {slow_url:?}"),
                "target": {"context": main},
                "awaitPromise": false,
            }),
        )
        .await;
        site_a.wait_count("/slow", 2);
        let second_started = bidi
            .expect_events(
                &["browsingContext.navigationStarted"],
                1,
                Duration::from_millis(500),
            )
            .await;
        assert!(
            second_started
                .iter()
                .any(|(_, params)| params["url"] == json!(slow_url)),
            "second navigation to /slow after window.stop() must emit navigationStarted: {second_started:?}"
        );
    });
}

// https://html.spec.whatwg.org/multipage/document-lifecycle.html#navigate-ua-inline
#[test]
fn bidi_a_network_error_fails_the_navigate_command_and_commits_an_error_page() {
    let (addr, _fixture) = start(Vec::new());
    bidi_runtime().block_on(async {
        let mut bidi = Bidi::connect(&addr).await;
        let main = bidi.context().await;
        bidi.subscribe(&[
            "browsingContext.navigationFailed",
            "browsingContext.navigationCommitted",
            "browsingContext.load",
        ])
        .await;
        let request = json!({"context": main, "url": "http://127.0.0.1:1/", "wait": "none"});
        let reply = tokio::time::timeout(
            Duration::from_secs(10),
            bidi.call("browsingContext.navigate", request),
        )
        .await
        .expect("a failed navigation must end the command");
        assert_eq!(reply["type"], json!("error"), "{reply}");
        assert_eq!(reply["error"], json!("unknown error"), "{reply}");
        let ended = bidi
            .expect_events(
                &[
                    "browsingContext.navigationFailed",
                    "browsingContext.navigationCommitted",
                    "browsingContext.load",
                ],
                3,
                Duration::from_secs(1),
            )
            .await;
        let methods: Vec<&str> = ended.iter().map(|(method, _)| method.as_str()).collect();
        assert_eq!(
            methods,
            [
                "browsingContext.navigationFailed",
                "browsingContext.navigationCommitted",
                "browsingContext.load",
            ],
            "{ended:?}"
        );
        assert_eq!(ended[0].1["url"], json!("http://127.0.0.1:1/"), "{ended:?}");
        let navigation = ended[0].1["navigation"].clone();
        assert_eq!(ended[1].1["navigation"], navigation, "{ended:?}");
        assert_eq!(ended[1].1["url"], json!("about:blank"), "{ended:?}");
        assert_eq!(ended[2].1["navigation"], navigation, "{ended:?}");
        let tree = bidi.ok("browsingContext.getTree", json!({})).await;
        assert_eq!(tree["contexts"][0]["url"], json!("about:blank"), "{tree}");
        let title = bidi
            .ok(
                "script.evaluate",
                json!({
                    "expression": "document.title",
                    "target": {"context": main},
                    "awaitPromise": false,
                    "resultOwnership": "none",
                }),
            )
            .await;
        assert_eq!(
            title["result"]["value"],
            json!("This page could not be loaded"),
            "{title}"
        );
    });
}

// https://w3c.github.io/webdriver-bidi/#type-network-request-data
#[test]
fn bidi_script_requests_name_their_initiator_and_destination() {
    let server = TestServer::start(
        vec![
            (
                "/",
                ok("text/html", b"<!doctype html><title>initiator</title>"),
            ),
            ("/fetch.json", ok("application/json", b"{}")),
            ("/xhr.json", ok("application/json", b"{}")),
        ],
        None,
    );
    let origin = format!("http://{}", server.address());
    let (addr, _fixture) = start(Vec::new());
    bidi_runtime().block_on(async {
        let mut bidi = Bidi::connect(&addr).await;
        let main = bidi.context().await;
        bidi.subscribe(&["network.beforeRequestSent"]).await;
        bidi.navigate(&main, &format!("{origin}/")).await;
        bidi.ok(
            "script.evaluate",
            json!({
                "expression": "Promise.all([fetch('/fetch.json').then(r => r.text()), \
                 new Promise(resolve => { const x = new XMLHttpRequest(); \
                 x.open('GET', '/xhr.json'); x.onloadend = () => resolve(x.status); \
                 x.send(); })]).then(() => 'done')",
                "target": {"context": main},
                "awaitPromise": true,
                "resultOwnership": "none",
            }),
        )
        .await;
        let events = bidi
            .events(&["network.beforeRequestSent"], Duration::from_secs(1))
            .await;
        for (path, initiator) in [("/fetch.json", "fetch"), ("/xhr.json", "xmlhttprequest")] {
            let request = events
                .iter()
                .find(|(_, params)| {
                    params["request"]["url"]
                        .as_str()
                        .is_some_and(|url| url.ends_with(path))
                })
                .unwrap_or_else(|| panic!("the {path} request is reported: {events:?}"));
            assert_eq!(
                request.1["request"]["initiatorType"],
                json!(initiator),
                "{path}: {}",
                request.1
            );
            assert_eq!(
                request.1["request"]["destination"],
                json!("empty"),
                "{path}: a script request has the empty fetch destination: {}",
                request.1
            );
        }
    });
}

// https://w3c.github.io/webdriver-bidi/#command-network-getData
#[test]
fn bidi_request_bodies_are_recorded_for_get_data() {
    let server = TestServer::start(
        vec![
            ("/", ok("text/html", b"<!doctype html><title>body</title>")),
            ("/upload", ok("text/plain", b"ok")),
        ],
        None,
    );
    let origin = format!("http://{}", server.address());
    let (addr, _fixture) = start(Vec::new());
    bidi_runtime().block_on(async {
        let mut bidi = Bidi::connect(&addr).await;
        let main = bidi.context().await;
        bidi.subscribe(&["network.beforeRequestSent"]).await;
        let collector = bidi
            .ok(
                "network.addDataCollector",
                json!({
                    "dataTypes": ["request"],
                    "maxEncodedDataSize": 1024,
                }),
            )
            .await["collector"]
            .clone();
        bidi.navigate(&main, &format!("{origin}/")).await;
        bidi.ok(
            "script.evaluate",
            json!({
                "expression": "fetch('/upload', {method: 'POST', body: 'hello=world'}).then(r => r.text())",
                "target": {"context": main},
                "awaitPromise": true,
                "resultOwnership": "none",
            }),
        )
        .await;
        let events = bidi
            .events(&["network.beforeRequestSent"], Duration::from_secs(1))
            .await;
        let document = events
            .iter()
            .find(|(_, params)| params["request"]["url"] == json!(format!("{origin}/")))
            .expect("the navigation request is reported");
        assert_eq!(
            document.1["request"]["bodySize"],
            json!(null),
            "a navigation without a body reports no body size: {}",
            document.1
        );
        let upload = events
            .iter()
            .find(|(_, params)| params["request"]["url"] == json!(format!("{origin}/upload")))
            .expect("the upload request is reported");
        assert_eq!(
            upload.1["request"]["bodySize"],
            json!(11),
            "the request reports the length of its body: {}",
            upload.1
        );
        let request = upload.1["request"]["request"]
            .as_str()
            .expect("the request id is a string")
            .to_owned();
        let data = bidi
            .ok(
                "network.getData",
                json!({
                    "dataType": "request",
                    "collector": collector,
                    "request": request,
                }),
            )
            .await;
        assert_eq!(
            data["bytes"],
            json!({"type": "string", "value": "hello=world"}),
            "getData returns the request body"
        );
    });
}

// https://w3c.github.io/webdriver-bidi/#event-network-beforeRequestSent
#[test]
fn bidi_request_events_carry_the_final_request_headers() {
    let server = TestServer::start(
        vec![
            (
                "/",
                ok("text/html", b"<!doctype html><title>headers</title>"),
            ),
            ("/data.json", ok("application/json", b"{\"ok\":true}")),
        ],
        None,
    );
    let origin = format!("http://{}", server.address());
    let (addr, _fixture) = start(Vec::new());
    bidi_runtime().block_on(async {
        let mut bidi = Bidi::connect(&addr).await;
        let main = bidi.context().await;
        bidi.subscribe(&["network.beforeRequestSent"]).await;
        bidi.navigate(&main, &format!("{origin}/")).await;
        bidi.ok(
            "script.evaluate",
            json!({
                "expression": "document.cookie = 'sid=1'; fetch('/data.json').then(r => r.text())",
                "target": {"context": main},
                "awaitPromise": true,
                "resultOwnership": "none",
            }),
        )
        .await;
        let events = bidi
            .events(&["network.beforeRequestSent"], Duration::from_secs(1))
            .await;
        let document = events
            .iter()
            .find(|(_, params)| params["request"]["url"] == json!(format!("{origin}/")))
            .expect("the navigation request is reported");
        let fetch = events
            .iter()
            .find(|(_, params)| params["request"]["url"] == json!(format!("{origin}/data.json")))
            .expect("the script request is reported");
        for (what, params) in [("navigation", &document.1), ("fetch", &fetch.1)] {
            assert!(
                header(params, "user-agent").is_some_and(|value| value.contains("tinybrowser")),
                "the {what} carries the user agent it sends: {params}"
            );
            assert!(
                header(params, "accept").is_some(),
                "the {what} carries an accept header: {params}"
            );
            assert!(
                header(params, "accept-language").is_some(),
                "the {what} carries an accept-language header: {params}"
            );
            assert!(
                params["request"]["headersSize"].as_i64().unwrap_or(0) > 0,
                "the {what} reports the header size: {params}"
            );
        }
        assert_eq!(
            header(&document.1, "sec-fetch-dest").as_deref(),
            Some("document"),
            "{}",
            document.1
        );
        assert_eq!(
            header(&fetch.1, "cookie").as_deref(),
            Some("sid=1"),
            "the fetch carries the cookie the page set: {}",
            fetch.1
        );
    });
}

fn header(params: &Value, name: &str) -> Option<String> {
    params["request"]["headers"]
        .as_array()?
        .iter()
        .find(|entry| {
            entry["name"]
                .as_str()
                .is_some_and(|header| header.eq_ignore_ascii_case(name))
        })
        .and_then(|entry| entry["value"]["value"].as_str())
        .map(str::to_owned)
}

pub(crate) struct Bidi {
    socket: BidiSocket,
    next_id: u64,
    received: Vec<(String, Value)>,
    replies: Vec<Value>,
}

impl Bidi {
    pub(crate) async fn connect(addr: &str) -> Self {
        let created = request(
            addr,
            "POST",
            "/session",
            Some(r#"{"capabilities":{"alwaysMatch":{"webSocketUrl":true}}}"#),
        );
        let url = created["value"]["capabilities"]["webSocketUrl"]
            .as_str()
            .expect("webSocketUrl capability");
        Self::open(url).await
    }

    // https://w3c.github.io/webdriver-bidi/#establishing
    async fn connect_without_http_session(addr: &str) -> Self {
        let mut bidi = Self::open(&format!("ws://{addr}/session")).await;
        bidi.ok("session.new", json!({"capabilities": {}})).await;
        bidi
    }

    async fn open(url: &str) -> Self {
        let (socket, _response) = tokio_tungstenite::connect_async(url)
            .await
            .expect("bidi websocket");
        Self {
            socket,
            next_id: 1,
            received: Vec::new(),
            replies: Vec::new(),
        }
    }

    async fn call(&mut self, method: &str, params: Value) -> Value {
        let id = self.send(method, params).await;
        self.reply(id).await
    }

    async fn send(&mut self, method: &str, params: Value) -> u64 {
        use futures_util::SinkExt as _;
        let id = self.next_id;
        self.next_id += 1;
        let payload = json!({"id": id, "method": method, "params": params}).to_string();
        self.socket
            .send(tokio_tungstenite::tungstenite::Message::text(payload))
            .await
            .expect("send");
        id
    }

    async fn reply(&mut self, id: u64) -> Value {
        use futures_util::StreamExt as _;
        if let Some(index) = self
            .replies
            .iter()
            .position(|reply| reply["id"] == json!(id))
        {
            return self.replies.remove(index);
        }
        loop {
            let message = self.socket.next().await.expect("reply").expect("frame");
            let tokio_tungstenite::tungstenite::Message::Text(text) = message else {
                continue;
            };
            let reply: Value = serde_json::from_str(&text).expect("bidi reply json");
            if reply["id"] == json!(id) {
                return reply;
            }
            if let Some(method) = reply["method"].as_str() {
                self.received
                    .push((method.to_owned(), reply["params"].clone()));
            } else if reply.get("id").is_some() {
                self.replies.push(reply);
            }
        }
    }

    pub(crate) async fn ok(&mut self, method: &str, params: Value) -> Value {
        let reply = self.call(method, params).await;
        assert!(reply.get("error").is_none(), "{method}: {reply}");
        reply["result"].clone()
    }

    pub(crate) async fn context(&mut self) -> String {
        let tree = self.ok("browsingContext.getTree", json!({})).await;
        tree["contexts"][0]["context"]
            .as_str()
            .expect("main context")
            .to_owned()
    }

    pub(crate) async fn subscribe(&mut self, methods: &[&str]) {
        self.ok("session.subscribe", json!({"events": methods}))
            .await;
    }

    async fn user_context(&mut self) -> String {
        self.ok("browser.createUserContext", json!({})).await["userContext"]
            .as_str()
            .expect("user context")
            .to_owned()
    }

    pub(crate) async fn navigate(&mut self, context: &str, url: &str) {
        self.ok(
            "browsingContext.navigate",
            json!({"context": context, "url": url, "wait": "complete"}),
        )
        .await;
    }

    pub(crate) async fn events(
        &mut self,
        methods: &[&str],
        quiet: Duration,
    ) -> Vec<(String, Value)> {
        self.expect_events(methods, 0, quiet).await
    }

    pub(crate) async fn expect_events(
        &mut self,
        methods: &[&str],
        count: usize,
        quiet: Duration,
    ) -> Vec<(String, Value)> {
        use futures_util::StreamExt as _;
        let mut events: Vec<(String, Value)> = std::mem::take(&mut self.received)
            .into_iter()
            .filter(|(method, _)| methods.contains(&method.as_str()))
            .collect();
        loop {
            let limit = if events.len() < count {
                Duration::from_secs(30)
            } else {
                quiet
            };
            match tokio::time::timeout(limit, self.socket.next()).await {
                Ok(Some(Ok(tokio_tungstenite::tungstenite::Message::Text(text)))) => {
                    let value: Value = serde_json::from_str(&text).expect("bidi message json");
                    let Some(method) = value["method"].as_str() else {
                        continue;
                    };
                    if methods.contains(&method) {
                        events.push((method.to_owned(), value["params"].clone()));
                    }
                }
                Ok(Some(Ok(_))) => {}
                Ok(Some(Err(error))) => panic!("bidi socket failed: {error}"),
                Ok(None) | Err(_) => break,
            }
        }
        events
    }

    pub(crate) async fn event(&mut self, method: &str) -> Value {
        use futures_util::StreamExt as _;
        if let Some(index) = self.received.iter().position(|(name, _)| name == method) {
            return self.received.remove(index).1;
        }
        let next = async {
            loop {
                let message = self
                    .socket
                    .next()
                    .await
                    .expect("open socket")
                    .expect("read");
                let tokio_tungstenite::tungstenite::Message::Text(text) = message else {
                    continue;
                };
                let mut value: Value = serde_json::from_str(&text).expect("bidi message json");
                let Some(name) = value["method"].as_str().map(str::to_owned) else {
                    continue;
                };
                let params = value["params"].take();
                if name == method {
                    return params;
                }
                self.received.push((name, params));
            }
        };
        tokio::time::timeout(Duration::from_secs(10), next)
            .await
            .unwrap_or_else(|_| panic!("no {method} event"))
    }

    async fn child_context(&mut self, root: &str) -> String {
        test_support::wait_until_async(
            "the iframe to appear",
            Duration::from_secs(10),
            async || {
                let tree = self
                    .ok(
                        "browsingContext.getTree",
                        json!({"root": root, "maxDepth": 1}),
                    )
                    .await;
                tree["contexts"][0]["children"]
                    .as_array()
                    .and_then(|children| children.first())
                    .and_then(|child| child["context"].as_str())
                    .map(str::to_owned)
            },
        )
        .await
    }

    async fn second_top_level_context(&mut self, root: &str) -> String {
        test_support::wait_until_async("the popup to appear", Duration::from_secs(10), async || {
            let tree = self.ok("browsingContext.getTree", json!({})).await;
            tree["contexts"]
                .as_array()
                .and_then(|contexts| {
                    contexts
                        .iter()
                        .filter_map(|info| info["context"].as_str())
                        .find(|context| *context != root)
                })
                .map(str::to_owned)
        })
        .await
    }

    async fn wait_for_value(&mut self, context: &str, expression: &str, expected: &str) {
        test_support::wait_until_async(
            &format!("{context}: {expression} to become {expected}"),
            Duration::from_secs(10),
            async || {
                let value = self
                    .ok(
                        "script.evaluate",
                        json!({
                            "expression": expression,
                            "target": {"context": context},
                            "awaitPromise": false,
                            "resultOwnership": "none",
                        }),
                    )
                    .await["result"]["value"]
                    .clone();
                (value == json!(expected)).then_some(())
            },
        )
        .await;
    }

    async fn open_tab(&mut self, user_context: &str, url: &str) -> String {
        let created = self
            .ok(
                "browsingContext.create",
                json!({"type": "tab", "userContext": user_context}),
            )
            .await;
        let context = created["context"].as_str().expect("context").to_owned();
        self.navigate(&context, url).await;
        context
    }

    async fn emulate(&mut self, command: &str, field: &str, value: Value, scope: &str, id: &str) {
        let mut params = serde_json::Map::new();
        params.insert(field.to_owned(), value);
        params.insert(scope.to_owned(), json!([id]));
        self.ok(&format!("emulation.{command}"), Value::Object(params))
            .await;
    }

    async fn time_zone(&mut self, value: Value, scope: &str, id: &str) {
        self.emulate("setTimezoneOverride", "timezone", value, scope, id)
            .await;
    }

    async fn user_agent(&mut self, value: Value, scope: &str, id: &str) {
        self.emulate("setUserAgentOverride", "userAgent", value, scope, id)
            .await;
    }

    async fn evaluate(&mut self, context: &str, expression: &str) -> String {
        let evaluated = self
            .ok(
                "script.evaluate",
                json!({
                    "expression": expression,
                    "target": {"context": context},
                    "awaitPromise": false,
                    "resultOwnership": "none",
                }),
            )
            .await;
        evaluated["result"]["value"]
            .as_str()
            .expect("evaluated string")
            .to_owned()
    }

    async fn emulation_probe(&mut self, context: &str) -> String {
        let evaluated = self
            .ok(
                "script.evaluate",
                json!({
                    "expression": "new Date(Date.UTC(2024, 0, 1)).getTimezoneOffset() + ' ' + Intl.DateTimeFormat().resolvedOptions().timeZone + ' ' + navigator.userAgent",
                    "target": {"context": context},
                    "awaitPromise": false,
                    "resultOwnership": "none",
                }),
            )
            .await;
        evaluated["result"]["value"]
            .as_str()
            .expect("probe value")
            .to_owned()
    }
}

// https://w3c.github.io/webdriver-bidi/#type-script-RealmType — an extension service worker is a service-worker realm, and script.evaluate reaches the worker global
#[test]
fn bidi_lists_and_evaluates_in_an_extension_service_worker_realm() {
    let fixture = Fixture::new("tinybrowser-bidi-service-worker");
    let root = fixture.data().join("worker-extension");
    std::fs::create_dir_all(&root).expect("extension dir");
    std::fs::write(
        root.join("manifest.json"),
        br#"{"manifest_version": 3, "name": "Worker Extension", "version": "1.0",
            "permissions": ["storage"],
            "background": {"service_worker": "worker.js"}}"#,
    )
    .expect("manifest");
    std::fs::write(
        root.join("worker.js"),
        br"chrome.runtime.onInstalled.addListener(() => {
  chrome.storage.local.set({installed: 1});
});",
    )
    .expect("worker");
    let (addr, _fixture) = start_in(
        fixture,
        vec![
            "--extension".to_owned(),
            root.to_str().expect("utf8 path").to_owned(),
            "--extension-grant-declared".to_owned(),
        ],
    );
    bidi_runtime().block_on(async {
        let mut bidi = Bidi::connect(&addr).await;
        let realm = test_support::wait_until_async(
            "the extension service worker realm",
            Duration::from_secs(10),
            async || {
                let realms = bidi
                    .ok("script.getRealms", json!({"type": "service-worker"}))
                    .await;
                let realm = realms["realms"]
                    .as_array()
                    .and_then(|realms| realms.first())
                    .and_then(|info| info["realm"].as_str());
                realm.map(|realm| {
                    assert_eq!(
                        realms["realms"][0]["type"],
                        json!("service-worker"),
                        "{realms}"
                    );
                    realm.to_owned()
                })
            },
        )
        .await;
        let evaluated = bidi
            .ok(
                "script.evaluate",
                json!({
                    "expression": "[typeof chrome.runtime.getURL, chrome.runtime.id !== undefined, typeof importScripts].join(':')",
                    "target": {"realm": realm},
                    "awaitPromise": false,
                    "resultOwnership": "none",
                }),
            )
            .await;
        assert_eq!(
            evaluated["result"]["value"],
            json!("function:true:function"),
            "{evaluated}"
        );
        let awaited = bidi
            .ok(
                "script.evaluate",
                json!({
                    "expression": "new Promise(resolve => setTimeout(() => chrome.storage.local.set({awaited: 42}).then(() => chrome.storage.local.get('awaited')).then(value => resolve(value.awaited)), 1000))",
                    "target": {"realm": realm},
                    "awaitPromise": true,
                    "resultOwnership": "none",
                }),
            )
            .await;
        assert_eq!(awaited["result"], json!({"type": "number", "value": 42}), "{awaited}");
    });
}

// https://w3c.github.io/webdriver-bidi/#await-a-promise
#[test]
fn bidi_an_awaited_promise_keeps_its_value_when_the_page_reloads_around_it() {
    let (addr, _fixture) = start(Vec::new());
    bidi_runtime().block_on(async {
        let mut bidi = Bidi::connect(&addr).await;
        let context = bidi.context().await;
        bidi.navigate(&context, "data:text/html,<p>reloads</p>")
            .await;
        bidi.subscribe(&["browsingContext.load"]).await;
        let target = json!({"context": context});
        let reloaded = async |bidi: &mut Bidi| {
            bidi.expect_events(&["browsingContext.load"], 1, Duration::from_millis(100))
                .await;
        };
        for _ in 0..5 {
            let evaluated = bidi
                .ok(
                    "script.evaluate",
                    json!({
                        "expression": "Promise.resolve((location.reload(), 1)).then(v => JSON.stringify(v))",
                        "target": target,
                        "awaitPromise": true,
                    }),
                )
                .await;
            assert_eq!(evaluated["result"]["value"], json!("1"), "{evaluated}");
            reloaded(&mut bidi).await;
            let called = bidi
                .ok(
                    "script.callFunction",
                    json!({
                        "functionDeclaration": "() => new Promise(resolve => setTimeout(() => { resolve(2); location.reload(); }, 10))",
                        "target": target,
                        "awaitPromise": true,
                    }),
                )
                .await;
            assert_eq!(called["result"]["value"], json!(2), "{called}");
            reloaded(&mut bidi).await;
        }
        let same_turn = bidi
            .ok(
                "script.evaluate",
                json!({
                    "expression": "Promise.resolve((location.hash = 'here', 4))",
                    "target": target,
                    "awaitPromise": true,
                }),
            )
            .await;
        assert_eq!(same_turn["result"]["value"], json!(4), "{same_turn}");
        let fragment = bidi
            .ok(
                "script.evaluate",
                json!({
                    "expression": "new Promise(resolve => { location.hash = 'there'; setTimeout(() => resolve(3), 50); })",
                    "target": target,
                    "awaitPromise": true,
                }),
            )
            .await;
        assert_eq!(fragment["result"]["value"], json!(3), "{fragment}");
        let abandoned = bidi
            .call(
                "script.evaluate",
                json!({
                    "expression": "(location.reload(), new Promise(() => {}))",
                    "target": target,
                    "awaitPromise": true,
                }),
            )
            .await;
        assert_eq!(abandoned["error"], json!("unknown error"), "{abandoned}");
        assert!(
            abandoned["message"]
                .as_str()
                .is_some_and(|message| message.contains("was destroyed before")),
            "{abandoned}"
        );
    });
}

// https://w3c.github.io/webdriver-bidi/#serialize-as-a-remote-value
// https://w3c.github.io/webdriver-bidi/#command-script-evaluate
#[test]
fn bidi_script_results_ignore_page_patched_globals() {
    let page = "data:text/html,<p>patched</p><script>\
        JSON.stringify=()=>'\"x\"';\
        Array.prototype.map=function(){return ['polluted']};\
        Array.prototype.push=function(){return 0};\
        Array.from=()=>['polluted'];\
        Object.keys=()=>[];\
        Object.create=()=>({});\
        Object.prototype.toJSON=function(){return 'x'};\
        Promise.prototype.then=function(){};\
        </script>";
    let (addr, _fixture) = start(Vec::new());
    bidi_runtime().block_on(async {
        let mut bidi = Bidi::connect(&addr).await;
        let context = bidi.context().await;
        bidi.navigate(&context, page).await;
        let target = json!({"context": context});
        let evaluate = |expression: &str, await_promise: bool| {
            json!({"expression": expression, "target": target, "awaitPromise": await_promise})
        };

        let array = bidi.ok("script.evaluate", evaluate("[1, 2]", false)).await;
        assert_eq!(
            array["result"],
            json!({"type": "array", "value": [
                {"type": "number", "value": 1},
                {"type": "number", "value": 2},
            ]}),
            "{array}"
        );
        let object = bidi.ok("script.evaluate", evaluate("({a: 1})", false)).await;
        assert_eq!(
            object["result"],
            json!({"type": "object", "value": [["a", {"type": "number", "value": 1}]]}),
            "{object}"
        );
        let map = bidi
            .ok("script.evaluate", evaluate("new Map([['k', [3]]])", false))
            .await;
        assert_eq!(
            map["result"],
            json!({"type": "map", "value": [
                ["k", {"type": "array", "value": [{"type": "number", "value": 3}]}],
            ]}),
            "{map}"
        );
        let awaited = bidi
            .ok(
                "script.evaluate",
                evaluate("new Promise(resolve => resolve(5))", true),
            )
            .await;
        assert_eq!(
            awaited["result"],
            json!({"type": "number", "value": 5}),
            "{awaited}"
        );
        let called = bidi
            .ok(
                "script.callFunction",
                json!({
                    "functionDeclaration": "(items, extra) => items.length + extra.b",
                    "arguments": [
                        {"type": "array", "value": [{"type": "number", "value": 1}]},
                        {"type": "object", "value": [["b", {"type": "number", "value": 1}]]},
                    ],
                    "target": target,
                    "awaitPromise": false,
                }),
            )
            .await;
        assert_eq!(
            called["result"],
            json!({"type": "number", "value": 2}),
            "{called}"
        );
    });
}

// https://w3c.github.io/webdriver-bidi/#get-or-create-a-node-reference
// https://w3c.github.io/webdriver-bidi/#get-a-node
#[test]
fn bidi_shared_id_from_one_realm_resolves_in_another_when_page_scripts_patch_globals() {
    let page = "data:text/html,<p id='target'>cross realm</p><script>\
        Math.random=()=>0;\
        Number=()=>NaN;\
        RegExp.prototype.test=()=>false;\
        String.prototype.slice=()=>'';\
        String.prototype.lastIndexOf=()=>-1;\
        WeakMap.prototype.get=()=>undefined;\
        WeakMap.prototype.set=()=>undefined;\
        </script>";
    let (addr, _fixture) = start(Vec::new());
    bidi_runtime().block_on(async {
        let mut bidi = Bidi::connect(&addr).await;
        let context = bidi.context().await;
        bidi.navigate(&context, page).await;

        let found = bidi
            .ok(
                "script.evaluate",
                json!({
                    "expression": "document.getElementById('target')",
                    "target": {"context": context},
                    "awaitPromise": false,
                }),
            )
            .await;
        assert_eq!(found["result"]["type"], json!("node"), "{found}");
        let shared_id = found["result"]["sharedId"]
            .as_str()
            .expect("sharedId")
            .to_owned();

        let called = bidi
            .ok(
                "script.callFunction",
                json!({
                    "functionDeclaration": "(node) => node.textContent",
                    "arguments": [{"type": "node", "sharedId": shared_id}],
                    "target": {"context": context, "sandbox": "check"},
                    "awaitPromise": false,
                }),
            )
            .await;
        assert_eq!(
            called["result"],
            json!({"type": "string", "value": "cross realm"}),
            "{called}"
        );
    });
}

// https://w3c.github.io/webdriver/#dfn-get-coordinates-relative-to-an-origin
// https://w3c.github.io/webdriver/#dfn-computing-the-tick-duration
#[test]
fn bidi_perform_actions_clicks_an_element_origin_and_restarts_the_click_chain() {
    let page = "data:text/html,<div id='t' style='position:fixed;left:40px;top:30px;width:20px;height:20px'></div><script>\
        window.__log = [];\
        for (const type of ['mousedown', 'mouseup', 'click']) {\
          document.addEventListener(type, event => {\
            window.__log.push(type + ':' + event.clientX + ',' + event.clientY + ':' + event.detail);\
          }, true);\
        }\
        </script>";
    let (addr, _fixture) = start(Vec::new());
    bidi_runtime().block_on(async {
        let mut bidi = Bidi::connect(&addr).await;
        let context = bidi.context().await;
        bidi.navigate(&context, page).await;
        let found = bidi
            .ok(
                "script.evaluate",
                json!({
                    "expression": "document.getElementById('t')",
                    "target": {"context": context},
                    "awaitPromise": false,
                }),
            )
            .await;
        let shared_id = found["result"]["sharedId"]
            .as_str()
            .expect("sharedId")
            .to_owned();
        let actions = json!({
            "context": context,
            "actions": [{
                "type": "pointer",
                "id": "mouse",
                "parameters": {"pointerType": "mouse"},
                "actions": [
                    {
                        "type": "pointerMove",
                        "origin": {"type": "element", "element": {"sharedId": shared_id}},
                        "x": 0,
                        "y": 0,
                    },
                    {"type": "pointerDown", "button": 0},
                    {"type": "pointerUp", "button": 0},
                ],
            }],
        });
        bidi.ok("input.performActions", actions.clone()).await;
        bidi.ok("input.performActions", actions).await;
        let log = bidi
            .ok(
                "script.evaluate",
                json!({
                    "expression": "window.__log.join('|')",
                    "target": {"context": context},
                    "awaitPromise": false,
                }),
            )
            .await;
        assert_eq!(
            log["result"]["value"],
            json!(concat!(
                "mousedown:50,40:1|mouseup:50,40:1|click:50,40:1|",
                "mousedown:50,40:1|mouseup:50,40:1|click:50,40:1",
            )),
            "{log}"
        );
    });
}

// https://w3c.github.io/webdriver-bidi/#command-input-performActions
#[test]
fn bidi_perform_actions_steps_a_timed_pointer_move_across_ticks() {
    let page = "data:text/html,<script>\
        window.__moves = [];\
        document.addEventListener('mousemove', event => {\
          window.__moves.push({ x: event.clientX, t: performance.now() });\
        }, true);\
        </script>";
    let (addr, _fixture) = start(Vec::new());
    bidi_runtime().block_on(async {
        let mut bidi = Bidi::connect(&addr).await;
        let context = bidi.context().await;
        bidi.navigate(&context, page).await;
        let start = std::time::Instant::now();
        bidi.ok(
            "input.performActions",
            json!({
                "context": context,
                "actions": [{
                    "type": "pointer",
                    "id": "mouse",
                    "parameters": {"pointerType": "mouse"},
                    "actions": [
                        {"type": "pointerMove", "x": 10, "y": 20},
                        {"type": "pointerDown", "button": 0},
                        {"type": "pointerMove", "x": 110, "y": 20, "duration": 300},
                        {"type": "pointerUp", "button": 0},
                    ],
                }],
            }),
        )
        .await;
        let elapsed = start.elapsed();
        assert!(
            elapsed >= std::time::Duration::from_millis(300),
            "timed pointerMove finished early in {elapsed:?}"
        );
        let result = bidi
            .ok(
                "script.evaluate",
                json!({
                    "expression": "JSON.stringify(window.__moves)",
                    "target": {"context": context},
                    "awaitPromise": false,
                }),
            )
            .await;
        let raw = result["result"]["value"].as_str().expect("moves json");
        let moves: Vec<serde_json::Value> = serde_json::from_str(raw).expect("moves array");
        assert!(
            moves.len() > 2,
            "expected multiple mousemove steps across 300ms, got {moves:?}"
        );
        let xs: Vec<f64> = moves.iter().map(|m| m["x"].as_f64().expect("x")).collect();
        for pair in xs.windows(2) {
            assert!(pair[1] >= pair[0], "mousemove x must be monotonic: {xs:?}");
        }
        assert_eq!(
            xs.last().copied(),
            Some(110.0),
            "last x must hit target: {xs:?}"
        );
        let ts: Vec<f64> = moves.iter().map(|m| m["t"].as_f64().expect("t")).collect();
        let span = ts.last().unwrap() - ts.first().unwrap();
        assert!(
            span >= 250.0,
            "expected mousemove timestamps to span ~300ms, got {span}ms: {ts:?}"
        );
    });
}

// https://w3c.github.io/webdriver-bidi/#command-input-releaseActions
#[test]
fn bidi_release_actions_emits_mouseup_for_a_held_pointer_button() {
    let page = "data:text/html,<script>\
        window.__log = [];\
        for (const type of ['mousedown', 'mouseup']) {\
          document.addEventListener(type, event => {\
            window.__log.push(type + ':' + event.clientX + ',' + event.clientY + ':' + event.button);\
          }, true);\
        }\
        </script>";
    let (addr, _fixture) = start(Vec::new());
    bidi_runtime().block_on(async {
        let mut bidi = Bidi::connect(&addr).await;
        let context = bidi.context().await;
        bidi.navigate(&context, page).await;
        bidi.ok(
            "input.performActions",
            json!({
                "context": context,
                "actions": [{
                    "type": "pointer",
                    "id": "mouse",
                    "parameters": {"pointerType": "mouse"},
                    "actions": [
                        {"type": "pointerMove", "x": 30, "y": 40},
                        {"type": "pointerDown", "button": 0},
                    ],
                }],
            }),
        )
        .await;
        bidi.ok("input.releaseActions", json!({ "context": context }))
            .await;
        let log = bidi
            .ok(
                "script.evaluate",
                json!({
                    "expression": "window.__log.join('|')",
                    "target": {"context": context},
                    "awaitPromise": false,
                }),
            )
            .await;
        assert_eq!(
            log["result"]["value"],
            json!("mousedown:30,40:0|mouseup:30,40:0"),
            "{log}"
        );
    });
}

// https://w3c.github.io/webdriver-bidi/#serialize-as-a-remote-value
// https://html.spec.whatwg.org/multipage/window-object.html#the-windowproxy-exotic-object
#[test]
fn bidi_an_iframe_window_proxy_serializes_as_a_window() {
    let page = b"<!doctype html><iframe id=f src=/child></iframe>";
    let child = b"<!doctype html><p>child</p>";
    let server = TestServer::start(
        vec![
            ("/", ok("text/html", page)),
            ("/child", ok("text/html", child)),
        ],
        None,
    );
    let origin = format!("http://{}", server.address());
    let (addr, _fixture) = start(Vec::new());
    bidi_runtime().block_on(async {
        let mut bidi = Bidi::connect(&addr).await;
        let context = bidi.context().await;
        bidi.navigate(&context, &format!("{origin}/")).await;
        let child_context = bidi.child_context(&context).await;
        let evaluated = bidi
            .ok(
                "script.evaluate",
                json!({
                    "expression": "document.getElementById('f').contentWindow",
                    "target": {"context": context},
                    "awaitPromise": false,
                }),
            )
            .await;
        assert_eq!(evaluated["result"]["type"], json!("window"), "{evaluated}");
        assert_eq!(
            evaluated["result"]["value"]["context"],
            json!(child_context),
            "{evaluated}"
        );
    });
    server.release();
}

// https://w3c.github.io/webdriver-bidi/#serialize-as-a-remote-value
// https://tc39.es/ecma262/#sec-isarray
#[test]
fn bidi_a_proxy_serializes_as_a_proxy_unless_it_wraps_an_array() {
    let (addr, _fixture) = start(Vec::new());
    bidi_runtime().block_on(async {
        let mut bidi = Bidi::connect(&addr).await;
        let context = bidi.context().await;
        bidi.navigate(&context, "data:text/html,<p>proxies</p>")
            .await;
        let evaluate = |expression: &str| {
            json!({
                "expression": expression,
                "target": {"context": context},
                "awaitPromise": false,
            })
        };

        let object = bidi
            .ok("script.evaluate", evaluate("new Proxy({}, {})"))
            .await;
        assert_eq!(object["result"], json!({"type": "proxy"}), "{object}");
        let array = bidi
            .ok("script.evaluate", evaluate("new Proxy([], {})"))
            .await;
        assert_eq!(
            array["result"],
            json!({"type": "array", "value": []}),
            "{array}"
        );
        let revoked = bidi
            .ok(
                "script.evaluate",
                evaluate(
                    "(() => { const r = Proxy.revocable({}, {}); r.revoke(); return r.proxy; })()",
                ),
            )
            .await;
        assert_eq!(revoked["result"], json!({"type": "proxy"}), "{revoked}");
    });
}

// https://w3c.github.io/webdriver-bidi/#set-internal-ids-if-needed
// https://dom.spec.whatwg.org/#concept-element-shadow-root
#[test]
fn bidi_a_repeated_node_keeps_one_internal_id_and_a_closed_shadow_root_serializes() {
    let page = "data:text/html,<div id=host></div><script>\
        Map=function(){};\
        Array.isArray=()=>false;\
        String=()=>'patched';\
        const root=document.getElementById('host').attachShadow({mode:'closed'});\
        root.innerHTML='<span>closed</span>';\
        </script>";
    let (addr, _fixture) = start(Vec::new());
    bidi_runtime().block_on(async {
        let mut bidi = Bidi::connect(&addr).await;
        let context = bidi.context().await;
        bidi.navigate(&context, page).await;

        let repeated = bidi
            .ok(
                "script.evaluate",
                json!({
                    "expression": "({a: document.body, b: {c: document.body}})",
                    "target": {"context": context},
                    "awaitPromise": false,
                }),
            )
            .await;
        let first = &repeated["result"]["value"][0][1];
        let second = &repeated["result"]["value"][1][1]["value"][0][1];
        assert_eq!(first["type"], json!("node"), "{repeated}");
        assert_eq!(second["type"], json!("node"), "{repeated}");
        assert_eq!(first["sharedId"], second["sharedId"], "{repeated}");
        assert!(first["internalId"].is_string(), "{repeated}");
        assert_eq!(first["internalId"], second["internalId"], "{repeated}");

        let element = bidi
            .ok(
                "script.evaluate",
                json!({
                    "expression": "document.getElementById('host')",
                    "target": {"context": context},
                    "awaitPromise": false,
                    "serializationOptions": {"maxDomDepth": null, "includeShadowTree": "all"},
                }),
            )
            .await;
        let shadow = &element["result"]["value"]["shadowRoot"];
        assert_eq!(shadow["type"], json!("node"), "{element}");
        assert_eq!(shadow["value"]["mode"], json!("closed"), "{element}");
        assert_eq!(
            shadow["value"]["children"][0]["value"]["localName"],
            json!("span"),
            "{element}"
        );
    });
}

// https://w3c.github.io/webdriver-bidi/#set-internal-ids-if-needed
#[test]
fn bidi_repeated_values_get_one_internal_id_each() {
    let (addr, _fixture) = start(Vec::new());
    bidi_runtime().block_on(async {
        let mut bidi = Bidi::connect(&addr).await;
        let context = bidi.context().await;
        bidi.navigate(&context, "data:text/html,<p>x</p>").await;

        let evaluated = bidi
            .ok(
                "script.evaluate",
                json!({
                    "expression": "(() => { const o = {}; return [document.body, document.body, document.body, document.head, document.head, o, o]; })()",
                    "target": {"context": context},
                    "awaitPromise": false,
                }),
            )
            .await;
        let items = evaluated["result"]["value"]
            .as_array()
            .expect("array result");
        assert_eq!(items.len(), 7, "{evaluated}");
        let id = |index: usize| {
            items[index]["internalId"]
                .as_str()
                .expect("internalId string")
        };
        let body_id = id(0);
        assert_eq!(id(1), body_id, "{evaluated}");
        assert_eq!(id(2), body_id, "{evaluated}");
        let head_id = id(3);
        assert_eq!(id(4), head_id, "{evaluated}");
        let obj_id = id(5);
        assert_eq!(id(6), obj_id, "{evaluated}");
        assert_ne!(body_id, head_id, "{evaluated}");
        assert_ne!(body_id, obj_id, "{evaluated}");
        assert_ne!(head_id, obj_id, "{evaluated}");
    });
}

// https://w3c.github.io/webdriver-bidi/#serialize-as-a-remote-value
// https://w3c.github.io/webdriver-bidi/#command-script-evaluate
#[test]
fn bidi_an_awaited_result_that_cannot_be_serialized_returns_an_exception() {
    let (addr, _fixture) = start(Vec::new());
    bidi_runtime().block_on(async {
        let mut bidi = Bidi::connect(&addr).await;
        let context = bidi.context().await;
        bidi.navigate(&context, "data:text/html,<p>throwing</p>")
            .await;
        let result = tokio::time::timeout(
            Duration::from_secs(5),
            bidi.ok(
                "script.evaluate",
                json!({
                    "expression": "new Promise(resolve => setTimeout(() => resolve({ get a() { throw new Error('get'); } }), 100))",
                    "target": {"context": context},
                    "awaitPromise": true,
                    "serializationOptions": {"maxObjectDepth": 1},
                }),
            ),
        )
        .await
        .expect("a result that cannot be serialized settles the call");
        assert_eq!(result["type"], json!("exception"), "{result}");
        assert_eq!(
            result["exceptionDetails"]["text"],
            json!("Error: get"),
            "{result}"
        );
    });
}

// https://w3c.github.io/webdriver-bidi/#command-script-evaluate
// https://w3c.github.io/webdriver-bidi/#event-script-realmDestroyed
#[test]
fn bidi_an_awaited_script_call_fails_when_its_document_is_replaced() {
    let (addr, _fixture) = start(Vec::new());
    bidi_runtime().block_on(async {
        let mut bidi = Bidi::connect(&addr).await;
        let context = bidi.context().await;
        bidi.navigate(&context, "data:text/html,<p>first</p>").await;
        let pending = bidi
            .send(
                "script.evaluate",
                json!({
                    "expression": "(window.armed = true, new Promise(() => {}))",
                    "target": {"context": context},
                    "awaitPromise": true,
                }),
            )
            .await;
        bidi.wait_for_value(&context, "String(window.armed)", "true")
            .await;
        bidi.navigate(&context, "data:text/html,<p>second</p>")
            .await;
        let reply = tokio::time::timeout(Duration::from_secs(5), bidi.reply(pending))
            .await
            .expect("the awaited call ends with its document");
        assert_eq!(reply["error"], json!("unknown error"), "{reply}");
    });
}

// https://w3c.github.io/webdriver-bidi/#command-script-evaluate
// https://w3c.github.io/webdriver-bidi/#event-script-realmDestroyed
#[test]
fn bidi_a_worker_awaiting_a_promise_settles_when_the_page_terminates_it() {
    let page = "data:text/html,<p>worker</p><script>\
        window.w = new Worker('data:text/javascript,' + encodeURIComponent(\
          'self.postMessage(1); self.answer = new Promise(() => {})'));\
        window.hit = false;\
        w.onmessage = () => { window.hit = true };\
        </script>";
    let (addr, _fixture) = start(Vec::new());
    bidi_runtime().block_on(async {
        let mut bidi = Bidi::connect(&addr).await;
        bidi.subscribe(&["script.realmDestroyed"]).await;
        let context = bidi.context().await;
        bidi.navigate(&context, page).await;
        let worker_info = test_support::wait_until_async(
            "the dedicated worker realm",
            Duration::from_secs(10),
            async || {
                let realms = bidi
                    .ok("script.getRealms", json!({"type": "dedicated-worker"}))
                    .await;
                realms["realms"]
                    .as_array()
                    .and_then(|realms| realms.first().cloned())
            },
        )
        .await;
        let worker = worker_info["realm"].as_str().expect("realm").to_owned();
        assert_eq!(
            worker_info["type"],
            json!("dedicated-worker"),
            "{worker_info}"
        );
        assert_eq!(
            worker_info["owners"].as_array().map(Vec::len),
            Some(1),
            "a dedicated worker is owned by the realm that created it: {worker_info}"
        );
        let in_context = bidi
            .ok("script.getRealms", json!({"context": context}))
            .await;
        assert!(
            in_context["realms"]
                .as_array()
                .is_some_and(|realms| realms.iter().any(|info| info["realm"] == json!(worker))),
            "the creating context lists its worker: {in_context}"
        );

        let pending = bidi
            .send(
                "script.evaluate",
                json!({
                    "expression": "self.answer",
                    "target": {"realm": worker},
                    "awaitPromise": true,
                    "resultOwnership": "none",
                }),
            )
            .await;
        bidi.wait_for_value(&context, "String(hit)", "true").await;
        bidi.ok(
            "script.evaluate",
            json!({
                "expression": "w.terminate()",
                "target": {"context": context},
                "awaitPromise": false,
            }),
        )
        .await;
        let reply = tokio::time::timeout(Duration::from_secs(5), bidi.reply(pending))
            .await
            .expect("terminating a worker ends its awaited call");
        assert_eq!(reply["error"], json!("unknown error"), "{reply}");
        let events = bidi
            .events(&["script.realmDestroyed"], Duration::from_millis(500))
            .await;
        assert!(
            events
                .iter()
                .any(|(_, params)| params["realm"] == json!(worker)),
            "the stopped worker's realm is destroyed: {events:?}"
        );
        let after = bidi
            .ok("script.getRealms", json!({"context": context}))
            .await;
        assert!(
            !after["realms"]
                .as_array()
                .is_some_and(|realms| realms.iter().any(|info| info["realm"] == json!(worker))),
            "a stopped worker leaves its creating context: {after}"
        );
    });
}

// https://w3c.github.io/webdriver-bidi/#command-emulation-setUserAgentOverride
// https://html.spec.whatwg.org/multipage/system-state.html#dom-navigator-useragent
#[test]
fn bidi_user_agent_override_reaches_the_loaded_document() {
    let server = TestServer::start(
        vec![("/", ok("text/html", b"<!doctype html><title>ua</title>"))],
        None,
    );
    let url = format!("http://{}/", server.address());
    let (addr, _fixture) = start(Vec::new());
    bidi_runtime().block_on(async {
        let mut bidi = Bidi::connect(&addr).await;
        let context = bidi.open_tab("default", &url).await;
        let default = bidi.evaluate(&context, "navigator.userAgent").await;
        assert_eq!(
            bidi.evaluate(&context, "navigator.appVersion").await,
            default
                .as_str()
                .strip_prefix("Mozilla/")
                .unwrap_or(default.as_str()),
        );

        bidi.user_agent(json!("context-agent/1.0"), "contexts", &context)
            .await;
        assert_eq!(
            bidi.evaluate(&context, "navigator.userAgent").await,
            "context-agent/1.0",
            "the loaded document reads a context override without a reload"
        );
        assert_eq!(
            bidi.evaluate(&context, "navigator.appVersion").await,
            "context-agent/1.0"
        );

        bidi.user_agent(json!(null), "contexts", &context).await;
        assert_eq!(
            bidi.evaluate(&context, "navigator.userAgent").await,
            default
        );

        bidi.ok(
            "emulation.setUserAgentOverride",
            json!({"userAgent": "global-agent/2.0"}),
        )
        .await;
        assert_eq!(
            bidi.evaluate(&context, "navigator.userAgent").await,
            "global-agent/2.0",
            "the loaded document reads a global override without a reload"
        );
        let later = bidi.open_tab("default", &url).await;
        assert_eq!(
            bidi.evaluate(&later, "navigator.userAgent").await,
            "global-agent/2.0",
            "a tab opened after the global override reads it"
        );
        bidi.ok("emulation.setUserAgentOverride", json!({"userAgent": null}))
            .await;
        assert_eq!(
            bidi.evaluate(&context, "navigator.userAgent").await,
            default
        );
    });
}

// https://w3c.github.io/webdriver-bidi/#command-emulation-setTimezoneOverride
// https://w3c.github.io/webdriver-bidi/#command-emulation-setUserAgentOverride
#[test]
fn bidi_user_context_emulation_reaches_tabs_created_later() {
    let server = TestServer::start(
        vec![
            ("/", ok("text/html", b"<!doctype html><title>zone</title>")),
            (
                "/later",
                ok("text/html", b"<!doctype html><title>later</title>"),
            ),
        ],
        None,
    );
    let origin = format!("http://{}", server.address());
    let (addr, _fixture) = start(Vec::new());
    bidi_runtime().block_on(async {
        let mut bidi = Bidi::connect(&addr).await;
        let user_context = bidi.user_context().await;
        let other_context = bidi.user_context().await;
        bidi.time_zone(json!("Asia/Kathmandu"), "userContexts", &user_context)
            .await;
        bidi.user_agent(json!("later-tab/1.0"), "userContexts", &user_context)
            .await;

        let later = bidi
            .open_tab(&user_context, &format!("{origin}/later"))
            .await;
        let outside = bidi.open_tab(&other_context, &format!("{origin}/")).await;
        assert_eq!(
            bidi.emulation_probe(&later).await,
            "-345 Asia/Kathmandu later-tab/1.0",
            "a tab created after the command reads the user context overrides"
        );
        assert!(
            server
                .wait("/later")
                .to_ascii_lowercase()
                .contains("user-agent: later-tab/1.0"),
            "the navigation request of a later tab carries the emulated User-Agent"
        );
        let host = bidi.emulation_probe(&outside).await;
        assert!(
            !host.contains("Asia/Kathmandu") && !host.contains("later-tab/1.0"),
            "the overrides stay inside their user context: {host}"
        );

        bidi.time_zone(json!("Europe/Berlin"), "contexts", &later)
            .await;
        assert_eq!(
            bidi.emulation_probe(&later).await,
            "-60 Europe/Berlin later-tab/1.0",
            "a navigable override takes precedence over its user context"
        );
        bidi.time_zone(json!(null), "contexts", &later).await;
        assert_eq!(
            bidi.emulation_probe(&later).await,
            "-345 Asia/Kathmandu later-tab/1.0",
            "removing the navigable override falls back to the user context"
        );

        bidi.time_zone(json!(null), "userContexts", &user_context)
            .await;
        bidi.user_agent(json!(null), "userContexts", &user_context)
            .await;
        bidi.navigate(&later, &format!("{origin}/")).await;
        assert_eq!(
            bidi.emulation_probe(&later).await,
            host,
            "the next document of an existing tab drops the overrides"
        );
        let cleared = bidi.open_tab(&user_context, &format!("{origin}/")).await;
        assert_eq!(
            bidi.emulation_probe(&cleared).await,
            host,
            "a later tab starts without them"
        );
    });
}

// https://w3c.github.io/webdriver-bidi/#session-emulated-user-agent
#[test]
fn bidi_session_end_clears_its_user_context_emulation() {
    let server = TestServer::start(
        vec![("/", ok("text/html", b"<!doctype html><title>zone</title>"))],
        None,
    );
    let url = format!("http://{}/", server.address());
    let (addr, _fixture) = start(Vec::new());
    bidi_runtime().block_on(async {
        let mut first = Bidi::connect(&addr).await;
        let user_context = first.user_context().await;
        let other_context = first.user_context().await;
        first
            .time_zone(json!("Asia/Kathmandu"), "userContexts", &user_context)
            .await;
        first
            .user_agent(json!("first-session/1.0"), "userContexts", &user_context)
            .await;
        let emulated = first.open_tab(&user_context, &url).await;
        assert_eq!(
            first.emulation_probe(&emulated).await,
            "-345 Asia/Kathmandu first-session/1.0"
        );
        first.ok("session.end", json!({})).await;

        let mut second = Bidi::connect(&addr).await;
        let outside = second.open_tab(&other_context, &url).await;
        let host = second.emulation_probe(&outside).await;
        let later = second.open_tab(&user_context, &url).await;
        assert_eq!(
            second.emulation_probe(&later).await,
            host,
            "a user context does not carry an ended session's overrides"
        );
    });
}

// https://w3c.github.io/webdriver-bidi/#command-emulation-setLocaleOverride
// https://w3c.github.io/webdriver-bidi/#command-emulation-setScreenOrientationOverride
// https://w3c.github.io/webdriver-bidi/#command-emulation-setForcedColorsModeThemeOverride
// https://w3c.github.io/webdriver-bidi/#command-emulation-setGeolocationOverride
#[test]
fn bidi_page_emulation_follows_context_user_context_and_global_overrides() {
    let server = TestServer::start(
        vec![
            ("/", ok("text/html", b"<!doctype html><title>page</title>")),
            (
                "/later",
                ok("text/html", b"<!doctype html><title>later</title>"),
            ),
        ],
        None,
    );
    let origin = format!("http://{}", server.address());
    let probe = "[navigator.language, Intl.DateTimeFormat().resolvedOptions().locale, \
                 screen.orientation.type, screen.orientation.angle, \
                 matchMedia('(forced-colors: active)').matches].join(' ')";
    let (addr, _fixture) = start(Vec::new());
    bidi_runtime().block_on(async {
        let mut first = Bidi::connect(&addr).await;
        let user_context = first.user_context().await;
        let other_context = first.user_context().await;
        first
            .emulate("setLocaleOverride", "locale", json!("de-DE"), "userContexts", &user_context)
            .await;
        first
            .emulate(
                "setScreenOrientationOverride",
                "screenOrientation",
                json!({"natural": "landscape", "type": "portrait-secondary"}),
                "userContexts",
                &user_context,
            )
            .await;
        first
            .ok("emulation.setForcedColorsModeThemeOverride", json!({"theme": "dark"}))
            .await;

        let later = first
            .open_tab(&user_context, &format!("{origin}/later"))
            .await;
        let outside = first.open_tab(&other_context, &format!("{origin}/")).await;
        assert_eq!(
            first.evaluate(&later, probe).await,
            "de-DE de-DE portrait-secondary 270 true",
            "a later tab reads its user context and the global overrides"
        );
        assert!(
            server
                .wait("/later")
                .to_ascii_lowercase()
                .contains("accept-language: de-de"),
            "the navigation request of a later tab carries the emulated locale"
        );
        let host = first.evaluate(&outside, probe).await;
        assert!(
            !host.contains("de-DE") && !host.contains("portrait-secondary") && host.ends_with("true"),
            "user context overrides stay inside it, the global one does not: {host}"
        );

        first
            .emulate("setLocaleOverride", "locale", json!("fr-CA"), "contexts", &later)
            .await;
        first
            .emulate("setLocaleOverride", "locale", json!("es-ES"), "userContexts", &user_context)
            .await;
        let after = first.evaluate(&later, probe).await;
        assert!(
            after.starts_with("fr-CA fr-CA"),
            "a context override outlives a later user context override: {after}"
        );

        first
            .ok(
                "emulation.setGeolocationOverride",
                json!({"coordinates": {"latitude": 4, "longitude": 2}, "contexts": [later]}),
            )
            .await;
        let position = first
            .ok(
                "script.evaluate",
                json!({
                    "expression": "new Promise((resolve) => navigator.geolocation.getCurrentPosition(\
                                   (p) => resolve(p.coords.latitude + ',' + p.coords.longitude + ',' + p.coords.accuracy + ',' + p.coords.altitude), \
                                   (e) => resolve('error ' + e.code)))",
                    "target": {"context": later},
                    "awaitPromise": true,
                    "resultOwnership": "none",
                }),
            )
            .await;
        assert_eq!(position["result"]["value"], "4,2,1,null");

        first.ok("session.end", json!({})).await;
        let mut second = Bidi::connect(&addr).await;
        let fresh = second.open_tab(&user_context, &format!("{origin}/")).await;
        let baseline = second.open_tab(&other_context, &format!("{origin}/")).await;
        let cleared = second.evaluate(&baseline, probe).await;
        assert!(cleared.ends_with("false"), "session end clears the global override: {cleared}");
        assert_eq!(
            second.evaluate(&fresh, probe).await,
            cleared,
            "a user context does not carry an ended session's overrides"
        );
    });
}

#[test]
fn bidi_viewport_scale_roundtrip() {
    let (addr, _fixture) = start(Vec::new());
    let created = request(
        &addr,
        "POST",
        "/session",
        Some(r#"{"capabilities":{"alwaysMatch":{"webSocketUrl":true}}}"#),
    );
    let url = created["value"]["capabilities"]["webSocketUrl"]
        .as_str()
        .expect("webSocketUrl capability")
        .to_owned();

    let runtime = bidi_runtime();
    runtime.block_on(async {
        let (mut socket, _response) = tokio_tungstenite::connect_async(&url)
            .await
            .expect("bidi websocket");
        let mut next_id = 1_u64;
        let tree = bidi_call(&mut socket, &mut next_id, "browsingContext.getTree", json!({})).await;
        let context = tree["result"]["contexts"][0]["context"]
            .as_str()
            .expect("context id")
            .to_owned();

        let viewport = bidi_call(
            &mut socket,
            &mut next_id,
            "browsingContext.setViewport",
            json!({
                "context": context,
                "viewport": {"width": 300, "height": 200},
                "devicePixelRatio": 2,
            }),
        )
        .await;
        assert_eq!(viewport["result"], json!({}), "{viewport}");

        let probe = bidi_call(
            &mut socket,
            &mut next_id,
            "script.evaluate",
            json!({
                "expression": "JSON.stringify({width: innerWidth, height: innerHeight, ratio: devicePixelRatio})",
                "target": {"context": context},
                "awaitPromise": false,
                "resultOwnership": "none",
            }),
        )
        .await;
        assert_eq!(
            probe["result"]["result"]["value"],
            json!(r#"{"width":300,"height":200,"ratio":2}"#),
            "{probe}"
        );

        let shot = bidi_call(
            &mut socket,
            &mut next_id,
            "browsingContext.captureScreenshot",
            json!({"context": context}),
        )
        .await;
        let encoded = shot["result"]["data"]
            .as_str()
            .expect("base64 screenshot");
        assert_eq!(
            png_dimensions(&base64_decode(encoded)),
            (600, 400),
            "BiDi screenshots scale with devicePixelRatio"
        );

        let reset = bidi_call(
            &mut socket,
            &mut next_id,
            "browsingContext.setViewport",
            json!({"context": context, "devicePixelRatio": null}),
        )
        .await;
        assert_eq!(reset["result"], json!({}), "{reset}");
        let probe = bidi_call(
            &mut socket,
            &mut next_id,
            "script.evaluate",
            json!({
                "expression": "devicePixelRatio",
                "target": {"context": context},
                "awaitPromise": false,
                "resultOwnership": "none",
            }),
        )
        .await;
        assert_eq!(
            probe["result"]["result"]["value"],
            json!(1),
            "a null devicePixelRatio resets to the default"
        );
    });
}

#[test]
fn take_screenshot_returns_png_bytes() {
    let (addr, _fixture) = start(Vec::new());
    let id = create_session(&addr);
    let response = send(&addr, "GET", &format!("/session/{id}/screenshot"), None);
    assert_eq!(response.status, 200, "take screenshot status");
    assert_eq!(
        response.content_type.as_deref(),
        Some("application/json; charset=utf-8"),
        "take screenshot must return JSON"
    );
    let shot: Value = serde_json::from_slice(&response.body).expect("json body");
    let encoded = shot["value"].as_str().expect("base64 screenshot string");
    let png = base64_decode(encoded);
    assert_eq!(&png[..8], b"\x89PNG\r\n\x1a\n", "not a PNG");
    assert_eq!(
        png_dimensions(&png),
        (800, 600),
        "unexpected viewport capture"
    );
}

#[test]
fn renderer_death_fails_a_pending_navigation_and_the_session_recovers() {
    let server = TestServer::start(
        vec![
            (
                "/",
                ok(
                    "text/html",
                    b"<!doctype html><title>held</title><img src=\"/held\">",
                ),
            ),
            ("/held", ok("image/png", PIXEL)),
        ],
        Some("/held"),
    );
    let url = format!("http://{}/", server.address());
    let (addr, fixture) = start_in(
        Fixture::new("tinybrowser-webdriver-renderer-death"),
        Vec::new(),
    );

    let id = create_session(&addr);
    let body = json!({"url": url}).to_string();
    let navigate_addr = addr.clone();
    let navigate_id = id.clone();
    let pending = thread::spawn(move || {
        let started = Instant::now();
        let reply = request(
            &navigate_addr,
            "POST",
            &format!("/session/{navigate_id}/url"),
            Some(&body),
        );
        (started.elapsed(), reply)
    });
    server.wait("/held");

    let mut client = fixture.connect();
    let target = poll_until("the loading tab", || {
        client
            .call("Target.getTargets", &json!({}), None)
            .expect("targets")["targetInfos"]
            .as_array()?
            .iter()
            .find(|info| info["url"] == json!(url))?["targetId"]
            .as_str()
            .map(str::to_owned)
    });
    let session = attach(&mut client, &target);
    client
        .call("Page.crash", &json!({}), Some(&session))
        .expect("crash");

    let (elapsed, reply) = pending.join().expect("pending navigation panicked");
    assert_eq!(reply["value"]["error"], json!("unknown error"), "{reply}");
    assert!(
        elapsed < Duration::from_secs(5),
        "pending navigation never failed after the renderer died: {elapsed:?}"
    );

    let crashed_exec = request(
        &addr,
        "POST",
        &format!("/session/{id}/execute/sync"),
        Some(r#"{"script":"return 2+2","args":[]}"#),
    );
    assert_eq!(
        crashed_exec["value"]["error"],
        json!("unknown error"),
        "{crashed_exec}"
    );
    assert!(
        crashed_exec["value"]["message"]
            .as_str()
            .is_some_and(|message| message.contains("crashed")),
        "{crashed_exec}"
    );

    server.release();
    let recovered = request(
        &addr,
        "POST",
        &format!("/session/{id}/url"),
        Some(&json!({"url": format!("http://{}/", server.address())}).to_string()),
    );
    assert_eq!(recovered["value"], Value::Null, "{recovered}");

    let executed = request(
        &addr,
        "POST",
        &format!("/session/{id}/execute/sync"),
        Some(r#"{"script":"return 2+2","args":[]}"#),
    );
    assert_eq!(executed["value"], json!(4.0), "{executed}");
}

#[test]
fn element_click_activates_user() {
    let html = "<!doctype html>\
        <button id=go style='width:80px;height:30px'>go</button>\
        <script>\
        window.activated = null;\
        document.getElementById('go').addEventListener('click', () => {\
            window.activated = navigator.userActivation.isActive && navigator.userActivation.hasBeenActive;\
        });\
        </script>";
    let server = TestServer::start(vec![("/page", ok("text/html", html.as_bytes()))], None);
    let (addr, _fixture) = start(Vec::new());
    let id = create_session(&addr);
    let url = format!("http://{}/page", server.address());
    navigate(&addr, &id, &url);
    let found = request(
        &addr,
        "POST",
        &format!("/session/{id}/element"),
        Some(r##"{"using":"css selector","value":"#go"}"##),
    );
    let elem = found["value"]["element-6066-11e4-a52e-4f735466cecf"]
        .as_str()
        .expect("element id")
        .to_owned();
    let clicked = request(
        &addr,
        "POST",
        &format!("/session/{id}/element/{elem}/click"),
        Some("{}"),
    );
    assert_eq!(clicked["value"], Value::Null, "{clicked}");
    let checked = request(
        &addr,
        "POST",
        &format!("/session/{id}/execute/sync"),
        Some(r#"{"script":"return window.activated","args":[]}"#),
    );
    assert_eq!(checked["value"], json!(true), "{checked}");
}

#[test]
fn send_keys_preserves_focus_keycode_and_fractional_pointer_move() {
    let html = "<!doctype html>\
        <input id=a><input id=b>\
        <script>\
        window.codes = [];\
        window.addEventListener('keydown', e => window.codes.push([e.key, e.keyCode, document.activeElement.id]));\
        document.getElementById('a').focus();\
        </script>";
    let server = TestServer::start(vec![("/page", ok("text/html", html.as_bytes()))], None);
    let (addr, _fixture) = start(Vec::new());
    let id = create_session(&addr);
    let url = format!("http://{}/page", server.address());
    navigate(&addr, &id, &url);
    let body = request(
        &addr,
        "POST",
        &format!("/session/{id}/element"),
        Some(r#"{"using":"tag name","value":"body"}"#),
    );
    let body_id = body["value"]["element-6066-11e4-a52e-4f735466cecf"]
        .as_str()
        .expect("body id")
        .to_owned();
    let sent = request(
        &addr,
        "POST",
        &format!("/session/{id}/element/{body_id}/value"),
        Some(&json!({"text": "\u{E004}x"}).to_string()),
    );
    assert_eq!(sent["value"], Value::Null, "{sent}");
    let res = request(
        &addr,
        "POST",
        &format!("/session/{id}/execute/sync"),
        Some(
            r#"{"script":"return [window.codes, document.activeElement.id, document.getElementById('b').value]","args":[]}"#,
        ),
    );
    assert_eq!(res["value"][0][0][0], json!("Tab"), "{res}");
    assert_eq!(res["value"][0][0][1].as_f64(), Some(9.0), "{res}");
    assert_eq!(res["value"][0][0][2], json!("a"), "{res}");
    assert_eq!(res["value"][0][1][0], json!("x"), "{res}");
    assert_eq!(res["value"][0][1][1].as_f64(), Some(88.0), "{res}");
    assert_eq!(res["value"][0][1][2], json!("b"), "{res}");
    assert_eq!(res["value"][1], json!("b"), "{res}");
    assert_eq!(res["value"][2], json!("x"), "{res}");

    let actions = json!({
        "actions": [{
            "type": "pointer",
            "id": "mouse",
            "parameters": {"pointerType": "mouse"},
            "actions": [
                {"type": "pointerMove", "duration": 0, "x": 12.5, "y": 20.25, "width": 1.5, "height": 2.5}
            ]
        }]
    })
    .to_string();
    let moved = request(
        &addr,
        "POST",
        &format!("/session/{id}/actions"),
        Some(&actions),
    );
    assert_eq!(moved["value"], Value::Null, "{moved}");
}

#[test]
fn xpath_locator_and_dom_xpath_api() {
    let html = "<!doctype html>\
        <ul id=list><li class=item>alpha</li><li class=item>beta</li></ul>";
    let server = TestServer::start(vec![("/page", ok("text/html", html.as_bytes()))], None);
    let (addr, _fixture) = start(Vec::new());
    let id = create_session(&addr);
    let url = format!("http://{}/page", server.address());
    navigate(&addr, &id, &url);

    let found_all = request(
        &addr,
        "POST",
        &format!("/session/{id}/elements"),
        Some(r#"{"using":"xpath","value":"//ul[@id='list']/li[@class='item']"}"#),
    );
    assert_eq!(
        found_all["value"].as_array().map(Vec::len),
        Some(2),
        "{found_all}"
    );

    let found_one = request(
        &addr,
        "POST",
        &format!("/session/{id}/element"),
        Some(r#"{"using":"xpath","value":"//li[text()='beta']"}"#),
    );
    let elem = found_one["value"]["element-6066-11e4-a52e-4f735466cecf"]
        .as_str()
        .expect("element id")
        .to_owned();
    let text = request(
        &addr,
        "GET",
        &format!("/session/{id}/element/{elem}/text"),
        None,
    );
    assert_eq!(text["value"], json!("beta"), "{text}");

    let invalid = request(
        &addr,
        "POST",
        &format!("/session/{id}/element"),
        Some(r#"{"using":"xpath","value":"//li["}"#),
    );
    assert_eq!(
        invalid["value"]["error"],
        json!("invalid selector"),
        "{invalid}"
    );

    let dom_api = request(
        &addr,
        "POST",
        &format!("/session/{id}/execute/sync"),
        Some(
            r#"{"script":"const ev = new XPathEvaluator(); const expr = ev.createExpression('//li', null); const it = expr.evaluate(document, XPathResult.ORDERED_NODE_ITERATOR_TYPE, null); const first = it.iterateNext().textContent; document.getElementById('list').appendChild(document.createElement('li')); let invalidated = it.invalidIteratorState; let threw = ''; try { it.iterateNext(); } catch (e) { threw = e.name; } return [first, invalidated, threw, document.evaluate('count(//li)', document, null, XPathResult.NUMBER_TYPE, null).numberValue];","args":[]}"#,
        ),
    );
    assert_eq!(dom_api["value"][0], json!("alpha"), "{dom_api}");
    assert_eq!(dom_api["value"][1], json!(true), "{dom_api}");
    assert_eq!(dom_api["value"][2], json!("InvalidStateError"), "{dom_api}");
    assert_eq!(dom_api["value"][3].as_f64(), Some(3.0), "{dom_api}");
}

#[test]
fn classic_session_uses_isolated_user_context_without_touching_cdp_default_context() {
    let server = TestServer::start(
        vec![("/", ok("text/html", b"<!doctype html><title>iso</title>"))],
        None,
    );
    let url = format!("http://{}/", server.address());
    let (addr, _fixture) = start(Vec::new());
    let _status = request(&addr, "GET", "/status", None);

    let mut cdp_client = cdp::Client::connect(addr.parse().expect("addr")).expect("cdp connect");
    let cdp_target = cdp_client
        .call("Target.createTarget", &json!({"url": "about:blank"}), None)
        .expect("cdp createTarget");
    let cdp_target_id = cdp_target["targetId"]
        .as_str()
        .expect("target id")
        .to_owned();
    let cdp_attached = cdp_client
        .call(
            "Target.attachToTarget",
            &json!({"targetId": cdp_target_id, "flatten": true}),
            None,
        )
        .expect("attach");
    let cdp_session = cdp_attached["sessionId"]
        .as_str()
        .expect("cdp session")
        .to_owned();
    cdp_client
        .call(
            "Network.setCookie",
            &json!({"name": "cdp_cookie", "value": "stay", "url": url}),
            Some(&cdp_session),
        )
        .expect("cdp setCookie");

    let sid = create_session(&addr);
    let handles = request(
        &addr,
        "GET",
        &format!("/session/{sid}/window/handles"),
        None,
    );
    assert_eq!(
        handles["value"].as_array().map(Vec::len),
        Some(1),
        "classic session must only see its own isolated tab: {handles}"
    );
    navigate(&addr, &sid, &url);
    let wd_cookies = request(&addr, "GET", &format!("/session/{sid}/cookie"), None);
    assert_eq!(
        wd_cookies["value"],
        json!([]),
        "classic session must not see default-context CDP cookies: {wd_cookies}"
    );
    let _ = request(&addr, "DELETE", &format!("/session/{sid}"), None);

    let after_cookies = cdp_client
        .call("Network.getAllCookies", &json!({}), Some(&cdp_session))
        .expect("cdp getAllCookies");
    let kept = after_cookies["cookies"]
        .as_array()
        .is_some_and(|list| list.iter().any(|c| c["name"] == json!("cdp_cookie")));
    assert!(
        kept,
        "deleting a classic session must not wipe CDP default-context cookies: {after_cookies}"
    );
    let targets = cdp_client
        .call("Target.getTargets", &json!({}), None)
        .expect("getTargets");
    let cdp_alive = targets["targetInfos"]
        .as_array()
        .is_some_and(|list| list.iter().any(|t| t["targetId"] == json!(cdp_target_id)));
    assert!(
        cdp_alive,
        "deleting a classic session must not close CDP default-context targets: {targets}"
    );
}

// https://w3c.github.io/webdriver-bidi/#module-webExtension
#[test]
fn bidi_web_extension_installs_a_base64_archive_and_uninstalls_it() {
    let (addr, _fixture) = start(Vec::new());
    let created = request(
        &addr,
        "POST",
        "/session",
        Some(r#"{"capabilities":{"alwaysMatch":{"webSocketUrl":true}}}"#),
    );
    let url = created["value"]["capabilities"]["webSocketUrl"]
        .as_str()
        .expect("webSocketUrl capability")
        .to_owned();
    let archive = BASE64_STANDARD.encode(archive_extension());

    let runtime = bidi_runtime();
    runtime.block_on(async {
        let (mut socket, _response) = tokio_tungstenite::connect_async(&url)
            .await
            .expect("bidi websocket");
        let mut next_id = 1_u64;
        let installed = bidi_call(
            &mut socket,
            &mut next_id,
            "webExtension.install",
            json!({"extensionData": {"type": "base64", "value": archive}}),
        )
        .await;
        let extension = installed["result"]["extension"]
            .as_str()
            .expect("extension id")
            .to_owned();

        let tree = bidi_call(
            &mut socket,
            &mut next_id,
            "browsingContext.getTree",
            json!({}),
        )
        .await;
        let context = tree["result"]["contexts"][0]["context"]
            .as_str()
            .expect("context")
            .to_owned();
        let page = format!("chrome-extension://{extension}/page.html");
        let navigated = bidi_call(
            &mut socket,
            &mut next_id,
            "browsingContext.navigate",
            json!({"context": context, "url": page, "wait": "complete"}),
        )
        .await;
        assert_eq!(navigated["result"]["url"], json!(page), "{navigated}");
        let evaluated = bidi_call(
            &mut socket,
            &mut next_id,
            "script.evaluate",
            json!({
                "expression": "document.title",
                "target": {"context": context},
                "awaitPromise": false,
                "resultOwnership": "none",
            }),
        )
        .await;
        assert_eq!(
            evaluated["result"]["result"]["value"],
            json!("Archive page"),
            "{evaluated}"
        );

        let uninstalled = bidi_call(
            &mut socket,
            &mut next_id,
            "webExtension.uninstall",
            json!({"extension": extension}),
        )
        .await;
        assert_eq!(uninstalled["type"], json!("success"), "{uninstalled}");
        let again = bidi_call(
            &mut socket,
            &mut next_id,
            "webExtension.uninstall",
            json!({"extension": extension}),
        )
        .await;
        assert_eq!(again["error"], json!("no such web extension"), "{again}");
    });
}

// https://w3c.github.io/webdriver-bidi/#command-webExtension-install — a native remote end reads "path" from its filesystem
#[test]
fn bidi_web_extension_reads_a_path_and_rejects_bad_base64() {
    let (addr, fixture) = start(Vec::new());
    let directory = fixture.data().join("bidi-path-extension");
    std::fs::create_dir_all(&directory).expect("extension dir");
    std::fs::write(
        directory.join("manifest.json"),
        br#"{"manifest_version": 3, "name": "Path Extension", "version": "1.0"}"#,
    )
    .expect("manifest");
    let created = request(
        &addr,
        "POST",
        "/session",
        Some(r#"{"capabilities":{"alwaysMatch":{"webSocketUrl":true}}}"#),
    );
    let url = created["value"]["capabilities"]["webSocketUrl"]
        .as_str()
        .expect("webSocketUrl capability")
        .to_owned();

    let runtime = bidi_runtime();
    runtime.block_on(async {
        let (mut socket, _response) = tokio_tungstenite::connect_async(&url)
            .await
            .expect("bidi websocket");
        let mut next_id = 1_u64;

        let invalid = bidi_call(
            &mut socket,
            &mut next_id,
            "webExtension.install",
            json!({"extensionData": {"type": "base64", "value": "not base64!"}}),
        )
        .await;
        assert_eq!(invalid["error"], json!("unknown error"), "{invalid}");

        let from_path = bidi_call(
            &mut socket,
            &mut next_id,
            "webExtension.install",
            json!({
                "extensionData": {
                    "type": "path",
                    "path": directory.to_str().expect("utf8 path"),
                },
            }),
        )
        .await;
        let extension = from_path["result"]["extension"]
            .as_str()
            .unwrap_or_else(|| panic!("path install failed: {from_path}"))
            .to_owned();
        let removed = bidi_call(
            &mut socket,
            &mut next_id,
            "webExtension.uninstall",
            json!({"extension": extension}),
        )
        .await;
        assert_eq!(removed["type"], json!("success"), "{removed}");
    });
}

// https://w3c.github.io/uievents/#event-type-contextmenu
// https://w3c.github.io/webdriver/#dfn-dispatch-a-pointerdown-action
#[test]
fn bidi_perform_actions_presses_the_secondary_and_auxiliary_buttons() {
    let page = "data:text/html,<div id='t' style='position:fixed;left:40px;top:30px;width:20px;height:20px'></div><script>\
        window.__log = [];\
        for (const type of ['mousedown', 'mouseup', 'contextmenu']) {\
          document.body.addEventListener(type, event => {\
            event.preventDefault();\
            window.__log.push(type + ':' + event.button);\
          });\
        }\
        </script>";
    let (addr, _fixture) = start(Vec::new());
    bidi_runtime().block_on(async {
        let mut bidi = Bidi::connect(&addr).await;
        let context = bidi.context().await;
        bidi.navigate(&context, page).await;
        let found = bidi
            .ok(
                "script.evaluate",
                json!({
                    "expression": "document.getElementById('t')",
                    "target": {"context": context},
                    "awaitPromise": false,
                }),
            )
            .await;
        let shared_id = found["result"]["sharedId"]
            .as_str()
            .expect("sharedId")
            .to_owned();
        let mut steps = vec![json!({
            "type": "pointerMove",
            "origin": {"type": "element", "element": {"sharedId": shared_id}},
            "x": 0,
            "y": 0,
        })];
        for button in [2, 3, 4] {
            steps.push(json!({"type": "pointerDown", "button": button}));
            steps.push(json!({"type": "pointerUp", "button": button}));
        }
        bidi.ok(
            "input.performActions",
            json!({
                "context": context,
                "actions": [{
                    "type": "pointer",
                    "id": "mouse",
                    "parameters": {"pointerType": "mouse"},
                    "actions": steps,
                }],
            }),
        )
        .await;
        let log = bidi
            .ok(
                "script.evaluate",
                json!({
                    "expression": "window.__log.join('|')",
                    "target": {"context": context},
                    "awaitPromise": false,
                }),
            )
            .await;
        assert_eq!(
            log["result"]["value"],
            json!(
                "mousedown:2|contextmenu:2|mouseup:2|mousedown:3|mouseup:3|mousedown:4|mouseup:4"
            ),
            "{log}"
        );
    });
}

// https://w3c.github.io/uievents/#event-type-contextmenu
// https://w3c.github.io/webdriver/#perform-actions
#[test]
fn classic_perform_actions_presses_the_secondary_and_auxiliary_buttons() {
    let html = "<!doctype html><div id='t' style='position:fixed;left:40px;top:30px;width:20px;height:20px'></div><script>\
        window.__log = [];\
        for (const type of ['mousedown', 'mouseup', 'contextmenu']) {\
          document.body.addEventListener(type, event => {\
            event.preventDefault();\
            window.__log.push(type + ':' + event.button);\
          });\
        }\
        </script>";
    let server = TestServer::start(vec![("/page", ok("text/html", html.as_bytes()))], None);
    let (addr, _fixture) = start(Vec::new());
    let id = create_session(&addr);
    navigate(&addr, &id, &format!("http://{}/page", server.address()));
    let found = request(
        &addr,
        "POST",
        &format!("/session/{id}/element"),
        Some(r##"{"using":"css selector","value":"#t"}"##),
    );
    let element = found["value"].clone();
    let mut steps =
        vec![json!({"type": "pointerMove", "duration": 0, "origin": element, "x": 0, "y": 0})];
    for button in [2.0, 3.0, 4.0] {
        steps.push(json!({"type": "pointerDown", "button": button}));
        steps.push(json!({"type": "pointerUp", "button": button}));
    }
    let performed = request(
        &addr,
        "POST",
        &format!("/session/{id}/actions"),
        Some(
            &json!({"actions": [{
                "type": "pointer",
                "id": "mouse",
                "parameters": {"pointerType": "mouse"},
                "actions": steps,
            }]})
            .to_string(),
        ),
    );
    assert_eq!(performed["value"], Value::Null, "{performed}");
    let res = request(
        &addr,
        "POST",
        &format!("/session/{id}/execute/sync"),
        Some(r#"{"script":"return window.__log.join('|')","args":[]}"#),
    );
    assert_eq!(
        res["value"],
        json!("mousedown:2|contextmenu:2|mouseup:2|mousedown:3|mouseup:3|mousedown:4|mouseup:4"),
        "{res}"
    );
}

// https://html.spec.whatwg.org/multipage/browsing-the-web.html#checking-if-unloading-is-canceled
// https://w3c.github.io/webdriver-bidi/#event-browsingContext-navigationStarted
#[test]
fn a_cross_site_link_prompts_once_and_is_one_navigation() {
    let page = b"<!doctype html><a id=next>next</a><script>\
        next.href = `http://localhost:${location.port}/next`;\
        onbeforeunload = event => event.preventDefault();\
        </script>";
    let server = TestServer::start(
        vec![
            ("/page", ok("text/html", page)),
            ("/next", ok("text/html", b"<!doctype html><p>next</p>")),
        ],
        None,
    );
    let (addr, _fixture) = start(Vec::new());
    bidi_runtime().block_on(async {
        let mut bidi = Bidi::connect(&addr).await;
        let context = bidi.context().await;
        bidi.navigate(&context, &format!("http://{}/page", server.address()))
            .await;
        let methods = [
            "browsingContext.userPromptOpened",
            "browsingContext.navigationStarted",
            "browsingContext.load",
        ];
        bidi.subscribe(&methods).await;
        bidi.ok(
            "script.evaluate",
            json!({
                "expression": "document.body.click(); next.click()",
                "target": {"context": context},
                "awaitPromise": false,
                "userActivation": true,
            }),
        )
        .await;
        let events = bidi.events(&methods, Duration::from_secs(3)).await;
        let named = |method: &str| -> Vec<&Value> {
            events
                .iter()
                .filter(|(name, _)| name == method)
                .map(|(_, params)| params)
                .collect()
        };
        let next = format!("http://localhost:{}/next", server.address().port());
        assert_eq!(
            named("browsingContext.userPromptOpened").len(),
            1,
            "{events:?}"
        );
        let started = named("browsingContext.navigationStarted");
        let loaded = named("browsingContext.load");
        assert_eq!(started.len(), 1, "{events:?}");
        assert_eq!(loaded.len(), 1, "{events:?}");
        assert_eq!(started[0]["url"], json!(next));
        assert_eq!(loaded[0]["url"], json!(next));
        assert_eq!(started[0]["navigation"], loaded[0]["navigation"]);
    });
}

// https://html.spec.whatwg.org/multipage/browsing-the-web.html#ongoing-navigation
#[test]
fn a_late_cross_site_response_does_not_replace_a_newer_document() {
    let page = b"<!doctype html><a id=next>next</a><script>\
        next.href = `http://localhost:${location.port}/late`;\
        </script>";
    let server = TestServer::start(
        vec![
            ("/page", ok("text/html", page)),
            ("/late", ok("text/html", b"<!doctype html><p>late</p>")),
            ("/newer", ok("text/html", b"<!doctype html><p>newer</p>")),
        ],
        Some("/late"),
    );
    let (addr, _fixture) = start(Vec::new());
    bidi_runtime().block_on(async {
        let mut bidi = Bidi::connect(&addr).await;
        let context = bidi.context().await;
        bidi.navigate(&context, &format!("http://{}/page", server.address()))
            .await;
        bidi.ok(
            "script.evaluate",
            json!({
                "expression": "next.click()",
                "target": {"context": context},
                "awaitPromise": false,
            }),
        )
        .await;
        server.wait("/late");
        let newer = format!("http://{}/newer", server.address());
        bidi.navigate(&context, &newer).await;
        bidi.subscribe(&["browsingContext.load"]).await;
        server.release();
        let loads = bidi
            .events(&["browsingContext.load"], Duration::from_secs(1))
            .await;
        assert!(loads.is_empty(), "{loads:?}");
        let tree = bidi
            .ok("browsingContext.getTree", json!({"root": context}))
            .await;
        assert_eq!(tree["contexts"][0]["url"], json!(newer), "{tree}");
    });
}

// https://w3c.github.io/webdriver/#switch-to-window — a prompt pauses its own page only, so the session can leave that window and come back.
#[test]
fn a_session_can_leave_a_window_that_shows_a_prompt() {
    let (addr, _fixture) = start(Vec::new());
    let id = create_session(&addr);
    let post = |path: &str, body: &Value| {
        request(
            &addr,
            "POST",
            &format!("/session/{id}/{path}"),
            Some(&body.to_string()),
        )
    };
    let alert_text = || request(&addr, "GET", &format!("/session/{id}/alert/text"), None);
    let first = request(&addr, "GET", &format!("/session/{id}/window"), None)["value"].clone();
    let second = post("window/new", &json!({"type": "tab"}))["value"]["handle"].clone();
    post("window", &json!({"handle": second}));
    post(
        "execute/sync",
        &json!({"script": "window.alert('Hello')", "args": []}),
    );
    assert_eq!(alert_text()["value"], "Hello");
    assert_eq!(
        post("window", &json!({"handle": first}))["value"],
        Value::Null
    );
    assert_eq!(alert_text()["value"]["error"], "no such alert");
    assert_eq!(
        post("window", &json!({"handle": second}))["value"],
        Value::Null
    );
    assert_eq!(alert_text()["value"], "Hello");
    post("alert/accept", &json!({}));
    let visibility = post(
        "execute/sync",
        &json!({"script": "return document.visibilityState", "args": []}),
    );
    assert_eq!(visibility["value"], "visible");
}

// https://w3c.github.io/webdriver/#find-element
// https://w3c.github.io/webdriver/#add-cookie
#[test]
fn invalid_arguments_are_rejected_before_an_open_prompt_is_handled() {
    let (addr, _fixture) = start(Vec::new());
    let id = create_session(&addr);
    let post = |path: &str, body: &Value| {
        request(
            &addr,
            "POST",
            &format!("/session/{id}/{path}"),
            Some(&body.to_string()),
        )
    };
    post(
        "execute/sync",
        &json!({"script": "window.alert('Hello')", "args": []}),
    );
    for (path, body) in [
        ("element", json!({"using": "id", "value": "a"})),
        ("elements", json!({"using": "css selector"})),
        ("cookie", json!({"cookie": {"name": "a"}})),
        ("frame", json!({"id": "a"})),
    ] {
        let reply = post(path, &body);
        assert_eq!(
            reply["value"]["error"], "invalid argument",
            "{path}: {reply}"
        );
        let text = request(&addr, "GET", &format!("/session/{id}/alert/text"), None);
        assert_eq!(text["value"], "Hello", "{path}: {text}");
    }
    let found = post("element", &json!({"using": "css selector", "value": "a"}));
    assert_eq!(found["value"]["error"], "unexpected alert open", "{found}");
}

// https://w3c.github.io/webdriver/#dfn-process-a-pointer-up-or-pointer-down-action
#[test]
fn classic_perform_actions_checks_the_range_of_each_pointer_property() {
    let (addr, _fixture) = start(Vec::new());
    let id = create_session(&addr);
    let press = |name: &str, value: f64| {
        let mut down = json!({"type": "pointerDown", "button": 0});
        down[name] = json!(value);
        let actions = json!({"actions": [{
            "type": "pointer",
            "id": "mouse",
            "actions": [down, {"type": "pointerUp", "button": 0}],
        }]});
        request(
            &addr,
            "POST",
            &format!("/session/{id}/actions"),
            Some(&actions.to_string()),
        )["value"]
            .clone()
    };
    for (name, value) in [
        ("button", 5.0),
        ("pressure", 1.0),
        ("tangentialPressure", -1.0),
        ("altitudeAngle", std::f64::consts::FRAC_PI_2),
        ("azimuthAngle", std::f64::consts::TAU),
        ("width", 0.5),
    ] {
        assert_eq!(press(name, value), Value::Null, "{name}: {value}");
    }
    for (name, value) in [
        ("button", -1.0),
        ("pressure", 1.5),
        ("tangentialPressure", -1.5),
        ("altitudeAngle", 1.6),
        ("azimuthAngle", 6.3),
        ("width", -1.0),
        ("twist", 360.0),
    ] {
        assert_eq!(
            press(name, value)["error"],
            "invalid argument",
            "{name}: {value}"
        );
    }
}

// https://w3c.github.io/webdriver-bidi/#type-browser-ClientWindowInfo
#[test]
fn every_client_sees_the_same_windows() {
    let (addr, _fixture) = start(Vec::new());
    bidi_runtime().block_on(async {
        let mut first = Bidi::connect(&addr).await;
        let context = first.context().await;
        let tab = first
            .ok(
                "browsingContext.create",
                json!({"type": "tab", "referenceContext": context}),
            )
            .await["context"]
            .clone();
        let window = first
            .ok("browsingContext.create", json!({"type": "window"}))
            .await["context"]
            .clone();
        let tree = first.ok("browsingContext.getTree", json!({})).await;
        let client_window = |context: &Value| -> Value {
            tree["contexts"]
                .as_array()
                .expect("contexts")
                .iter()
                .find(|info| info["context"] == *context)
                .map(|info| info["clientWindow"].clone())
                .expect("a context has a client window")
        };
        let shared = client_window(&json!(context));
        assert_eq!(client_window(&tab), shared, "{tree}");
        assert_ne!(client_window(&window), shared, "{tree}");
        first
            .ok(
                "browser.setClientWindowState",
                json!({"clientWindow": shared, "state": "maximized"}),
            )
            .await;

        let mut second = Bidi::connect_without_http_session(&addr).await;
        let windows = second.ok("browser.getClientWindows", json!({})).await;
        let state = |windows: &Value| -> Value {
            windows["clientWindows"]
                .as_array()
                .expect("client windows")
                .iter()
                .find(|info| info["clientWindow"] == shared)
                .expect("the other session's window")
                .clone()
        };
        assert_eq!(state(&windows)["state"], json!("maximized"), "{windows}");
        let restored = second
            .ok(
                "browser.setClientWindowState",
                json!({"clientWindow": shared, "state": "normal"}),
            )
            .await;
        let windows = first.ok("browser.getClientWindows", json!({})).await;
        assert_eq!(state(&windows)["state"], json!("normal"), "{windows}");
        assert_eq!(state(&windows)["width"], restored["width"], "{windows}");
    });
}
