use std::time::{Duration, Instant};

use crate::fixture::{
    TestServer, attach, attach_target, create_target, evaluate, navigate, ok, open_browser_context,
    poll_until, start_daemon,
};
use serde_json::{Value, json};

const LOAD_TIMEOUT: Duration = Duration::from_secs(10);

const BLOCKING_REQUEST: &str = "(() => {
    const request = new XMLHttpRequest();
    request.open('GET', '/held', false);
    request.send();
    globalThis.answer = request.responseText;
    return globalThis.answer;
})()";

fn held_server() -> TestServer {
    TestServer::start(
        vec![
            ("/", ok("text/html", b"<!doctype html><title>page</title>")),
            ("/held", ok("text/plain", b"network")),
        ],
        Some("/held"),
    )
}

fn send_evaluate(client: &mut cdp::Client, session: &str, expression: &str) -> i64 {
    client
        .send(
            "Runtime.evaluate",
            &json!({"expression": expression, "returnByValue": true}),
            Some(session),
        )
        .expect("send Runtime.evaluate")
}

fn evaluated(client: &mut cdp::Client, id: i64) -> Value {
    client.read_reply(id).expect("Runtime.evaluate")["result"]["value"].clone()
}

fn wait_for_event(client: &mut cdp::Client, session: &str, method: &str) -> Value {
    let deadline = Instant::now() + LOAD_TIMEOUT;
    while Instant::now() < deadline {
        match client
            .read_event(Duration::from_millis(500))
            .expect("read event")
        {
            cdp::ClientEvent::Event(event)
                if event["method"] == json!(method) && event["sessionId"] == json!(session) =>
            {
                return event["params"].clone();
            }
            cdp::ClientEvent::Event(_) | cdp::ClientEvent::Idle => {}
            cdp::ClientEvent::Closed => panic!("the connection closed before {method}"),
        }
    }
    panic!("no {method} on {session}");
}

// https://source.chromium.org/chromium/chromium/src/+/main:content/browser/devtools/devtools_session.cc
#[test]
fn a_blocked_page_delays_neither_the_browser_nor_other_pages() {
    let server = held_server();
    let page_url = format!("http://{}/", server.address());
    let (_fixture, mut client) = start_daemon("cdp-blocked-page", &[]);
    let (_, blocked) = open_browser_context(&mut client);
    let (_, other) = open_browser_context(&mut client);
    navigate(&mut client, &blocked, &page_url, LOAD_TIMEOUT);

    let blocking = send_evaluate(&mut client, &blocked, BLOCKING_REQUEST);
    let queued = send_evaluate(&mut client, &blocked, "globalThis.answer + '!'");
    server.wait("/held");

    client
        .call("Browser.getVersion", &json!({}), None)
        .expect("the browser target answers");
    client
        .call("Target.getTargetInfo", &json!({}), Some(&blocked))
        .expect("the blocked page's own target info");
    assert_eq!(evaluate(&mut client, &other, "1 + 1"), json!(2));
    navigate(&mut client, &other, &page_url, LOAD_TIMEOUT);
    let (_, late) = open_browser_context(&mut client);
    assert_eq!(evaluate(&mut client, &late, "2 + 2"), json!(4));

    server.release();
    assert_eq!(evaluated(&mut client, blocking), json!("network"));
    assert_eq!(evaluated(&mut client, queued), json!("network!"));
}

// https://source.chromium.org/chromium/chromium/src/+/main:third_party/blink/renderer/core/inspector/devtools_session.cc
#[test]
fn commands_sent_before_a_detach_still_run() {
    let server = held_server();
    let page_url = format!("http://{}/", server.address());
    let (_fixture, mut client) = start_daemon("cdp-detach-blocked", &[]);
    let target_id = create_target(&mut client, "about:blank");
    let blocked = attach(&mut client, &target_id);
    navigate(&mut client, &blocked, &page_url, LOAD_TIMEOUT);
    let observer = attach_target(&mut client, &target_id);

    send_evaluate(&mut client, &blocked, BLOCKING_REQUEST);
    send_evaluate(&mut client, &blocked, "globalThis.queued = 'ran'");
    server.wait("/held");
    client
        .call(
            "Target.detachFromTarget",
            &json!({"sessionId": blocked}),
            None,
        )
        .expect("a blocked page does not delay the detach");

    server.release();
    poll_until("the commands of the detached session", || {
        (evaluate(&mut client, &observer, "globalThis.queued") == json!("ran")).then_some(())
    });
    assert_eq!(
        evaluate(&mut client, &observer, "globalThis.answer"),
        json!("network")
    );
}

// https://source.chromium.org/chromium/chromium/src/+/main:content/browser/devtools/devtools_session.cc — kTargetClosedMessage
#[test]
fn closing_a_blocked_page_fails_its_commands_at_once() {
    let server = held_server();
    let page_url = format!("http://{}/", server.address());
    let (_fixture, mut client) = start_daemon("cdp-close-blocked", &[]);
    let (context, blocked) = open_browser_context(&mut client);
    navigate(&mut client, &blocked, &page_url, LOAD_TIMEOUT);

    let blocking = send_evaluate(&mut client, &blocked, BLOCKING_REQUEST);
    let queued = send_evaluate(&mut client, &blocked, "1 + 1");
    server.wait("/held");
    client
        .call(
            "Target.disposeBrowserContext",
            &json!({"browserContextId": context}),
            None,
        )
        .expect("Target.disposeBrowserContext");

    for id in [blocking, queued] {
        let error = client
            .read_reply(id)
            .expect_err("a command of a closed page fails");
        assert!(
            error
                .to_string()
                .contains("Inspected target navigated or closed"),
            "{error}"
        );
    }
    let gone = client
        .call(
            "Runtime.evaluate",
            &json!({"expression": "1"}),
            Some(&blocked),
        )
        .expect_err("the session ended with its page");
    assert!(gone.to_string().contains("unknown session"), "{gone}");
    server.release();
}

// https://chromedevtools.github.io/devtools-protocol/tot/Page/#method-handleJavaScriptDialog
#[test]
fn a_dialog_opened_by_an_evaluation_can_be_handled() {
    let (_fixture, mut client) = start_daemon("cdp-evaluate-dialog", &[]);
    let (_, session) = open_browser_context(&mut client);

    let evaluation = send_evaluate(&mut client, &session, "prompt('name?', 'nobody')");
    let queued = send_evaluate(&mut client, &session, "1 + 1");
    let opening = wait_for_event(&mut client, &session, "Page.javascriptDialogOpening");
    assert_eq!(opening["type"], json!("prompt"));
    assert_eq!(opening["message"], json!("name?"));
    client
        .call(
            "Page.handleJavaScriptDialog",
            &json!({"accept": true, "promptText": "somebody"}),
            Some(&session),
        )
        .expect("Page.handleJavaScriptDialog");

    assert_eq!(evaluated(&mut client, evaluation), json!("somebody"));
    assert_eq!(evaluated(&mut client, queued), json!(2));
}

// https://chromedevtools.github.io/devtools-protocol/tot/Fetch/#method-fulfillRequest
#[test]
fn a_synchronous_request_of_an_evaluation_can_be_fulfilled() {
    let server = held_server();
    let page_url = format!("http://{}/", server.address());
    let (_fixture, mut client) = start_daemon("cdp-evaluate-fetch", &[]);
    let (_, session) = open_browser_context(&mut client);
    navigate(&mut client, &session, &page_url, LOAD_TIMEOUT);
    client
        .call("Fetch.enable", &json!({}), Some(&session))
        .expect("Fetch.enable");

    let evaluation = send_evaluate(&mut client, &session, BLOCKING_REQUEST);
    let paused = wait_for_event(&mut client, &session, "Fetch.requestPaused");
    client
        .call(
            "Fetch.fulfillRequest",
            &json!({
                "requestId": paused["requestId"],
                "responseCode": 200,
                "body": "bW9jaw==",
            }),
            Some(&session),
        )
        .expect("Fetch.fulfillRequest");

    assert_eq!(evaluated(&mut client, evaluation), json!("mock"));
    assert!(!server.requested("/held"));
}

// https://source.chromium.org/chromium/chromium/src/+/main:third_party/blink/renderer/core/inspector/devtools_session.cc
#[test]
fn commands_sent_before_a_disconnect_still_run() {
    let (fixture, mut client) = start_daemon("cdp-disconnect", &[]);
    let target_id = create_target(&mut client, "about:blank");
    let observer = attach_target(&mut client, &target_id);

    let mut leaving = fixture.connect();
    let session = attach_target(&mut leaving, &target_id);
    send_evaluate(&mut leaving, &session, "globalThis.first = 'ran'");
    send_evaluate(&mut leaving, &session, "globalThis.second = 'ran'");
    drop(leaving);

    poll_until("the commands of the closed connection", || {
        (evaluate(
            &mut client,
            &observer,
            "globalThis.first + globalThis.second",
        ) == json!("ranran"))
        .then_some(())
    });
}
