use std::io::{Read, Write};
use std::net::TcpStream;
use std::time::{Duration, Instant};

use crate::fixture::{
    Fixture, Screenshot, TestServer, attach, attach_target, base64_decode, create_target, evaluate,
    load_page, ok, open_page, png_dimensions, poll_until, renderer_children, request_header,
};
use serde_json::{Value, json};

fn start() -> (Fixture, cdp::Client) {
    let mut fixture = Fixture::new("tinybrowser-cdp");
    fixture.spawn_daemon();
    let _ = fixture.wait_json();
    let client = fixture.connect();
    (fixture, client)
}

#[test]
fn browser_target_page_runtime_flatten_and_method_not_found() {
    let (_fixture, mut client) = start();

    let version = client
        .call("Browser.getVersion", &json!({}), None)
        .expect("version");
    let identity = net::Identity::default();
    assert_eq!(version["product"], json!(identity.product));
    assert_eq!(version["userAgent"], json!(identity.user_agent.as_str()));

    let created = client
        .call("Target.createTarget", &json!({"url": "about:blank"}), None)
        .expect("create");
    let target_id = created["targetId"].as_str().expect("target id").to_owned();

    let attached = client
        .call(
            "Target.attachToTarget",
            &json!({"targetId": target_id, "flatten": true}),
            None,
        )
        .expect("attach");
    let session = attached["sessionId"].as_str().expect("session").to_owned();

    let evaluated = client
        .call(
            "Runtime.evaluate",
            &json!({"expression": "1 + 1", "returnByValue": true}),
            Some(&session),
        )
        .expect("eval");
    assert_eq!(evaluated["result"]["value"].as_f64(), Some(2.0));

    let null_value = client
        .call(
            "Runtime.evaluate",
            &json!({"expression": "null", "returnByValue": true}),
            Some(&session),
        )
        .expect("null");
    assert_eq!(null_value["result"]["subtype"], json!("null"));
    assert_eq!(null_value["result"]["value"], json!(null));

    let undefined_value = client
        .call(
            "Runtime.evaluate",
            &json!({"expression": "undefined", "returnByValue": true}),
            Some(&session),
        )
        .expect("undefined");
    assert_eq!(undefined_value["result"]["type"], json!("undefined"));
    assert!(undefined_value["result"].get("subtype").is_none());

    let primitive = client
        .call(
            "Runtime.evaluate",
            &json!({"expression": "1 + 1"}),
            Some(&session),
        )
        .expect("primitive");
    assert_eq!(primitive["result"]["value"].as_f64(), Some(2.0));
    assert!(
        primitive["result"].get("objectId").is_none(),
        "primitive must not carry an objectId"
    );

    let object = client
        .call(
            "Runtime.evaluate",
            &json!({"expression": "({a: 1})"}),
            Some(&session),
        )
        .expect("object");
    assert!(
        object["result"]["objectId"].is_string(),
        "objects come back as handles"
    );
    assert!(object["result"].get("value").is_none());

    let missing = client.call("Foo.bar", &json!({}), None);
    let err = missing.expect_err("method-not-found");
    assert!(err.to_string().contains("wasn't found"), "{err}");

    client
        .call("Target.closeTarget", &json!({"targetId": target_id}), None)
        .expect("close");

    let bad = client.call("Target.createTarget", &json!({"url": "notaurl"}), None);
    assert!(bad.is_err(), "invalid createTarget url");
}

#[test]
fn browser_session_routes_commands_and_events() {
    let (_fixture, mut client) = start();

    let attached = client
        .call("Target.attachToBrowserTarget", &json!({}), None)
        .expect("attach to browser target");
    let session = attached["sessionId"]
        .as_str()
        .expect("browser session")
        .to_owned();

    let version = client
        .call("Browser.getVersion", &json!({}), Some(&session))
        .expect("browser session command");
    let identity = net::Identity::default();
    assert_eq!(version["product"], json!(identity.product));
    assert_eq!(version["userAgent"], json!(identity.user_agent.as_str()));

    client
        .call(
            "Target.setAutoAttach",
            &json!({
                "autoAttach": true,
                "waitForDebuggerOnStart": true,
                "flatten": true,
            }),
            Some(&session),
        )
        .expect("auto attach from browser session");

    let attached_event = loop {
        match client
            .read_event(Duration::from_secs(2))
            .expect("read event")
        {
            cdp::ClientEvent::Event(event)
                if event["method"] == json!("Target.attachedToTarget") =>
            {
                break event;
            }
            cdp::ClientEvent::Event(_) | cdp::ClientEvent::Idle => {}
            cdp::ClientEvent::Closed => panic!("cdp connection closed before auto attach"),
        }
    };
    assert_eq!(
        attached_event["sessionId"],
        json!(session),
        "browser-session events must carry the browser session id"
    );
}

#[test]
fn get_properties_reports_descriptors_and_releases_groups() {
    let (_fixture, mut client) = start();
    let target_id = create_target(&mut client, "about:blank");
    let session = attach_target(&mut client, &target_id);

    let object = client
        .call(
            "Runtime.evaluate",
            &json!({
                "expression": "({ a: 1, get b() { throw new Error('getter ran'); }, [Symbol.for('s')]: 2 })",
                "objectGroup": "props",
            }),
            Some(&session),
        )
        .expect("evaluate object");
    let object_id = object["result"]["objectId"]
        .as_str()
        .expect("object handle")
        .to_owned();

    let properties = client
        .call(
            "Runtime.getProperties",
            &json!({
                "objectId": object_id,
                "ownProperties": true,
                "generatePreview": true,
                "objectGroup": "props",
            }),
            Some(&session),
        )
        .expect("getProperties");
    let descriptors = properties["result"].as_array().expect("descriptors");
    let a = descriptors
        .iter()
        .find(|entry| entry["name"] == json!("a"))
        .expect("a descriptor");
    assert_eq!(a["value"]["value"], json!(1));
    let b = descriptors
        .iter()
        .find(|entry| entry["name"] == json!("b"))
        .expect("b accessor");
    assert!(b["get"]["objectId"].is_string());
    assert!(
        b.get("value").is_none(),
        "accessor must not invoke its getter"
    );
    assert_eq!(
        properties["internalProperties"][0]["name"],
        json!("[[Prototype]]")
    );

    client
        .call(
            "Runtime.releaseObjectGroup",
            &json!({"objectGroup": "props"}),
            Some(&session),
        )
        .expect("release group");
    let missing = client
        .call(
            "Runtime.getProperties",
            &json!({"objectId": object_id, "ownProperties": true}),
            Some(&session),
        )
        .expect_err("released handle");
    assert!(
        missing
            .to_string()
            .contains("Could not find object with given id"),
        "{missing}"
    );
}

#[test]
fn clear_browser_cookies_deletes_page_cookies_from_both_target_kinds() {
    let server = TestServer::start(
        vec![("/", ok("text/html", b"<!doctype html><p>hi</p>"))],
        None,
    );
    let server_addr = server.address();

    let (_fixture, mut client) = start();
    let session = crate::fixture::load_page(
        &mut client,
        &format!("http://{server_addr}/"),
        Duration::from_secs(10),
    );

    let set_cookie = "document.cookie = 'a=1; path=/'";
    let read_cookie = "document.cookie";

    evaluate(&mut client, &session, set_cookie);
    assert_eq!(evaluate(&mut client, &session, read_cookie), json!("a=1"));
    client
        .call("Network.clearBrowserCookies", &json!({}), None)
        .expect("clear cookies from the root browser target");
    assert_eq!(
        evaluate(&mut client, &session, read_cookie),
        json!(""),
        "root clear must delete the page's cookies"
    );

    evaluate(&mut client, &session, set_cookie);
    assert_eq!(evaluate(&mut client, &session, read_cookie), json!("a=1"));
    client
        .call("Network.clearBrowserCookies", &json!({}), Some(&session))
        .expect("clear cookies from a page session");
    assert_eq!(
        evaluate(&mut client, &session, read_cookie),
        json!(""),
        "page-session clear must delete the page's cookies"
    );
}

// https://httpwg.org/http-extensions/draft-ietf-httpbis-rfc6265bis.html#name-same-site-requests
#[test]
fn page_navigate_from_a_fresh_tab_is_same_site_for_cookies() {
    let server = TestServer::start(
        vec![
            ("/", ok("text/html", b"<!doctype html><p>first</p>")),
            ("/again", ok("text/html", b"<!doctype html><p>again</p>")),
        ],
        None,
    );
    let origin = format!("http://{}/", server.address());
    let (_fixture, mut client) = start();
    let session = load_page(&mut client, &origin, Duration::from_secs(10));
    evaluate(
        &mut client,
        &session,
        "document.cookie = 'sid=1; SameSite=Strict; Path=/'",
    );
    assert_eq!(
        evaluate(&mut client, &session, "document.cookie"),
        json!("sid=1")
    );

    load_page(
        &mut client,
        &format!("{origin}again"),
        Duration::from_secs(10),
    );
    let head = server.wait("/again").to_ascii_lowercase();
    assert!(
        head.contains("cookie: sid=1"),
        "a browser-initiated navigation is same-site for cookies: {head}"
    );
    assert!(head.contains("sec-fetch-site: none"), "{head}");
}

#[test]
fn navigate_to_history_entry_takes_the_entry_id() {
    let server = TestServer::start(
        vec![
            ("/one", ok("text/html", b"<!doctype html><p>one</p>")),
            ("/two", ok("text/html", b"<!doctype html><p>two</p>")),
        ],
        None,
    );
    let origin = format!("http://{}/", server.address());
    let (_fixture, mut client) = start();
    let session = load_page(
        &mut client,
        &format!("{origin}one"),
        Duration::from_secs(10),
    );
    client
        .call(
            "Page.navigate",
            &json!({"url": format!("{origin}two")}),
            Some(&session),
        )
        .expect("navigate");
    server.wait("/two");
    crate::fixture::wait_for_load(&mut client, &session, Duration::from_secs(10));

    let history = client
        .call("Page.getNavigationHistory", &json!({}), Some(&session))
        .expect("history");
    assert_eq!(history["currentIndex"], json!(1));
    let first = history["entries"]
        .as_array()
        .expect("entries")
        .iter()
        .find(|entry| entry["url"] == json!(format!("{origin}one")))
        .expect("first entry")["id"]
        .as_u64()
        .expect("entry id");

    client
        .call(
            "Page.navigateToHistoryEntry",
            &json!({"entryId": first}),
            Some(&session),
        )
        .expect("traverse to the first entry");
    crate::fixture::poll_until("the first document", || {
        (evaluate(
            &mut client,
            &session,
            "[document.body?.textContent, document.readyState]",
        ) == json!(["one", "complete"]))
        .then_some(())
    });
    assert_eq!(
        server.history("/one").len(),
        1,
        "a traversal shows the stored response"
    );
    let after = client
        .call("Page.getNavigationHistory", &json!({}), Some(&session))
        .expect("history after");
    assert_eq!(after["currentIndex"], json!(0));

    let unknown = client.call(
        "Page.navigateToHistoryEntry",
        &json!({"entryId": 9999}),
        Some(&session),
    );
    let error = unknown.expect_err("an unknown entry id is refused");
    assert!(
        error.to_string().contains("unknown history entry"),
        "{error}"
    );
}

fn http_get(addr: std::net::SocketAddr, path: &str) -> (u16, String) {
    http_request(addr, "GET", path)
}

fn http_request(addr: std::net::SocketAddr, method: &str, path: &str) -> (u16, String) {
    let mut stream = TcpStream::connect(addr).expect("http connect");
    let request = format!("{method} {path} HTTP/1.1\r\nHost: {addr}\r\nConnection: close\r\n\r\n");
    stream.write_all(request.as_bytes()).expect("http write");
    let mut buf = Vec::new();
    stream.read_to_end(&mut buf).expect("http read");
    let text = String::from_utf8_lossy(&buf);
    let status = text
        .split_whitespace()
        .nth(1)
        .and_then(|value| value.parse::<u16>().ok())
        .unwrap_or(0);
    let body = text
        .split("\r\n\r\n")
        .nth(1)
        .unwrap_or("")
        .trim()
        .to_owned();
    (status, body)
}

fn json_new(addr: std::net::SocketAddr, method: &str, query: &str) -> (u16, String) {
    let path = if query.is_empty() {
        "/json/new".to_owned()
    } else {
        format!("/json/new?{query}")
    };
    http_request(addr, method, &path)
}

fn json_new_ok(addr: std::net::SocketAddr, query: &str) -> (String, Value) {
    let (status, body) = json_new(addr, "PUT", query);
    assert_eq!(status, 200, "{body}");
    let created: Value = serde_json::from_str(&body).expect("new target json");
    let id = created["id"].as_str().expect("new target id").to_owned();
    (id, created)
}

fn wait_for_page_value(addr: std::net::SocketAddr, id: &str, expression: &str, expected: &Value) {
    let mut page =
        cdp::Client::connect_path(addr, &format!("/devtools/page/{id}")).expect("page ws");
    poll_until(&format!("page {id} to report {expression}"), || {
        let reply = page
            .call(
                "Runtime.evaluate",
                &json!({"expression": expression, "returnByValue": true}),
                None,
            )
            .ok()?;
        (&reply["result"]["value"] == expected).then_some(())
    });
}

#[test]
fn json_discovery_page_socket_close_target_and_browser_close() {
    let (fixture, mut client) = start();
    let addr = fixture.endpoint();
    let target_id = create_target(&mut client, "about:blank");

    let (status, version) = http_get(addr, "/json/version");
    assert_eq!(status, 200);
    let (slash_status, _) = http_get(addr, "/json/version/");
    assert_eq!(slash_status, 200, "legacy clients append a trailing slash");
    let version: serde_json::Value = serde_json::from_str(&version).expect("version json");
    assert_eq!(version["Browser"], json!(net::Identity::default().product));
    assert_eq!(
        version["webSocketDebuggerUrl"],
        json!(format!("ws://{addr}/devtools/browser"))
    );

    let (status, list) = http_get(addr, "/json/list");
    assert_eq!(status, 200);
    let list: serde_json::Value = serde_json::from_str(&list).expect("list json");
    let entry = list
        .as_array()
        .and_then(|items| items.iter().find(|item| item["id"] == json!(target_id)))
        .expect("created target in discovery");
    let page_url = entry["webSocketDebuggerUrl"].as_str().expect("page ws");
    assert!(
        page_url.ends_with(&format!("/devtools/page/{target_id}")),
        "{page_url}"
    );

    let mut page_client =
        cdp::Client::connect_path(addr, &format!("/devtools/page/{target_id}")).expect("page ws");
    let evaluated = page_client
        .call(
            "Runtime.evaluate",
            &json!({"expression": "1+1", "returnByValue": true}),
            None,
        )
        .expect("page eval");
    assert_eq!(evaluated["result"]["value"].as_f64(), Some(2.0));

    let missing_page = cdp::Client::connect_path(addr, "/devtools/page/not-a-number");
    assert!(missing_page.is_err(), "invalid page path must not upgrade");
    let unknown_path = cdp::Client::connect_path(addr, "/foo");
    assert!(
        unknown_path.is_err(),
        "unknown upgrade path must not become browser"
    );

    let unflat = client.call(
        "Target.attachToTarget",
        &json!({"targetId": target_id}),
        None,
    );
    let err = unflat.expect_err("flatten required");
    assert!(err.to_string().contains("flatten"), "{err}");

    let session = attach_target(&mut client, &target_id);
    client
        .call("Target.closeTarget", &json!({"targetId": target_id}), None)
        .expect("close target");
    let after_close = client.call(
        "Runtime.evaluate",
        &json!({"expression": "1"}),
        Some(&session),
    );
    let err = after_close.expect_err("closed session");
    assert!(
        err.to_string().contains("unknown session") || err.to_string().contains("stopped"),
        "{err}"
    );

    client
        .call("Browser.close", &json!({}), None)
        .expect("browser close");
    let after_browser = client.call("Browser.getVersion", &json!({}), None);
    assert!(after_browser.is_err(), "getVersion after Browser.close");
}

#[test]
fn json_new_opens_a_page_that_loads_and_appears_in_the_list() {
    let (fixture, _client) = start();
    let addr = fixture.endpoint();
    let server = TestServer::start(
        vec![(
            "/",
            ok("text/html", b"<!doctype html><title>opened</title>loaded"),
        )],
        None,
    );
    let url = format!("http://{}/", server.address());
    let (id, created) = json_new_ok(addr, &url);
    assert_eq!(created["type"], json!("page"));
    assert_eq!(created["url"], json!(url));
    assert_eq!(
        created["webSocketDebuggerUrl"],
        json!(format!("ws://{addr}/devtools/page/{id}"))
    );
    server.wait("/");
    wait_for_page_value(addr, &id, "document.title", &json!("opened"));

    let (status, list) = http_get(addr, "/json/list");
    assert_eq!(status, 200);
    let list: Value = serde_json::from_str(&list).expect("list json");
    let entry = list
        .as_array()
        .and_then(|items| items.iter().find(|item| item["id"] == json!(id)))
        .expect("new target in discovery");
    assert_eq!(entry["url"], json!(url));
}

#[test]
fn json_new_without_a_query_opens_about_blank() {
    let (fixture, _client) = start();
    let addr = fixture.endpoint();
    let (id, created) = json_new_ok(addr, "");
    assert_eq!(created["url"], json!("about:blank"));

    let (status, list) = http_get(addr, "/json/list");
    assert_eq!(status, 200);
    let list: Value = serde_json::from_str(&list).expect("list json");
    let entry = list
        .as_array()
        .and_then(|items| items.iter().find(|item| item["id"] == json!(id)))
        .expect("blank target in discovery");
    assert_eq!(entry["url"], json!("about:blank"));
}

#[test]
fn json_new_rejects_get() {
    let (fixture, _client) = start();
    let (status, body) = json_new(fixture.endpoint(), "GET", "");
    assert_eq!(status, 405);
    assert_eq!(
        body,
        "Using unsafe HTTP verb GET to invoke /json/new. This action supports only PUT verb."
    );
}

#[test]
fn json_new_unescapes_a_fragment() {
    let (fixture, _client) = start();
    let addr = fixture.endpoint();
    let server = TestServer::start(
        vec![(
            "/",
            ok("text/html", b"<!doctype html><title>fragment</title>"),
        )],
        None,
    );
    let url = format!("http://{}/#fragment", server.address());
    let escaped = url.replace('#', "%23");
    let (id, created) = json_new_ok(addr, &escaped);
    assert_eq!(created["url"], json!(url));
    server.wait("/");
    wait_for_page_value(addr, &id, "location.hash", &json!("#fragment"));
}

#[test]
fn dom_outer_html_serializes_elements_and_documents() {
    let (_fixture, mut client) = start();
    let server = TestServer::start(
        vec![(
            "/",
            ok(
                "text/html",
                b"<!doctype html><html><body><p id=\"x\" class=\"a\">hi</p></body></html>",
            ),
        )],
        None,
    );
    let server_addr = server.address();
    let session = crate::fixture::load_page(
        &mut client,
        &format!("http://{server_addr}/"),
        Duration::from_secs(10),
    );

    let document = client
        .call("DOM.getDocument", &json!({}), Some(&session))
        .expect("document");
    let root = document["root"]["nodeId"].as_u64().expect("root id");
    let found = client
        .call(
            "DOM.querySelector",
            &json!({"nodeId": root, "selector": "p"}),
            Some(&session),
        )
        .expect("query");
    let paragraph = found["nodeId"].as_u64().expect("paragraph id");

    let element = client
        .call(
            "DOM.getOuterHTML",
            &json!({"nodeId": paragraph}),
            Some(&session),
        )
        .expect("element outerHTML");
    assert_eq!(
        element,
        json!({"outerHTML": "<p id=\"x\" class=\"a\">hi</p>"})
    );

    let whole = client
        .call("DOM.getOuterHTML", &json!({"nodeId": root}), Some(&session))
        .expect("document outerHTML");
    let html = whole["outerHTML"].as_str().expect("document html");
    assert!(html.contains("<p id=\"x\" class=\"a\">hi</p>"), "{html}");

    let unknown = client
        .call(
            "DOM.getOuterHTML",
            &json!({"nodeId": 999_999}),
            Some(&session),
        )
        .expect_err("unknown node");
    assert!(
        unknown
            .to_string()
            .contains("Could not find node with given id"),
        "{unknown}"
    );
}

#[test]
fn dom_attributes_require_an_element_and_an_identifier() {
    let (_fixture, mut client) = start();
    let server = TestServer::start(
        vec![(
            "/",
            ok(
                "text/html",
                b"<!doctype html><html><body><p id=\"x\" class=\"a\">hi</p></body></html>",
            ),
        )],
        None,
    );
    let server_addr = server.address();
    let session = crate::fixture::load_page(
        &mut client,
        &format!("http://{server_addr}/"),
        Duration::from_secs(10),
    );

    let document = client
        .call("DOM.getDocument", &json!({}), Some(&session))
        .expect("document");
    let root = document["root"]["nodeId"].as_u64().expect("root id");
    let found = client
        .call(
            "DOM.querySelector",
            &json!({"nodeId": root, "selector": "p"}),
            Some(&session),
        )
        .expect("query");
    let paragraph = found["nodeId"].as_u64().expect("paragraph id");

    let attributes = client
        .call(
            "DOM.getAttributes",
            &json!({"nodeId": paragraph}),
            Some(&session),
        )
        .expect("attributes");
    assert_eq!(attributes, json!({"attributes": ["id", "x", "class", "a"]}));

    let document_error = client
        .call(
            "DOM.getAttributes",
            &json!({"nodeId": root}),
            Some(&session),
        )
        .expect_err("document has no attributes");
    assert!(
        document_error
            .to_string()
            .contains("Node is not an Element"),
        "{document_error}"
    );

    // https://chromedevtools.github.io/devtools-protocol/tot/DOM/#method-getAttributes — nodeId is required
    let missing = client
        .call("DOM.getAttributes", &json!({}), Some(&session))
        .expect_err("missing identifier");
    assert!(
        missing.to_string().contains(r#""code":-32602"#) && missing.to_string().contains("nodeId"),
        "{missing}"
    );

    let unknown = client
        .call(
            "DOM.getAttributes",
            &json!({"nodeId": 999_999}),
            Some(&session),
        )
        .expect_err("unknown node");
    assert!(
        unknown
            .to_string()
            .contains("Could not find node with given id"),
        "{unknown}"
    );
}

#[test]
fn dom_inspector_methods_reject_a_zero_or_absent_node_id() {
    let (_fixture, mut client) = start();
    let server = TestServer::start(
        vec![(
            "/",
            ok(
                "text/html",
                b"<!doctype html><html><body><p id=\"x\">hi</p></body></html>",
            ),
        )],
        None,
    );
    let server_addr = server.address();
    let session = crate::fixture::load_page(
        &mut client,
        &format!("http://{server_addr}/"),
        Duration::from_secs(10),
    );

    let document = client
        .call("DOM.getDocument", &json!({}), Some(&session))
        .expect("document");
    let root = document["root"]["nodeId"].as_u64().expect("root id");

    let no_match = client
        .call(
            "DOM.querySelector",
            &json!({"nodeId": root, "selector": "#missing"}),
            Some(&session),
        )
        .expect("query without a match");
    assert_eq!(no_match, json!({"nodeId": 0}));

    for method in [
        "DOM.describeNode",
        "DOM.getBoxModel",
        "DOM.getContentQuads",
        "DOM.getOuterHTML",
    ] {
        let zero = client
            .call(method, &json!({"nodeId": 0}), Some(&session))
            .expect_err(method);
        assert!(
            zero.to_string()
                .contains("Could not find node with given id"),
            "{method}: {zero}"
        );

        let backend_zero = client
            .call(method, &json!({"backendNodeId": 0}), Some(&session))
            .expect_err(method);
        assert!(
            backend_zero
                .to_string()
                .contains("Could not find node with given id"),
            "{method}: {backend_zero}"
        );

        let absent = client
            .call(method, &json!({}), Some(&session))
            .expect_err(method);
        assert!(
            absent
                .to_string()
                .contains("Either nodeId, backendNodeId or objectId must be specified"),
            "{method}: {absent}"
        );
    }
}

#[test]
fn dom_inspector_methods_accept_a_valid_node_id() {
    let (_fixture, mut client) = start();
    let server = TestServer::start(
        vec![(
            "/",
            ok(
                "text/html",
                b"<!doctype html><html><body><p id=\"x\">hi</p></body></html>",
            ),
        )],
        None,
    );
    let server_addr = server.address();
    let session = crate::fixture::load_page(
        &mut client,
        &format!("http://{server_addr}/"),
        Duration::from_secs(10),
    );

    let document = client
        .call("DOM.getDocument", &json!({}), Some(&session))
        .expect("document");
    let root = document["root"]["nodeId"].as_u64().expect("root id");
    let found = client
        .call(
            "DOM.querySelector",
            &json!({"nodeId": root, "selector": "p"}),
            Some(&session),
        )
        .expect("query");
    let paragraph = found["nodeId"].as_u64().expect("paragraph id");

    let described = client
        .call(
            "DOM.describeNode",
            &json!({"nodeId": paragraph}),
            Some(&session),
        )
        .expect("describe element");
    assert_eq!(described["node"]["nodeName"], json!("P"));
    assert_eq!(described["node"]["attributes"], json!(["id", "x"]));

    let described_root = client
        .call("DOM.describeNode", &json!({"nodeId": root}), Some(&session))
        .expect("describe document");
    assert_eq!(described_root["node"]["nodeType"], json!(9));

    let model = client
        .call(
            "DOM.getBoxModel",
            &json!({"nodeId": paragraph}),
            Some(&session),
        )
        .expect("box model");
    assert!(
        model["model"]["width"]
            .as_i64()
            .is_some_and(|width| width > 0),
        "{model}"
    );
    assert!(
        model["model"]["height"]
            .as_i64()
            .is_some_and(|height| height > 0),
        "{model}"
    );

    let quads = client
        .call(
            "DOM.getContentQuads",
            &json!({"nodeId": paragraph}),
            Some(&session),
        )
        .expect("content quads");
    let quad = quads["quads"][0].as_array().expect("one quad");
    let right = quad[2].as_f64().expect("right edge");
    let left = quad[0].as_f64().expect("left edge");
    assert!(right > left, "{quads}");

    let element = client
        .call(
            "DOM.getOuterHTML",
            &json!({"nodeId": paragraph}),
            Some(&session),
        )
        .expect("element outerHTML");
    assert_eq!(element, json!({"outerHTML": "<p id=\"x\">hi</p>"}));

    let whole = client
        .call("DOM.getOuterHTML", &json!({"nodeId": root}), Some(&session))
        .expect("document outerHTML");
    let html = whole["outerHTML"].as_str().expect("document html");
    assert!(html.contains("<p id=\"x\">hi</p>"), "{html}");
}

#[test]
fn dom_resolve_node_returns_an_object_id_runtime_can_use() {
    let (_fixture, mut client) = start();
    let server = TestServer::start(
        vec![(
            "/",
            ok(
                "text/html",
                b"<!doctype html><html><body><p id=\"x\">hi</p></body></html>",
            ),
        )],
        None,
    );
    let server_addr = server.address();
    let session = crate::fixture::load_page(
        &mut client,
        &format!("http://{server_addr}/"),
        Duration::from_secs(10),
    );

    let document = client
        .call("DOM.getDocument", &json!({}), Some(&session))
        .expect("document");
    let root = document["root"]["nodeId"].as_u64().expect("root id");
    let found = client
        .call(
            "DOM.querySelector",
            &json!({"nodeId": root, "selector": "p"}),
            Some(&session),
        )
        .expect("query");
    let paragraph = found["nodeId"].as_u64().expect("paragraph id");

    let resolved = client
        .call(
            "DOM.resolveNode",
            &json!({"nodeId": paragraph}),
            Some(&session),
        )
        .expect("resolve");
    assert_eq!(resolved["object"]["subtype"], json!("node"));
    assert_eq!(resolved["object"]["description"], json!("P"));
    let object_id = resolved["object"]["objectId"]
        .as_str()
        .expect("object id")
        .to_owned();

    let evaluated = client
        .call(
            "Runtime.callFunctionOn",
            &json!({
                "objectId": object_id,
                "functionDeclaration": "function() { return this.tagName; }",
                "returnByValue": true,
            }),
            Some(&session),
        )
        .expect("call");
    assert_eq!(evaluated["result"]["value"], json!("P"));

    let again = client
        .call(
            "DOM.resolveNode",
            &json!({"nodeId": paragraph}),
            Some(&session),
        )
        .expect("resolve again");
    assert_eq!(again["object"]["objectId"], resolved["object"]["objectId"]);
}

// https://chromedevtools.github.io/devtools-protocol/tot/DOM/#method-getNodeForLocation
#[test]
fn dom_node_for_location_names_the_hit_element_and_its_frame() {
    let (_fixture, mut client) = start();
    let server = TestServer::start(
        vec![(
            "/",
            ok(
                "text/html",
                b"<!doctype html><html><body style=\"margin:0\"><a id=\"link\" href=\"/next\" style=\"display:block;width:200px;height:40px\">new</a></body></html>",
            ),
        )],
        None,
    );
    let server_addr = server.address();
    let session = crate::fixture::load_page(
        &mut client,
        &format!("http://{server_addr}/"),
        Duration::from_secs(10),
    );

    let tree = client
        .call("Page.getFrameTree", &json!({}), Some(&session))
        .expect("frame tree");
    let main_frame = tree["frameTree"]["frame"]["id"].clone();

    let hit = client
        .call(
            "DOM.getNodeForLocation",
            &json!({"x": 20, "y": 10}),
            Some(&session),
        )
        .expect("node for location");
    assert_eq!(hit["frameId"], main_frame);
    let backend = hit["backendNodeId"].as_u64().expect("backend node id");

    let resolved = client
        .call(
            "DOM.resolveNode",
            &json!({"backendNodeId": backend}),
            Some(&session),
        )
        .expect("resolve the hit node");
    let object_id = resolved["object"]["objectId"]
        .as_str()
        .expect("object id")
        .to_owned();
    let id = client
        .call(
            "Runtime.callFunctionOn",
            &json!({
                "objectId": object_id,
                "functionDeclaration": "function() { return this.id; }",
                "returnByValue": true,
            }),
            Some(&session),
        )
        .expect("read the hit element");
    assert_eq!(id["result"]["value"], json!("link"));

    let miss = client.call(
        "DOM.getNodeForLocation",
        &json!({"x": -10, "y": -10}),
        Some(&session),
    );
    assert!(
        miss.is_err(),
        "a point outside the page names no node: {miss:?}"
    );
}

#[test]
fn runtime_reports_console_calls_from_page_scripts() {
    let (_fixture, mut client) = start();

    let target_id = create_target(&mut client, "about:blank");
    let session = attach_target(&mut client, &target_id);

    client
        .call("Page.enable", &json!({}), Some(&session))
        .expect("page enable");
    client
        .call("Runtime.enable", &json!({}), Some(&session))
        .expect("runtime enable");
    client
        .call(
            "Runtime.evaluate",
            &json!({
                "expression": "console.debug('marker'); console.log(1, 'two'); 'done'",
                "returnByValue": true,
            }),
            Some(&session),
        )
        .expect("evaluate");

    let deadline = Instant::now() + Duration::from_secs(2);
    let mut seen = Vec::new();
    while Instant::now() < deadline {
        match client
            .read_event(Duration::from_millis(200))
            .expect("read event")
        {
            cdp::ClientEvent::Event(event) => {
                if event["method"] == json!("Runtime.consoleAPICalled") {
                    seen.push(event["params"].clone());
                    if seen.len() == 2 {
                        break;
                    }
                }
            }
            cdp::ClientEvent::Idle => {}
            cdp::ClientEvent::Closed => panic!("cdp connection closed before the console calls"),
        }
    }
    assert_eq!(seen.len(), 2, "two console calls, got {seen:?}");
    assert_eq!(seen[0]["type"], json!("debug"));
    assert_eq!(seen[0]["args"][0]["value"], json!("marker"));
    assert_eq!(seen[1]["type"], json!("log"));
    assert_eq!(seen[1]["args"][0]["value"], json!(1));
    assert_eq!(seen[1]["args"][1]["value"], json!("two"));
}

#[test]
fn document_open_announces_a_new_document_without_replacing_the_realm() {
    let (_fixture, mut client) = start();

    let target_id = create_target(&mut client, "about:blank");
    let session = attach_target(&mut client, &target_id);

    client
        .call("Page.enable", &json!({}), Some(&session))
        .expect("page enable");
    client
        .call("Runtime.enable", &json!({}), Some(&session))
        .expect("runtime enable");
    client
        .call(
            "Runtime.evaluate",
            &json!({
                "expression": "document.open(); document.write('<p>reopened</p>'); document.close(); 'reopened'",
                "returnByValue": true,
            }),
            Some(&session),
        )
        .expect("reopen");

    let deadline = Instant::now() + Duration::from_secs(2);
    let mut opened_frame = None;
    let mut loaded = false;
    let mut cleared = false;
    while Instant::now() < deadline {
        match client
            .read_event(Duration::from_millis(200))
            .expect("read event")
        {
            cdp::ClientEvent::Event(event) => match event["method"].as_str() {
                Some("Page.documentOpened") => {
                    opened_frame = Some(event["params"]["frame"].clone());
                }
                Some("Page.loadEventFired") => loaded = true,
                Some("Runtime.executionContextsCleared") => cleared = true,
                _ => {}
            },
            cdp::ClientEvent::Idle => {}
            cdp::ClientEvent::Closed => panic!("cdp connection closed during document.open"),
        }
        if opened_frame.is_some() && loaded {
            break;
        }
    }
    let frame = opened_frame.expect("Page.documentOpened after document.open");
    assert_eq!(frame["id"], json!(target_id));
    assert_eq!(frame["url"], json!("about:blank"));
    assert!(
        loaded,
        "document.close() fires Page.loadEventFired for the reopened document"
    );
    assert!(
        !cleared,
        "document.open keeps the realm, so no executionContextsCleared"
    );
}

#[test]
fn document_close_finishes_after_a_pending_blocking_script() {
    let script = TestServer::start(
        vec![(
            "/blocking.js",
            ok("text/javascript", b"window.__ran = true;"),
        )],
        None,
    );
    let (_fixture, mut client) = start();

    let target_id = create_target(&mut client, "about:blank");
    let session = attach_target(&mut client, &target_id);

    client
        .call("Page.enable", &json!({}), Some(&session))
        .expect("page enable");
    let expression = format!(
        "document.open(); document.write('<scr' + 'ipt src=\"http://{}/blocking.js\"></scr' + 'ipt>'); document.close();",
        script.address()
    );
    client
        .call(
            "Runtime.evaluate",
            &json!({"expression": expression, "returnByValue": true}),
            Some(&session),
        )
        .expect("reopen");

    let deadline = Instant::now() + Duration::from_secs(5);
    let mut loaded = false;
    while Instant::now() < deadline {
        match client
            .read_event(Duration::from_millis(200))
            .expect("read event")
        {
            cdp::ClientEvent::Event(event) => {
                if event["method"] == json!("Page.loadEventFired") {
                    loaded = true;
                    break;
                }
            }
            cdp::ClientEvent::Idle => {}
            cdp::ClientEvent::Closed => panic!("cdp connection closed during document.close"),
        }
    }
    assert!(
        loaded,
        "document.close() still finishes the document after its blocking script"
    );
    assert_eq!(evaluate(&mut client, &session, "window.__ran"), json!(true));
}

// https://w3c.github.io/FileAPI/#dfn-createObjectURL
// https://html.spec.whatwg.org/multipage/form-control-infrastructure.html#multipart-form-data
#[test]
fn an_isolated_world_creates_blob_urls_and_submits_multipart_forms() {
    let server = TestServer::start(
        vec![
            (
                "/",
                ok(
                    "text/html",
                    b"<!doctype html><form method=post enctype=multipart/form-data action=/submit>\
                      <input name=field value=text></form>",
                ),
            ),
            ("/submit", ok("text/html", b"<!doctype html>submitted")),
        ],
        None,
    );
    let (_fixture, mut client) = start();
    let target_id = create_target(&mut client, &format!("http://{}/", server.address()));
    let session = attach_target(&mut client, &target_id);
    poll_until("the form to be parsed", || {
        (evaluate(&mut client, &session, "document.forms.length") == json!(1)).then_some(())
    });
    let tree = client
        .call("Page.getFrameTree", &json!({}), Some(&session))
        .expect("frame tree");
    let world = client
        .call(
            "Page.createIsolatedWorld",
            &json!({"frameId": tree["frameTree"]["frame"]["id"], "worldName": "utility"}),
            Some(&session),
        )
        .expect("isolated world");
    let result = client
        .call(
            "Runtime.evaluate",
            &json!({
                "contextId": world["executionContextId"],
                "expression": "document.forms[0].submit(); URL.createObjectURL(new Blob(['x']))",
                "returnByValue": true,
            }),
            Some(&session),
        )
        .expect("evaluate in the isolated world");
    assert!(
        result["result"]["value"]
            .as_str()
            .is_some_and(|url| url.starts_with("blob:")),
        "{result}"
    );
    let head = server.wait("/submit");
    assert!(
        request_header(&head, "content-type")
            .is_some_and(|value| value.starts_with("multipart/form-data; boundary=")),
        "{head}"
    );
}

// https://chromedevtools.github.io/devtools-protocol/tot/Page/#method-createIsolatedWorld
#[test]
fn an_isolated_world_is_recreated_for_a_new_document() {
    let server = TestServer::start(
        vec![(
            "/",
            ok(
                "text/html",
                b"<!doctype html><title>second document</title>",
            ),
        )],
        None,
    );
    let (_fixture, mut client) = start();
    let target_id = create_target(&mut client, "about:blank");
    let session = attach_target(&mut client, &target_id);
    client
        .call("Page.enable", &json!({}), Some(&session))
        .expect("page enable");
    client
        .call("Runtime.enable", &json!({}), Some(&session))
        .expect("runtime enable");
    let tree = client
        .call("Page.getFrameTree", &json!({}), Some(&session))
        .expect("frame tree");
    let frame_id = tree["frameTree"]["frame"]["id"]
        .as_str()
        .expect("frame id")
        .to_owned();
    let first = client
        .call(
            "Page.createIsolatedWorld",
            &json!({"frameId": frame_id, "worldName": "utility", "grantUniversalAccess": true}),
            Some(&session),
        )
        .expect("isolated world");
    let first_id = first["executionContextId"]
        .as_u64()
        .expect("execution context id");

    client
        .call(
            "Page.navigate",
            &json!({"url": format!("http://{}/", server.address())}),
            Some(&session),
        )
        .expect("navigate");

    let deadline = Instant::now() + Duration::from_secs(5);
    let second_id = loop {
        match client
            .read_event(Duration::from_millis(500))
            .expect("read event")
        {
            cdp::ClientEvent::Event(event)
                if event["method"] == json!("Runtime.executionContextCreated")
                    && event["params"]["context"]["name"] == json!("utility")
                    && event["params"]["context"]["auxData"]["frameId"] == json!(frame_id) =>
            {
                let id = event["params"]["context"]["id"]
                    .as_u64()
                    .expect("context id");
                if id == first_id {
                    continue;
                }
                break id;
            }
            cdp::ClientEvent::Event(_) | cdp::ClientEvent::Idle => {}
            cdp::ClientEvent::Closed => {
                panic!("cdp connection closed before the isolated world was recreated");
            }
        }
        assert!(
            Instant::now() < deadline,
            "the isolated world was not recreated for the new document"
        );
    };

    let evaluated = client
        .call(
            "Runtime.evaluate",
            &json!({
                "expression": "document.title",
                "contextId": second_id,
                "returnByValue": true,
            }),
            Some(&session),
        )
        .expect("evaluate in the recreated world");
    assert_eq!(evaluated["result"]["value"], json!("second document"));
}

#[test]
fn capture_screenshot_tall_clip_with_display_none_descendant() {
    let (_fixture, mut client) = start();

    let target_id = create_target(&mut client, "about:blank");
    let session = attach_target(&mut client, &target_id);

    client
        .call(
            "Runtime.evaluate",
            &json!({
                "expression": "document.body.innerHTML = '<div style=\"height:50vh\"></div><div id=h style=\"display:none\"></div>'; getComputedStyle(document.body).height; document.getElementById('h').appendChild(document.createElement('span')); 'ready'",
                "returnByValue": true,
            }),
            Some(&session),
        )
        .expect("setup");

    let shot = client
        .call(
            "Page.captureScreenshot",
            &json!({
                "clip": { "x": 0, "y": 0, "width": 800, "height": 2000, "scale": 1 }
            }),
            Some(&session),
        )
        .expect("tall clip screenshot must not panic renderer");
    let data = shot["data"].as_str().expect("base64 png");
    assert_eq!(png_dimensions(&base64_decode(data)), (800, 2000));
}

#[test]
fn device_metrics_override_scales_the_screenshot() {
    let (_fixture, mut client) = start();
    let target_id = create_target(&mut client, "about:blank");
    let session = attach_target(&mut client, &target_id);

    client
        .call("Page.enable", &json!({}), Some(&session))
        .expect("page enable");
    client
        .call(
            "Emulation.setDeviceMetricsOverride",
            &json!({
                "width": 320,
                "height": 240,
                "deviceScaleFactor": 2,
                "mobile": false,
            }),
            Some(&session),
        )
        .expect("set device metrics");

    let probe = client
        .call(
            "Runtime.evaluate",
            &json!({
                "expression": "JSON.stringify({width: innerWidth, height: innerHeight, ratio: devicePixelRatio, resolution: matchMedia('(resolution: 2dppx)').matches})",
                "returnByValue": true,
            }),
            Some(&session),
        )
        .expect("evaluate");
    assert_eq!(
        probe["result"]["value"],
        json!(r#"{"width":320,"height":240,"ratio":2,"resolution":true}"#)
    );

    let shot = client
        .call("Page.captureScreenshot", &json!({}), Some(&session))
        .expect("screenshot");
    let data = shot["data"].as_str().expect("base64 png");
    assert_eq!(png_dimensions(&base64_decode(data)), (640, 480));

    let clipped = client
        .call(
            "Page.captureScreenshot",
            &json!({"clip": {"x": 10, "y": 5, "width": 20, "height": 15, "scale": 1}}),
            Some(&session),
        )
        .expect("clipped screenshot");
    let data = clipped["data"].as_str().expect("base64 png");
    assert_eq!(
        png_dimensions(&base64_decode(data)),
        (40, 30),
        "CDP clip rectangles stay in CSS pixels"
    );

    assert_device_metrics_survive_navigation(&mut client, &session);

    client
        .call(
            "Emulation.clearDeviceMetricsOverride",
            &json!({}),
            Some(&session),
        )
        .expect("clear device metrics");
    let restored = client
        .call(
            "Runtime.evaluate",
            &json!({
                "expression": "JSON.stringify({width: innerWidth, height: innerHeight, ratio: devicePixelRatio})",
                "returnByValue": true,
            }),
            Some(&session),
        )
        .expect("evaluate after clear");
    assert_eq!(
        restored["result"]["value"],
        json!(r#"{"width":800,"height":600,"ratio":1}"#)
    );
}

fn assert_device_metrics_survive_navigation(client: &mut cdp::Client, session: &str) {
    navigate_and_wait_load(
        client,
        session,
        "data:text/html,<title>scaled after navigation</title>",
    );
    let probe = client
        .call(
            "Runtime.evaluate",
            &json!({
                "expression": "JSON.stringify({width: innerWidth, ratio: devicePixelRatio})",
                "returnByValue": true,
            }),
            Some(session),
        )
        .expect("evaluate after navigation");
    assert_eq!(
        probe["result"]["value"],
        json!(r#"{"width":320,"ratio":2}"#),
        "the device metrics override must survive a navigation"
    );
}

// https://html.spec.whatwg.org/multipage/iframe-embed-object.html#the-iframe-element — an iframe's content document is painted in its content box, so a CDP screenshot contains the child's pixels.
#[test]
fn capture_screenshot_paints_a_srcdoc_iframe() {
    let (_fixture, mut client) = start();

    let target_id = create_target(&mut client, "about:blank");
    let session = attach_target(&mut client, &target_id);

    client
        .call(
            "Runtime.evaluate",
            &json!({
                "expression": "document.body.style.margin='0'; document.body.style.background='rgb(255,255,255)'; document.body.innerHTML=`<iframe style=\"border:10px solid rgb(255,255,0);width:200px;height:100px\" srcdoc=\"<!doctype html><body style='margin:0;background:rgb(200,0,0)'></body>\"></iframe>`; 'ready'",
                "returnByValue": true,
            }),
            Some(&session),
        )
        .expect("setup");

    let pixel = poll_until("the srcdoc document's red body", || {
        let shot = client
            .call("Page.captureScreenshot", &json!({}), Some(&session))
            .expect("screenshot");
        let data = shot["data"].as_str().expect("base64 png");
        let pixel = Screenshot::decode(data).pixel(100, 50);
        (pixel == [200, 0, 0, 255]).then_some(pixel)
    });
    assert_eq!(
        pixel,
        [200, 0, 0, 255],
        "the screenshot must contain the srcdoc document's red body"
    );

    client
        .call("Target.closeTarget", &json!({"targetId": target_id}), None)
        .expect("close target");
}

// https://chromedevtools.github.io/devtools-protocol/tot/Page/#method-navigate
#[test]
fn page_navigate_to_a_fragment_replies_immediately() {
    let server = TestServer::start(
        vec![(
            "/",
            ok("text/html", b"<!doctype html><div id=target>target</div>"),
        )],
        None,
    );
    let url = format!("http://{}/", server.address());
    let (_fixture, mut client, session) = open_page("tinybrowser-cdp-fragment", &url);

    let target = format!("{url}#target");
    let reply = client
        .call("Page.navigate", &json!({"url": target}), Some(&session))
        .expect("fragment navigation");
    assert!(
        reply["frameId"].is_string(),
        "a fragment navigation replies with a frame id: {reply}"
    );
    assert!(
        reply.get("loaderId").is_none(),
        "a fragment navigation has no loader: {reply}"
    );

    let probe = evaluate(
        &mut client,
        &session,
        "JSON.stringify({href: location.href, target: document.querySelector(':target')?.id ?? null})",
    );
    assert_eq!(
        probe,
        json!(format!(r#"{{"href":"{target}","target":"target"}}"#)),
        "the fragment URL and :target apply by the time Page.navigate replies"
    );
}

// https://chromedevtools.github.io/devtools-protocol/tot/Page/#method-navigate
#[test]
fn page_navigate_to_an_attachment_replies_aborted_without_waiting_for_the_timeout() {
    let stamp = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .expect("time")
        .as_nanos();
    let filename = format!("tinybrowser-cdp-download-{stamp}.txt");
    let server = TestServer::start(
        vec![(
            "/attachment",
            ok("text/plain", b"cdp download").header(
                "Content-Disposition",
                &format!("attachment; filename=\"{filename}\""),
            ),
        )],
        None,
    );
    let (_fixture, mut client, session) = open_page("tinybrowser-cdp-download", "about:blank");

    let started = Instant::now();
    let reply = client
        .call(
            "Page.navigate",
            &json!({"url": format!("http://{}/attachment", server.address())}),
            Some(&session),
        )
        .expect("navigate");
    assert_eq!(reply["errorText"], json!("net::ERR_ABORTED"), "{reply}");
    assert!(
        started.elapsed() < Duration::from_secs(5),
        "Page.navigate waited for its timeout: {:?}",
        started.elapsed()
    );

    let saved = std::env::temp_dir()
        .join("tinybrowser-downloads")
        .join(&filename);
    let partial = saved.with_file_name(format!("{filename}.part"));
    poll_until("the download to finish", || {
        (!partial.exists() && saved.exists()).then_some(())
    });
    assert_eq!(std::fs::read(&saved).expect("saved file"), b"cdp download");
    let _ = std::fs::remove_file(saved);
}

fn navigate_and_wait_load(client: &mut cdp::Client, session: &str, url: &str) {
    client
        .call("Page.navigate", &json!({"url": url}), Some(session))
        .expect("navigate");
    let deadline = Instant::now() + Duration::from_secs(3);
    while Instant::now() < deadline {
        match client
            .read_event(Duration::from_millis(200))
            .expect("read event")
        {
            cdp::ClientEvent::Event(event) if event["method"] == json!("Page.loadEventFired") => {
                return;
            }
            cdp::ClientEvent::Event(_) | cdp::ClientEvent::Idle => {}
            cdp::ClientEvent::Closed => panic!("cdp connection closed while loading {url}"),
        }
    }
    panic!("timed out waiting for Page.loadEventFired on {url}");
}

// https://html.spec.whatwg.org/multipage/document-lifecycle.html#completely-finish-loading
// https://html.spec.whatwg.org/multipage/browsing-the-web.html#url-and-history-update-steps
#[test]
fn a_page_that_pushes_a_state_in_its_load_handler_reports_its_load() {
    let server = TestServer::start(
        vec![(
            "/",
            ok(
                "text/html",
                b"<!doctype html><body onload=\"history.pushState(1, '', '/pushed')\">",
            ),
        )],
        None,
    );
    let (_fixture, mut client) = start();
    let (_target, session) = attach_enabled_target(&mut client);
    navigate_and_wait_load(
        &mut client,
        &session,
        &format!("http://{}/", server.address()),
    );
}

fn attach_enabled_target(client: &mut cdp::Client) -> (String, String) {
    let target_id = create_target(client, "about:blank");
    let session = attach_target(client, &target_id);
    client
        .call("Page.enable", &json!({}), Some(&session))
        .expect("page enable");
    client
        .call("Runtime.enable", &json!({}), Some(&session))
        .expect("runtime enable");
    (target_id, session)
}

// https://chromedevtools.github.io/devtools-protocol/tot/Runtime/#event-executionContextCreated
#[test]
fn cross_site_navigation_announces_the_new_context_before_frame_navigated() {
    let server = TestServer::start(
        vec![(
            "/",
            ok("text/html", b"<!doctype html><title>cross-site</title>"),
        )],
        None,
    );
    let port = server.address().port();
    let (_fixture, mut client) = start();
    let (target_id, session) = attach_enabled_target(&mut client);

    navigate_and_wait_load(&mut client, &session, &format!("http://127.0.0.1:{port}/"));

    let target_url = format!("http://localhost:{port}/");
    let target_origin = format!("http://localhost:{port}");
    client
        .call("Page.navigate", &json!({"url": target_url}), Some(&session))
        .expect("navigate");

    let deadline = Instant::now() + Duration::from_secs(5);
    let mut new_context = None;
    let mut navigated = false;
    let mut context_before_navigated = false;
    let mut cleared_after_navigated = false;
    let mut destroyed_after_navigated = false;
    while Instant::now() < deadline {
        let event = match client
            .read_event(Duration::from_millis(200))
            .expect("read event")
        {
            cdp::ClientEvent::Event(event) => event,
            cdp::ClientEvent::Idle => continue,
            cdp::ClientEvent::Closed => panic!("cdp connection closed during cross-site load"),
        };
        match event["method"].as_str() {
            Some("Page.frameNavigated")
                if !navigated && event["params"]["frame"]["url"] == json!(target_url) =>
            {
                navigated = true;
                context_before_navigated = new_context.is_some();
            }
            Some("Runtime.executionContextCreated") => {
                let context = &event["params"]["context"];
                if context["auxData"]["frameId"] == json!(target_id)
                    && context["auxData"]["isDefault"] == json!(true)
                    && context["origin"] == json!(target_origin)
                {
                    new_context = context["id"].as_u64();
                }
            }
            Some("Runtime.executionContextsCleared") if navigated => {
                cleared_after_navigated = true;
            }
            Some("Runtime.executionContextDestroyed")
                if navigated && event["params"]["executionContextId"].as_u64() == new_context =>
            {
                destroyed_after_navigated = true;
            }
            Some("Page.loadEventFired") if navigated => break,
            _ => {}
        }
    }

    let context_id = new_context.expect("the new main-world context was never announced");
    assert!(navigated, "no Page.frameNavigated for {target_url}");
    assert!(
        context_before_navigated,
        "Page.frameNavigated reached the client before the new main-world context, so a framenavigated handler evaluates in the context the navigation is about to destroy"
    );
    assert!(
        !cleared_after_navigated,
        "Runtime.executionContextsCleared arrived after Page.frameNavigated and destroyed the new document's context"
    );
    assert!(
        !destroyed_after_navigated,
        "Runtime.executionContextDestroyed arrived after Page.frameNavigated for the new context"
    );
    let evaluated = client
        .call(
            "Runtime.evaluate",
            &json!({
                "expression": "6 * 7",
                "contextId": context_id,
                "returnByValue": true,
            }),
            Some(&session),
        )
        .expect("evaluate in the announced context");
    assert_eq!(evaluated["result"]["value"], json!(42));
}

// https://chromedevtools.github.io/devtools-protocol/tot/Emulation/#method-setUserAgentOverride
// https://html.spec.whatwg.org/multipage/system-state.html#dom-navigator-useragent
#[test]
fn user_agent_override_updates_the_loaded_document() {
    let server = TestServer::start(
        vec![(
            "/",
            ok("text/html", b"<!doctype html><title>user agent</title>"),
        )],
        None,
    );
    let url = format!("http://{}/", server.address());
    let (_fixture, mut client, session) = open_page("tinybrowser-cdp-user-agent", &url);
    let default_user_agent = evaluate(&mut client, &session, "navigator.userAgent");
    let default_platform = evaluate(&mut client, &session, "navigator.platform");

    client
        .call(
            "Emulation.setUserAgentOverride",
            &json!({"userAgent": "live-agent/1.0", "platform": "LiveOS"}),
            Some(&session),
        )
        .expect("set user agent");
    assert_eq!(
        evaluate(&mut client, &session, "navigator.userAgent"),
        json!("live-agent/1.0"),
        "the loaded document reads the override without a reload"
    );
    assert_eq!(
        evaluate(&mut client, &session, "navigator.appVersion"),
        json!("live-agent/1.0")
    );
    assert_eq!(
        evaluate(&mut client, &session, "navigator.platform"),
        json!("LiveOS")
    );

    client
        .call(
            "Emulation.setUserAgentOverride",
            &json!({"userAgent": ""}),
            Some(&session),
        )
        .expect("clear user agent");
    assert_eq!(
        evaluate(&mut client, &session, "navigator.userAgent"),
        default_user_agent
    );
    assert_eq!(
        evaluate(&mut client, &session, "navigator.platform"),
        default_platform
    );

    client
        .call(
            "Network.setUserAgentOverride",
            &json!({"userAgent": "network-agent/2.0"}),
            Some(&session),
        )
        .expect("network set user agent");
    assert_eq!(
        evaluate(&mut client, &session, "navigator.userAgent"),
        json!("network-agent/2.0"),
        "Network.setUserAgentOverride reaches the loaded document too"
    );
    client
        .call(
            "Network.setUserAgentOverride",
            &json!({"userAgent": ""}),
            Some(&session),
        )
        .expect("network clear user agent");
    assert_eq!(
        evaluate(&mut client, &session, "navigator.userAgent"),
        default_user_agent
    );
}

// https://chromedevtools.github.io/devtools-protocol/tot/Emulation/#method-setTimezoneOverride
#[test]
fn time_zone_override_survives_a_cross_site_renderer_swap() {
    let server = TestServer::start(
        vec![("/", ok("text/html", b"<!doctype html><title>zone</title>"))],
        None,
    );
    let port = server.address().port();
    let (_fixture, mut client) = start();

    let target_id = create_target(&mut client, "about:blank");
    let session = attach_target(&mut client, &target_id);
    client
        .call("Page.enable", &json!({}), Some(&session))
        .expect("page enable");

    navigate_and_wait_load(&mut client, &session, &format!("http://127.0.0.1:{port}/"));
    client
        .call(
            "Emulation.setTimezoneOverride",
            &json!({"timezoneId": "Asia/Kathmandu"}),
            Some(&session),
        )
        .expect("set time zone");
    let probe = |client: &mut cdp::Client| {
        client
            .call(
                "Runtime.evaluate",
                &json!({
                    "expression": "new Date(Date.UTC(2024, 0, 1)).getTimezoneOffset() + ' ' + Intl.DateTimeFormat().resolvedOptions().timeZone",
                    "returnByValue": true,
                }),
                Some(&session),
            )
            .expect("evaluate")["result"]["value"]
            .clone()
    };
    assert_eq!(probe(&mut client), json!("-345 Asia/Kathmandu"));

    navigate_and_wait_load(&mut client, &session, &format!("http://localhost:{port}/"));
    assert_eq!(
        probe(&mut client),
        json!("-345 Asia/Kathmandu"),
        "the time zone override must reach the cross-site renderer"
    );

    client
        .call(
            "Emulation.setTimezoneOverride",
            &json!({"timezoneId": ""}),
            Some(&session),
        )
        .expect("clear time zone");
    navigate_and_wait_load(&mut client, &session, &format!("http://127.0.0.1:{port}/"));
    assert_ne!(
        probe(&mut client),
        json!("-345 Asia/Kathmandu"),
        "a cleared override must not come back with a new renderer"
    );
}

#[test]
fn renderer_crash_emits_target_crashed_and_recovers_on_navigate() {
    let server = TestServer::start(
        vec![("/", ok("text/html", b"<!doctype html><title>alive</title>"))],
        None,
    );
    let url = format!("http://{}/", server.address());
    let (mut fixture, mut client) = start();
    let daemon = fixture.children()[0].id();

    let target_id = create_target(&mut client, "about:blank");
    client
        .call(
            "Target.setDiscoverTargets",
            &json!({"discover": true}),
            None,
        )
        .expect("discover targets");
    let session = attach(&mut client, &target_id);

    navigate_and_wait_load(&mut client, &session, &url);
    assert_eq!(
        evaluate(&mut client, &session, "document.title"),
        json!("alive")
    );

    let mut observer = fixture.connect();
    let observing = attach_target(&mut observer, &target_id);
    let disabled = attach_target(&mut observer, &target_id);
    assert_eq!(
        observer
            .call("Inspector.enable", &json!({}), Some(&observing))
            .expect("enable"),
        json!({})
    );
    assert_eq!(
        observer
            .call("Inspector.disable", &json!({}), Some(&disabled))
            .expect("disable"),
        json!({})
    );

    kill_renderers(daemon);
    wait_for_crash_notices(&mut client, &session, &target_id);

    let mut late_observer = fixture.connect();
    let late = attach_target(&mut late_observer, &target_id);
    for attempt in ["first", "second"] {
        assert_eq!(
            late_observer
                .call("Inspector.enable", &json!({}), Some(&late))
                .unwrap_or_else(|error| panic!("enable {attempt}: {error}")),
            json!({})
        );
    }
    let late_events = collect_inspector_events(&mut late_observer);
    assert_inspector_events(&late_events, &[late.as_str()], &["Inspector.targetCrashed"]);

    let after_crash = client.call(
        "Runtime.evaluate",
        &json!({"expression": "1 + 1", "returnByValue": true}),
        Some(&session),
    );
    let crashed_text = match after_crash {
        Err(err) => err.to_string(),
        Ok(value) => value["exceptionDetails"]["text"]
            .as_str()
            .unwrap_or_default()
            .to_owned(),
    };
    assert!(
        crashed_text.contains("crashed"),
        "eval on crashed tab must report crash instead of silent about:blank: {crashed_text}"
    );

    navigate_and_wait_load(&mut client, &session, &url);
    assert_eq!(
        evaluate(&mut client, &session, "document.title"),
        json!("alive")
    );

    let recovery = [
        "Inspector.targetCrashed",
        "Inspector.targetReloadedAfterCrash",
    ];
    let events = collect_inspector_events(&mut observer);
    assert_inspector_events(&events, &[observing.as_str(), disabled.as_str()], &recovery);
    let events = collect_inspector_events(&mut late_observer);
    assert_inspector_events(
        &events,
        &[late.as_str()],
        &["Inspector.targetReloadedAfterCrash"],
    );
}

fn kill_renderers(daemon: u32) {
    let renderers = renderer_children(daemon);
    assert!(!renderers.is_empty(), "expected live renderer process");
    for pid in renderers {
        let status = std::process::Command::new("kill")
            .args(["-9", &pid.to_string()])
            .status()
            .expect("kill renderer");
        assert!(status.success(), "SIGKILL renderer {pid}");
    }
}

fn wait_for_crash_notices(client: &mut cdp::Client, session: &str, target_id: &str) {
    let deadline = Instant::now() + Duration::from_secs(3);
    let mut saw_inspector = false;
    let mut saw_target = false;
    while Instant::now() < deadline && !(saw_inspector && saw_target) {
        match client
            .read_event(Duration::from_millis(200))
            .expect("read event")
        {
            cdp::ClientEvent::Event(event) => match event["method"].as_str() {
                Some("Inspector.targetCrashed") if event["sessionId"] == json!(session) => {
                    saw_inspector = true;
                }
                Some("Target.targetCrashed") if event["params"]["targetId"] == json!(target_id) => {
                    saw_target = true;
                }
                _ => {}
            },
            cdp::ClientEvent::Idle => {}
            cdp::ClientEvent::Closed => panic!("cdp connection closed before the crash notices"),
        }
    }
    assert!(saw_inspector, "missing Inspector.targetCrashed");
    assert!(saw_target, "missing Target.targetCrashed");
}

fn collect_inspector_events(observer: &mut cdp::Client) -> Vec<Value> {
    let mut events = Vec::new();
    loop {
        match observer
            .read_event(Duration::from_millis(200))
            .expect("read observer")
        {
            cdp::ClientEvent::Event(event) => {
                if event["method"]
                    .as_str()
                    .is_some_and(|method| method.starts_with("Inspector."))
                {
                    events.push(event);
                }
            }
            cdp::ClientEvent::Idle => return events,
            cdp::ClientEvent::Closed => panic!("cdp connection closed before the Inspector events"),
        }
    }
}

fn assert_inspector_events(events: &[Value], sessions: &[&str], expected: &[&str]) {
    for id in sessions {
        let actual: Vec<Value> = events
            .iter()
            .filter(|event| event["sessionId"] == json!(id))
            .cloned()
            .collect();
        let expected: Vec<Value> = expected
            .iter()
            .map(|method| json!({"sessionId": id, "method": method, "params": {}}))
            .collect();
        assert_eq!(actual, expected, "unexpected Inspector events for {id}");
    }
    assert_eq!(
        events.len(),
        sessions.len() * expected.len(),
        "unexpected number of Inspector events"
    );
}

// https://chromedevtools.github.io/devtools-protocol/tot/Runtime/#event-executionContextCreated
#[test]
fn each_frame_reports_its_own_execution_context() {
    let server = TestServer::start(
        vec![
            (
                "/",
                ok(
                    "text/html",
                    b"<!doctype html><iframe src=\"/child\"></iframe>",
                ),
            ),
            (
                "/child",
                ok(
                    "text/html",
                    b"<!doctype html><script>window.childValue = 'from-child';</script>",
                ),
            ),
        ],
        None,
    );
    let (_fixture, mut client) = start();
    let session = crate::fixture::load_page(
        &mut client,
        &format!("http://{}/", server.address()),
        Duration::from_secs(10),
    );
    client
        .call("Runtime.enable", &json!({}), Some(&session))
        .expect("runtime enable");

    let tree = client
        .call("Page.getFrameTree", &json!({}), Some(&session))
        .expect("frame tree");
    let main_frame_id = tree["frameTree"]["frame"]["id"]
        .as_str()
        .expect("main frame id");
    let child_frame_id = tree["frameTree"]["childFrames"][0]["frame"]["id"]
        .as_str()
        .expect("child frame id")
        .to_owned();
    assert!(
        child_frame_id.starts_with(&format!("{main_frame_id}.")),
        "a child frame id is scoped to its tab: {child_frame_id}"
    );

    let deadline = Instant::now() + Duration::from_secs(5);
    let child_context = loop {
        match client
            .read_event(Duration::from_millis(500))
            .expect("read event")
        {
            cdp::ClientEvent::Event(event)
                if event["method"] == json!("Runtime.executionContextCreated")
                    && event["params"]["context"]["auxData"]["frameId"]
                        == json!(child_frame_id) =>
            {
                break event["params"]["context"]["id"]
                    .as_u64()
                    .expect("context id");
            }
            cdp::ClientEvent::Event(_) | cdp::ClientEvent::Idle => {}
            cdp::ClientEvent::Closed => {
                panic!("cdp connection closed before the child frame reported a context");
            }
        }
        assert!(
            Instant::now() < deadline,
            "the child frame never reported an execution context"
        );
    };

    let evaluated = client
        .call(
            "Runtime.evaluate",
            &json!({
                "expression": "window.childValue",
                "contextId": child_context,
                "returnByValue": true,
            }),
            Some(&session),
        )
        .expect("evaluate in the child frame");
    assert_eq!(evaluated["result"]["value"], json!("from-child"));

    let main = client
        .call(
            "Runtime.evaluate",
            &json!({
                "expression": "typeof window.childValue",
                "returnByValue": true,
            }),
            Some(&session),
        )
        .expect("evaluate in the main frame");
    assert_eq!(main["result"]["value"], json!("undefined"));
}

// https://html.spec.whatwg.org/multipage/document-lifecycle.html#navigate-ua-inline
#[test]
fn a_refused_navigation_commits_an_error_page_and_fires_load() {
    let (_fixture, mut client) = start();
    let (target_id, session) = attach_enabled_target(&mut client);
    let reply = client
        .call(
            "Page.navigate",
            &json!({"url": "http://127.0.0.1:1/"}),
            Some(&session),
        )
        .expect("navigate");
    assert!(
        reply["errorText"]
            .as_str()
            .is_some_and(|text| text.starts_with("net::ERR_")),
        "a refused navigation reports an error text: {reply}"
    );
    let loader = reply["loaderId"].clone();
    let deadline = Instant::now() + Duration::from_secs(5);
    let mut navigated = None;
    let mut load_fired = false;
    while Instant::now() < deadline {
        let event = match client
            .read_event(Duration::from_millis(200))
            .expect("read event")
        {
            cdp::ClientEvent::Event(event) => event,
            cdp::ClientEvent::Idle => continue,
            cdp::ClientEvent::Closed => {
                panic!("cdp connection closed during the refused navigation")
            }
        };
        match event["method"].as_str() {
            Some("Page.frameNavigated")
                if event["params"]["frame"]["id"] == json!(target_id)
                    && event["params"]["frame"]["loaderId"] == loader =>
            {
                navigated = Some(event["params"]["frame"].clone());
            }
            Some("Page.loadEventFired") if navigated.is_some() => {
                load_fired = true;
                break;
            }
            _ => {}
        }
    }
    let frame = navigated.expect("the error page commits");
    assert_eq!(frame["url"], json!("about:blank"), "{frame}");
    assert_eq!(
        frame["securityOrigin"],
        json!("null"),
        "the error page has an opaque origin: {frame}"
    );
    assert!(load_fired, "the error page fires Page.loadEventFired");
}
pub(crate) fn next_screencast_frame(client: &mut cdp::Client, session: &str) -> Value {
    let deadline = Instant::now() + Duration::from_secs(10);
    loop {
        match client
            .read_event(Duration::from_millis(500))
            .expect("read event")
        {
            cdp::ClientEvent::Event(event)
                if event["method"] == json!("Page.screencastFrame")
                    && event["sessionId"] == json!(session) =>
            {
                return event;
            }
            cdp::ClientEvent::Event(_) | cdp::ClientEvent::Idle => {}
            cdp::ClientEvent::Closed => panic!("cdp connection closed before a screencast frame"),
        }
        assert!(
            Instant::now() < deadline,
            "timed out waiting for Page.screencastFrame"
        );
    }
}

// https://chromedevtools.github.io/devtools-protocol/tot/Page/#method-startScreencast
#[test]
fn page_screencast_streams_frames_until_stop() {
    let server = TestServer::start(
        vec![(
            "/",
            ok(
                "text/html",
                b"<!doctype html><body style='margin:0'><canvas id=c width=64 height=64></canvas>",
            ),
        )],
        None,
    );
    let url = format!("http://{}/", server.address());
    let (_fixture, mut client, session) = open_page("tinybrowser-cdp-screencast", &url);

    client
        .call(
            "Page.startScreencast",
            &json!({"format": "png"}),
            Some(&session),
        )
        .expect("start screencast");
    let first = next_screencast_frame(&mut client, &session);
    let first_data = base64_decode(first["params"]["data"].as_str().expect("frame data"));
    let (width, height) = png_dimensions(&first_data);
    assert_eq!(
        first["params"]["metadata"]["deviceWidth"],
        json!(f64::from(width)),
        "the frame metadata must report the captured surface"
    );
    assert_eq!(
        first["params"]["metadata"]["deviceHeight"],
        json!(f64::from(height))
    );
    let frame_session = first["params"]["sessionId"]
        .as_u64()
        .expect("frame session id");

    client
        .call(
            "Page.screencastFrameAck",
            &json!({"sessionId": frame_session}),
            Some(&session),
        )
        .expect("ack first frame");

    let drawn = evaluate(
        &mut client,
        &session,
        "(() => {\
           const ctx = document.getElementById('c').getContext('2d');\
           ctx.fillStyle = '#cc2211';\
           ctx.fillRect(0, 0, 64, 64);\
           return 'drawn';\
         })()",
    );
    assert_eq!(drawn, json!("drawn"));

    let changed = next_screencast_frame(&mut client, &session);
    assert_ne!(
        base64_decode(changed["params"]["data"].as_str().expect("frame data")),
        first_data,
        "a canvas draw must produce a frame with different pixels"
    );
    client
        .call(
            "Page.screencastFrameAck",
            &json!({"sessionId": frame_session}),
            Some(&session),
        )
        .expect("ack changed frame");

    client
        .call("Page.stopScreencast", &json!({}), Some(&session))
        .expect("stop screencast");
    evaluate(
        &mut client,
        &session,
        "(() => {\
           const ctx = document.getElementById('c').getContext('2d');\
           ctx.fillStyle = '#1122cc';\
           ctx.fillRect(0, 0, 64, 64);\
           return 'drawn';\
         })()",
    );
    let deadline = Instant::now() + Duration::from_millis(500);
    while Instant::now() < deadline {
        match client
            .read_event(Duration::from_millis(100))
            .expect("read event")
        {
            cdp::ClientEvent::Event(event) if event["method"] == json!("Page.screencastFrame") => {
                panic!("a stopped screencast produced a frame: {event}");
            }
            cdp::ClientEvent::Event(_) | cdp::ClientEvent::Idle => {}
            cdp::ClientEvent::Closed => panic!("cdp connection closed after stop"),
        }
    }
}

// https://chromedevtools.github.io/devtools-protocol/tot/Page/#method-startScreencast
#[test]
fn page_screencast_jpeg_streams_frames_across_mutation_and_scroll() {
    let server = TestServer::start(
        vec![(
            "/",
            ok(
                "text/html",
                b"<!doctype html><style>\
                  body { margin: 0; height: 1200px; background: #fff }\
                  #box { position: absolute; left: 20px; top: 20px; width: 64px; height: 64px; background: #e11 }\
                  #lower { position: absolute; left: 20px; top: 400px; width: 120px; height: 120px; background: #192 }\
                  </style><div id=box></div><div id=lower></div>",
            ),
        )],
        None,
    );
    let url = format!("http://{}/", server.address());
    let (_fixture, mut client, session) = open_page("tinybrowser-cdp-screencast-jpeg", &url);

    client
        .call(
            "Page.startScreencast",
            &json!({"format": "jpeg", "quality": 80}),
            Some(&session),
        )
        .expect("start jpeg screencast");
    let first = next_screencast_frame(&mut client, &session);
    let first_jpeg = base64_decode(first["params"]["data"].as_str().expect("first jpeg"));
    assert!(
        first_jpeg.starts_with(&[0xFF, 0xD8]) && first_jpeg.ends_with(&[0xFF, 0xD9]),
        "first screencast frame must be a valid JPEG stream"
    );
    let frame_session = first["params"]["sessionId"].as_u64().expect("session id");
    client
        .call(
            "Page.screencastFrameAck",
            &json!({"sessionId": frame_session}),
            Some(&session),
        )
        .expect("ack first jpeg");

    let _ = evaluate(
        &mut client,
        &session,
        "document.getElementById('box').style.background = '#12c'; 'mutated'",
    );
    let mutated = next_screencast_frame(&mut client, &session);
    let mutated_jpeg = base64_decode(mutated["params"]["data"].as_str().expect("mutated jpeg"));
    assert!(
        mutated_jpeg.starts_with(&[0xFF, 0xD8]) && mutated_jpeg.ends_with(&[0xFF, 0xD9]),
        "mutated screencast frame must be a valid JPEG stream"
    );
    assert_ne!(mutated_jpeg, first_jpeg, "mutation must update JPEG bytes");
    client
        .call(
            "Page.screencastFrameAck",
            &json!({"sessionId": frame_session}),
            Some(&session),
        )
        .expect("ack mutated jpeg");

    let _ = evaluate(&mut client, &session, "window.scrollTo(0, 128); 'scrolled'");
    let scrolled = next_screencast_frame(&mut client, &session);
    let scrolled_jpeg = base64_decode(scrolled["params"]["data"].as_str().expect("scrolled jpeg"));
    assert!(
        scrolled_jpeg.starts_with(&[0xFF, 0xD8]) && scrolled_jpeg.ends_with(&[0xFF, 0xD9]),
        "scrolled screencast frame must be a valid JPEG stream"
    );
    assert_ne!(scrolled_jpeg, mutated_jpeg, "scroll must update JPEG bytes");
    client
        .call("Page.stopScreencast", &json!({}), Some(&session))
        .expect("stop jpeg screencast");
}

// https://chromedevtools.github.io/devtools-protocol/tot/Input/#method-dispatchMouseEvent
// https://chromedevtools.github.io/devtools-protocol/tot/Input/#method-insertText
#[test]
fn input_events_press_at_their_coordinates_and_insert_text() {
    let server = TestServer::start(
        vec![(
            "/",
            ok(
                "text/html",
                b"<!doctype html><style>body{margin:0}div{position:absolute;top:0;width:50px;height:50px}#b{left:100px}input{position:absolute;top:100px}</style>\
<div id=a></div><div id=b></div><input id=field>\
<script>window.__log=[];for(const type of ['mousedown','mouseup','keydown'])addEventListener(type,e=>__log.push(type+':'+(e.target.id||'')+':'+(e.key||e.detail)));</script>",
            ),
        )],
        None,
    );
    let url = format!("http://{}/", server.address());
    let (_fixture, mut client, session) = open_page("tinybrowser-cdp-input", &url);
    let mouse = |kind: &str, x: f64, click_count: i64| json!({"type": kind, "x": x, "y": 10.0, "button": "left", "clickCount": click_count});
    for params in [
        mouse("mouseMoved", 10.0, 0),
        mouse("mousePressed", 120.0, 2),
        mouse("mouseReleased", 120.0, 2),
    ] {
        client
            .call("Input.dispatchMouseEvent", &params, Some(&session))
            .expect("dispatchMouseEvent");
    }
    evaluate(
        &mut client,
        &session,
        "document.getElementById('field').focus()",
    );
    client
        .call(
            "Input.dispatchKeyEvent",
            &json!({"type": "keyDown", "key": "Shift"}),
            Some(&session),
        )
        .expect("dispatchKeyEvent");
    client
        .call(
            "Input.dispatchKeyEvent",
            &json!({"type": "keyUp", "key": "Shift"}),
            Some(&session),
        )
        .expect("dispatchKeyEvent");
    client
        .call("Input.insertText", &json!({"text": "hé"}), Some(&session))
        .expect("insertText");
    assert_eq!(
        evaluate(
            &mut client,
            &session,
            "__log.join('|') + '#' + document.getElementById('field').value"
        ),
        json!("mousedown:b:2|mouseup:b:2|keydown:field:Shift#hé")
    );
    let error = client
        .call(
            "Input.dispatchMouseEvent",
            &json!({"type": "mousePressed", "x": 1.0, "y": 1.0, "modifiers": -1}),
            Some(&session),
        )
        .expect_err("a negative modifiers mask is rejected");
    assert!(error.to_string().contains("modifiers"), "{error}");
}
