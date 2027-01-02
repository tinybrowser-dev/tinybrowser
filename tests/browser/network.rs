use std::io::Write as _;
use std::net::{Shutdown, SocketAddr, TcpStream};
use std::sync::{Arc, Barrier, Condvar, Mutex, mpsc};
use std::thread;
use std::time::Duration;

use serde_json::{Value, json};

use crate::extensions::restart_daemon;
use crate::fixture::{
    PIXEL, TestServer, attach, create_target, evaluate, load_page, navigate, ok,
    open_browser_context, open_page, poll_until, read_request_head, redirect, redirect_status,
    request_header, request_target, server, start_daemon, wait_for_load,
};

const LOAD: Duration = Duration::from_secs(10);
const RESOLVE_TEST_HOSTS: &[&str] = &["--resolve", "*.test=127.0.0.1"];

fn fetch_outcome(client: &mut cdp::Client, session: &str, url: &str, init: &Value) -> Value {
    evaluate(
        client,
        session,
        &format!("fetch({url:?}, {init}).then(response => response.type, () => 'failed')"),
    )
}

// https://chromedevtools.github.io/devtools-protocol/tot/Page/#method-navigate
fn assert_new_tab_navigation_fails(client: &mut cdp::Client, url: &str) {
    let target = create_target(client, "about:blank");
    let session = attach(client, &target);
    let navigated = client
        .call("Page.navigate", &json!({"url": url}), Some(&session))
        .expect("Page.navigate");
    assert!(navigated["errorText"].is_string(), "{url}: {navigated}");
}

fn relay(mut from: TcpStream, mut to: TcpStream) {
    let _ = std::io::copy(&mut from, &mut to);
    let _ = to.shutdown(Shutdown::Write);
}

// https://www.rfc-editor.org/rfc/rfc9110#section-9.3.6
fn serve_tunnel(mut client: TcpStream, origin: SocketAddr, heads: &mpsc::Sender<String>) {
    let _ = client.set_read_timeout(Some(Duration::from_millis(100)));
    let Some(head) = read_request_head(&mut client) else {
        return;
    };
    let denied = head.starts_with("CONNECT denied.test:");
    let _ = heads.send(head);
    if denied {
        let _ = client.write_all(b"HTTP/1.1 403 Forbidden\r\nContent-Length: 0\r\n\r\n");
        return;
    }
    let upstream = TcpStream::connect(origin).expect("the origin accepts");
    client
        .write_all(b"HTTP/1.1 200 Connection Established\r\n\r\n")
        .expect("tunnel reply");
    client.set_read_timeout(None).expect("blocking tunnel");
    let downstream = client.try_clone().expect("tunnel clone");
    let answers = upstream.try_clone().expect("origin clone");
    thread::spawn(move || relay(answers, downstream));
    relay(client, upstream);
}

fn start_proxy(origin: SocketAddr) -> (SocketAddr, mpsc::Receiver<String>) {
    let (listener, address) = server();
    let (sender, receiver) = mpsc::channel();
    thread::spawn(move || {
        for client in listener.incoming().flatten() {
            let sender = sender.clone();
            thread::spawn(move || serve_tunnel(client, origin, &sender));
        }
    });
    (address, receiver)
}

// https://www.rfc-editor.org/rfc/rfc9110#section-9.3.6
// https://www.rfc-editor.org/rfc/rfc9110#section-11.7.1
#[test]
fn a_proxy_resolves_every_host_and_is_the_only_one_to_see_its_credentials() {
    let origin = TestServer::start(
        vec![
            ("/", ok("text/html", b"<!doctype html><title>page</title>")),
            ("/data", ok("text/plain", b"data")),
        ],
        None,
    );
    let port = origin.address().port();
    let (proxy, heads) = start_proxy(origin.address());
    let (_fixture, mut client) = start_daemon(
        "tinybrowser-proxy",
        &["--proxy", &format!("http://user:p%40ss@{proxy}")],
    );
    let session = load_page(&mut client, &format!("http://page.test:{port}/"), LOAD);
    let data = format!("http://page.test:{port}/data");
    assert_eq!(
        fetch_outcome(&mut client, &session, &data, &json!({})),
        json!("basic")
    );
    assert_eq!(
        fetch_outcome(
            &mut client,
            &session,
            &format!("http://denied.test:{port}/data"),
            &json!({"mode": "no-cors"}),
        ),
        json!("failed"),
        "a refused tunnel is a network error"
    );

    let heads: Vec<String> = heads.try_iter().collect();
    assert!(
        heads
            .iter()
            .any(|head| head.starts_with(&format!("CONNECT page.test:{port} HTTP/1.1\r\n"))),
        "the proxy gets the name, not an address: {heads:?}"
    );
    for head in &heads {
        assert_eq!(
            request_header(head, "proxy-authorization"),
            Some("Basic dXNlcjpwQHNz"),
            "{head}"
        );
    }
    for path in ["/", "/data"] {
        let head = origin.wait(path);
        assert_eq!(request_header(&head, "proxy-authorization"), None, "{head}");
        assert!(head.starts_with(&format!("GET {path} ")), "{head}");
    }
}

// https://fetch.spec.whatwg.org/#http-cache-partitions
#[test]
fn the_http_cache_is_split_by_site_and_context_and_ends_with_the_browser() {
    let server = TestServer::start(
        vec![
            (
                "/page",
                ok("text/html", b"<!doctype html><title>page</title>"),
            ),
            (
                "/cached",
                ok("text/plain", b"cached").header("Cache-Control", "max-age=3600"),
            ),
        ],
        None,
    );
    let port = server.address().port();
    let cached = format!("http://page.test:{port}/cached");
    let page = format!("http://page.test:{port}/page");
    let (mut fixture, mut client) = start_daemon("tinybrowser-http-cache", RESOLVE_TEST_HOSTS);
    let expect = |client: &mut cdp::Client, session: &str, count: usize, context: &str| {
        assert_ne!(
            fetch_outcome(client, session, &cached, &json!({})),
            json!("failed"),
            "{context}"
        );
        assert_eq!(server.history("/cached").len(), count, "{context}");
    };

    let first = load_page(&mut client, &page, LOAD);
    expect(&mut client, &first, 1, "the first request");
    expect(&mut client, &first, 1, "a fresh stored response");

    let other_site = load_page(&mut client, &format!("http://other.test:{port}/page"), LOAD);
    expect(&mut client, &other_site, 2, "another top-level site");

    let (_context, isolated) = open_browser_context(&mut client);
    navigate(&mut client, &isolated, &page, LOAD);
    expect(&mut client, &isolated, 3, "another browser context");

    let network = |client: &mut cdp::Client, method: &str, params: Value| {
        client
            .call(method, &params, Some(&first))
            .unwrap_or_else(|error| panic!("{method}: {error}"));
    };
    network(
        &mut client,
        "Network.setCacheDisabled",
        json!({"cacheDisabled": true}),
    );
    expect(&mut client, &first, 4, "a disabled cache");
    network(
        &mut client,
        "Network.setCacheDisabled",
        json!({"cacheDisabled": false}),
    );
    expect(&mut client, &first, 4, "an enabled cache");
    network(&mut client, "Network.clearBrowserCache", json!({}));
    expect(&mut client, &first, 5, "a cleared cache");
    expect(
        &mut client,
        &isolated,
        5,
        "the other context keeps its cache",
    );

    restart_daemon(&mut fixture, RESOLVE_TEST_HOSTS, &[]);
    let mut client = fixture.connect();
    let restarted = load_page(&mut client, &page, LOAD);
    expect(&mut client, &restarted, 6, "a new browser process");
}

// https://w3c.github.io/webappsec-clear-site-data/#clear-cache
#[test]
fn clear_site_data_empties_the_cache_of_its_origin() {
    let server = TestServer::start(
        vec![
            (
                "/page",
                ok("text/html", b"<!doctype html><title>page</title>"),
            ),
            (
                "/cached",
                ok("text/plain", b"cached").header("Cache-Control", "max-age=3600"),
            ),
            (
                "/cookies",
                ok("text/plain", b"").header("Clear-Site-Data", "\"cookies\""),
            ),
            (
                "/cache",
                ok("text/plain", b"").header("Clear-Site-Data", "\"cookies\", \"cache\""),
            ),
        ],
        None,
    );
    let origin = format!("http://{}", server.address());
    let (_fixture, mut client) = start_daemon("tinybrowser-clear-site-data", &[]);
    let session = load_page(&mut client, &format!("{origin}/page"), LOAD);
    let mut request = |path: &str, init: Value| {
        assert_ne!(
            fetch_outcome(&mut client, &session, &format!("{origin}{path}"), &init),
            json!("failed"),
            "{path}"
        );
        server.history("/cached").len()
    };
    request("/cached", json!({}));
    assert_eq!(request("/cached", json!({})), 1, "a fresh stored response");
    request("/cookies", json!({}));
    assert_eq!(request("/cached", json!({})), 1, "another data type");
    request("/cache", json!({"credentials": "omit"}));
    assert_eq!(
        request("/cached", json!({})),
        1,
        "a request without credentials"
    );
    request("/cache", json!({}));
    assert_eq!(request("/cached", json!({})), 2, "a cleared cache");
}

// https://wicg.github.io/private-network-access/#integration-with-fetch
#[test]
fn a_public_document_reaches_no_loopback_server() {
    let local = TestServer::start(
        vec![
            ("/secret", ok("text/plain", b"secret")),
            ("/bounce", redirect("/secret")),
        ],
        None,
    );
    let origin = local.address();
    let port = origin.port();
    let (_fixture, mut client) = start_daemon("tinybrowser-ssrf", RESOLVE_TEST_HOSTS);
    let target = create_target(&mut client, "about:blank");
    let session = attach(&mut client, &target);
    client
        .call(
            "Fetch.enable",
            &json!({"patterns": [{"urlPattern": "http://public.test/*"}]}),
            Some(&session),
        )
        .expect("Fetch.enable");
    evaluate(
        &mut client,
        &session,
        "void (location.href = 'http://public.test/')",
    );
    let request = poll_until("the paused navigation", || {
        match client.read_event(Duration::from_millis(100)) {
            Ok(cdp::ClientEvent::Event(event)) if event["method"] == "Fetch.requestPaused" => {
                Some(event["params"]["requestId"].clone())
            }
            _ => None,
        }
    });
    client
        .call(
            "Fetch.fulfillRequest",
            &json!({
                "requestId": request,
                "responseCode": 200,
                "responseHeaders": [{"name": "Content-Type", "value": "text/html"}],
                "body": "PCFkb2N0eXBlIGh0bWw+PHRpdGxlPnB1YmxpYzwvdGl0bGU+",
            }),
            Some(&session),
        )
        .expect("Fetch.fulfillRequest");
    wait_for_load(&mut client, &session, LOAD);
    assert_eq!(
        evaluate(&mut client, &session, "document.title"),
        json!("public")
    );

    for host in [
        "127.0.0.1",
        "localhost",
        "rebound.test",
        "[::ffff:127.0.0.1]",
    ] {
        for path in ["/secret", "/bounce"] {
            assert_eq!(
                fetch_outcome(
                    &mut client,
                    &session,
                    &format!("http://{host}:{port}{path}"),
                    &json!({"mode": "no-cors"}),
                ),
                json!("failed"),
                "{host}{path}"
            );
        }
    }
    assert_eq!(
        evaluate(
            &mut client,
            &session,
            &format!(
                "Promise.all([\
                   new Promise(done => {{\
                     const image = new Image();\
                     image.onload = () => done('loaded');\
                     image.onerror = () => done('error');\
                     image.src = 'http://127.0.0.1:{port}/secret';\
                   }}),\
                   new Promise(done => {{\
                     const socket = new WebSocket('ws://127.0.0.1:{port}/secret');\
                     socket.onopen = () => done('open');\
                     socket.onerror = () => done('error');\
                   }}),\
                 ]).then(results => results.join())"
            ),
        ),
        json!("error,error")
    );
    assert!(!local.requested("/secret") && !local.requested("/bounce"));
}

// https://docs.aws.amazon.com/AWSEC2/latest/UserGuide/instancedata-data-retrieval.html
#[test]
fn no_document_reaches_a_cloud_metadata_address() {
    let page = TestServer::start(
        vec![("/", ok("text/html", b"<!doctype html><title>local</title>"))],
        None,
    );
    let local = page.address();
    let (_fixture, mut client) = start_daemon(
        "tinybrowser-metadata",
        &[
            "--resolve",
            "metadata.test=169.254.169.254",
            "--resolve",
            "unresolved.test=fail",
        ],
    );
    let session = load_page(&mut client, &format!("http://{local}/"), LOAD);
    let targets = [
        "http://169.254.169.254/latest/meta-data/",
        "http://2852039166/latest/meta-data/",
        "http://[::ffff:169.254.169.254]/latest/meta-data/",
        "http://metadata.test/latest/meta-data/",
        "http://unresolved.test/",
    ];
    for url in targets {
        assert_eq!(
            fetch_outcome(&mut client, &session, url, &json!({"mode": "no-cors"})),
            json!("failed"),
            "{url}"
        );
    }
    for url in targets {
        assert_new_tab_navigation_fails(&mut client, url);
    }
    // https://chromedevtools.github.io/devtools-protocol/tot/Page/#method-navigate — the error document of one failed navigation does not answer the next one
    for url in targets {
        let navigated = client
            .call("Page.navigate", &json!({"url": url}), Some(&session))
            .expect("Page.navigate");
        assert!(navigated["errorText"].is_string(), "{url}: {navigated}");
    }
}

// https://fetch.spec.whatwg.org/#http-redirect-fetch
#[test]
fn a_server_cannot_redirect_a_page_to_a_local_scheme() {
    let server = TestServer::start(
        vec![
            ("/", ok("text/html", b"<!doctype html><title>page</title>")),
            ("/file", redirect("file:///etc/hosts")),
            ("/data", redirect("data:text/html,<title>data</title>")),
            ("/script", redirect("javascript:document.title='script'")),
            (
                "/extension",
                redirect("chrome-extension://aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa/x"),
            ),
        ],
        None,
    );
    let origin = server.address();
    let (_fixture, mut client, session) =
        open_page("tinybrowser-redirect-scheme", &format!("http://{origin}/"));
    let targets =
        ["/file", "/data", "/script", "/extension"].map(|path| format!("http://{origin}{path}"));
    for url in &targets {
        assert_eq!(
            fetch_outcome(&mut client, &session, url, &json!({})),
            json!("failed"),
            "{url}"
        );
    }
    for url in &targets {
        assert_new_tab_navigation_fails(&mut client, url);
    }
}

// https://fetch.spec.whatwg.org/#http-network-or-cache-fetch
#[test]
fn every_loader_shares_one_http_cache_and_a_stored_response_still_needs_cors() {
    let server = TestServer::start_without_cors(vec![
        ("/", ok("text/html", b"<!doctype html><title>page</title>")),
        (
            "/moved",
            redirect_status(301, "Moved Permanently", "/pixel.png")
                .header("Cache-Control", "max-age=3600"),
        ),
        (
            "/pixel.png",
            ok("image/png", PIXEL).header("Cache-Control", "max-age=3600"),
        ),
    ]);
    let port = server.address().port();
    let moved = format!("http://cdn.test:{port}/moved");
    let load_image = format!(
        "new Promise(done => {{ const image = new Image(); image.onload = () => done(image.naturalWidth); image.onerror = () => done('failed'); image.src = {moved:?}; }})"
    );
    let (_fixture, mut client) = start_daemon("tinybrowser-cache-loaders", RESOLVE_TEST_HOSTS);
    let expect_one_request = |context: &str| {
        for path in ["/moved", "/pixel.png"] {
            assert_eq!(server.history(path).len(), 1, "{path}: {context}");
        }
    };

    let first = load_page(&mut client, &format!("http://page.test:{port}/"), LOAD);
    assert_eq!(evaluate(&mut client, &first, &load_image), json!(1));
    expect_one_request("the first image load");

    let same_site = load_page(&mut client, &format!("http://sub.page.test:{port}/"), LOAD);
    assert_eq!(evaluate(&mut client, &same_site, &load_image), json!(1));
    expect_one_request("an image in another tab on the same site");

    assert_eq!(
        fetch_outcome(
            &mut client,
            &first,
            &moved,
            &json!({"mode": "no-cors", "credentials": "include"}),
        ),
        json!("opaque")
    );
    assert_eq!(
        fetch_outcome(
            &mut client,
            &first,
            &moved,
            &json!({"mode": "cors", "credentials": "include"}),
        ),
        json!("failed"),
        "the stored response names no allowed origin"
    );
    expect_one_request("a fetch of the stored image");
}

// https://chromedevtools.github.io/devtools-protocol/tot/Page/#method-reload
#[test]
fn a_reload_that_ignores_the_cache_fetches_the_document_and_its_resources() {
    let server = TestServer::start(
        vec![
            (
                "/page",
                ok(
                    "text/html",
                    b"<!doctype html><script src=/count.js></script>",
                )
                .header("Cache-Control", "max-age=3600"),
            ),
            (
                "/count.js",
                ok("text/javascript", b"window.ran = true").header("Cache-Control", "max-age=3600"),
            ),
        ],
        None,
    );
    let (_fixture, mut client, session) = open_page(
        "tinybrowser-hard-reload",
        &format!("http://{}/page", server.address()),
    );
    let mut reload = |ignore_cache: bool, scripts: usize| {
        evaluate(&mut client, &session, "window.ran = 'before'");
        client
            .call(
                "Page.reload",
                &json!({"ignoreCache": ignore_cache}),
                Some(&session),
            )
            .expect("Page.reload");
        poll_until("the reloaded script", || {
            (evaluate(&mut client, &session, "[window.ran, document.readyState]")
                == json!([true, "complete"]))
            .then_some(())
        });
        assert_eq!(server.history("/count.js").len(), scripts);
    };
    reload(false, 1);
    reload(true, 2);
    reload(false, 2);
    assert_eq!(server.history("/page").len(), 4);
}

// https://html.spec.whatwg.org/multipage/browsing-the-web.html#create-navigation-params-by-fetching
#[test]
fn a_navigation_uses_the_http_cache_and_a_reload_revalidates_it() {
    let server = TestServer::start_with(|head| {
        let page = ok("text/html", b"<!doctype html><title>stored</title>");
        let response = if request_header(head, "if-none-match").is_some() {
            ok("text/html", b"").status(304, "Not Modified")
        } else {
            page
        };
        response
            .header("Cache-Control", "max-age=3600")
            .header("ETag", "W/\"one\"")
    });
    let page = format!("http://{}/page", server.address());
    let (_fixture, mut client, first) = open_page("tinybrowser-cache-navigation", &page);
    assert_eq!(server.history("/page").len(), 1);

    let second = load_page(&mut client, &page, LOAD);
    assert_eq!(
        evaluate(&mut client, &second, "document.title"),
        json!("stored")
    );
    assert_eq!(
        server.history("/page").len(),
        1,
        "a second tab loads the stored document"
    );

    evaluate(&mut client, &first, "window.beforeReload = true");
    client
        .call("Page.reload", &json!({}), Some(&first))
        .expect("Page.reload");
    let heads = server.wait_count("/page", 2);
    assert_eq!(
        request_header(&heads[1], "if-none-match"),
        Some("W/\"one\"")
    );
    poll_until("the reloaded document", || {
        (evaluate(
            &mut client,
            &first,
            "[window.beforeReload ?? null, document.title, document.readyState]",
        ) == json!([null, "stored", "complete"]))
        .then_some(())
    });
}

const HELD_REQUESTS: usize = 40;

// https://www.rfc-editor.org/rfc/rfc9112#section-9.4 — answers `/held` with a body that ends only on release, and reports each request it reads.
fn start_holding_server() -> (SocketAddr, mpsc::Receiver<String>, Arc<Barrier>) {
    let (listener, address) = server();
    let (sender, receiver) = mpsc::channel();
    let release = Arc::new(Barrier::new(2));
    let released = Arc::new((Mutex::new(false), Condvar::new()));
    let gate = Arc::clone(&released);
    let opened = Arc::clone(&release);
    thread::spawn(move || {
        opened.wait();
        *gate.0.lock().expect("the gate") = true;
        gate.1.notify_all();
    });
    thread::spawn(move || {
        for mut stream in listener.incoming().flatten() {
            let sender = sender.clone();
            let released = Arc::clone(&released);
            thread::spawn(move || {
                while let Some(head) = read_request_head(&mut stream) {
                    let held = head.starts_with("GET /held");
                    let _ = stream.write_all(
                        b"HTTP/1.1 200 OK\r\nContent-Type: text/html\r\nCache-Control: no-store\r\n\
                          Access-Control-Allow-Origin: *\r\nContent-Length: 4\r\n\r\nbo",
                    );
                    if held {
                        let _ = sender.send(head);
                        let open = released.0.lock().expect("the gate");
                        drop(
                            released
                                .1
                                .wait_while(open, |open| !*open)
                                .expect("the gate"),
                        );
                    }
                    if stream.write_all(b"dy").is_err() {
                        return;
                    }
                }
            });
        }
    });
    (address, receiver, release)
}

// https://www.rfc-editor.org/rfc/rfc9112#section-9.4
#[test]
fn a_host_gets_six_http1_connections_and_a_busy_one_blocks_no_other_host() {
    let (address, held, release) = start_holding_server();
    let (_fixture, mut client) = start_daemon("tinybrowser-connection-limit", RESOLVE_TEST_HOSTS);
    let busy = format!("http://busy.test:{}", address.port());
    let other = format!("http://other.test:{}", address.port());
    let session = load_page(&mut client, &format!("{busy}/page"), LOAD);
    evaluate(
        &mut client,
        &session,
        &format!(
            "void (window.held = Promise.all(Array.from({{length: {HELD_REQUESTS}}}, (_, index) => \
             fetch('/held?' + index).then(response => response.text()))))"
        ),
    );
    for _ in 0..6 {
        held.recv_timeout(LOAD).expect("a held request");
    }
    assert!(
        held.recv_timeout(Duration::from_millis(300)).is_err(),
        "a seventh connection to one host"
    );

    assert_eq!(
        evaluate(
            &mut client,
            &session,
            &format!("fetch('{other}/plain').then(response => response.text())"),
        ),
        json!("body"),
        "the same tab reaches another host"
    );
    let second = load_page(&mut client, &format!("{other}/page"), LOAD);
    assert_eq!(
        evaluate(&mut client, &second, "document.body.textContent"),
        json!("body"),
        "another tab reaches another host"
    );

    release.wait();
    assert_eq!(
        evaluate(
            &mut client,
            &session,
            "window.held.then(bodies => bodies.filter(body => body === 'body').length)",
        ),
        json!(HELD_REQUESTS),
        "a freed connection serves the next request"
    );
}

// https://www.rfc-editor.org/rfc/rfc9112#section-9.3 — keeps every connection open and reports the target and the client port of each request.
fn start_persistent_server() -> (SocketAddr, mpsc::Receiver<(String, u16)>) {
    let (listener, address) = server();
    let (sender, receiver) = mpsc::channel();
    thread::spawn(move || {
        for mut stream in listener.incoming().flatten() {
            let sender = sender.clone();
            thread::spawn(move || {
                let port = stream.peer_addr().expect("the client address").port();
                while let Some(head) = read_request_head(&mut stream) {
                    let target = request_target(&head).expect("a request target").to_owned();
                    let _ = sender.send((target, port));
                    let policy = if head.contains("GET /sandboxed ") {
                        "Content-Security-Policy: sandbox allow-scripts\r\n"
                    } else {
                        ""
                    };
                    let answer = format!(
                        "HTTP/1.1 200 OK\r\nContent-Type: text/html\r\nCache-Control: no-store\r\n{policy}Content-Length: 4\r\n\r\nbody"
                    );
                    if stream.write_all(answer.as_bytes()).is_err() {
                        return;
                    }
                }
            });
        }
    });
    (address, receiver)
}

// https://fetch.spec.whatwg.org/#concept-connection-obtain
// https://fetch.spec.whatwg.org/#network-partition-keys
#[test]
fn a_connection_serves_one_top_level_site_and_one_credentials_value() {
    let (address, requests) = start_persistent_server();
    let port = address.port();
    let (_fixture, mut client) =
        start_daemon("tinybrowser-connection-partition", RESOLVE_TEST_HOSTS);
    let connection = |client: &mut cdp::Client, session: &str, name: &str, credentials: &str| {
        let init = json!({"mode": "no-cors", "credentials": credentials});
        let url = format!("http://third.test:{port}/{name}");
        assert_eq!(
            fetch_outcome(client, session, &url, &init),
            json!("opaque"),
            "{name}"
        );
        loop {
            let (target, client_port) = requests.recv_timeout(LOAD).expect("a request");
            if target == format!("/{name}") {
                return client_port;
            }
        }
    };
    let open = |client: &mut cdp::Client, host: &str, path: &str| {
        load_page(client, &format!("http://{host}:{port}/{path}"), LOAD)
    };
    let page = |client: &mut cdp::Client, host: &str| open(client, host, "page");

    let first = page(&mut client, "one.test");
    let omitted = connection(&mut client, &first, "omitted", "omit");
    assert_eq!(
        connection(&mut client, &first, "omitted-again", "omit"),
        omitted,
        "one site keeps its connection"
    );
    let included = connection(&mut client, &first, "included", "include");
    assert_ne!(
        included, omitted,
        "a request with credentials shares no connection with one without"
    );

    let same_site = page(&mut client, "sub.one.test");
    assert_eq!(
        connection(&mut client, &same_site, "same-site", "omit"),
        omitted,
        "a second page of the site shares the connection"
    );

    let other_site = page(&mut client, "two.test");
    let other = connection(&mut client, &other_site, "other-site", "omit");
    assert!(
        ![omitted, included].contains(&other),
        "another top-level site gets its own connection"
    );

    let sandboxed = open(&mut client, "one.test", "sandboxed");
    let opaque = connection(&mut client, &sandboxed, "opaque", "omit");
    let sandboxed_again = open(&mut client, "one.test", "sandboxed");
    let opaque_again = connection(&mut client, &sandboxed_again, "opaque-again", "omit");
    assert!(
        ![omitted, included, other].contains(&opaque)
            && ![omitted, included, other, opaque].contains(&opaque_again),
        "each sandboxed top-level page is a site of its own"
    );
}

fn next_request(client: &mut cdp::Client, method: &str) -> Value {
    poll_until(method, || {
        match client.read_event(Duration::from_millis(100)) {
            Ok(cdp::ClientEvent::Event(event)) if event["method"] == method => {
                Some(event["params"].clone())
            }
            _ => None,
        }
    })
}

// https://chromedevtools.github.io/devtools-protocol/tot/Network/#type-Request
#[test]
fn a_request_reports_the_body_it_sends() {
    let server = TestServer::start(
        vec![
            ("/", ok("text/html", b"<!doctype html>")),
            ("/echo", ok("text/plain", b"")),
        ],
        None,
    );
    let (_fixture, mut client) = start_daemon("tinybrowser-post-data", &[]);
    let target = create_target(&mut client, "about:blank");
    let session = attach(&mut client, &target);
    navigate(
        &mut client,
        &session,
        &format!("http://{}/", server.address()),
        LOAD,
    );

    client
        .call("Fetch.enable", &json!({}), Some(&session))
        .expect("Fetch.enable");
    evaluate(
        &mut client,
        &session,
        "void fetch('/echo', {method: 'POST', body: new Blob(['a=', new Blob(['b'])])})",
    );
    let paused = next_request(&mut client, "Fetch.requestPaused");
    assert_eq!(paused["request"]["hasPostData"], json!(true));
    assert_eq!(paused["request"]["postData"], json!("a=b"));
    assert_eq!(
        paused["request"]["postDataEntries"],
        json!([{"bytes": "YT1i"}])
    );
    client
        .call("Fetch.disable", &json!({}), Some(&session))
        .expect("Fetch.disable");

    // https://chromedevtools.github.io/devtools-protocol/tot/Network/#method-enable
    client
        .call(
            "Network.enable",
            &json!({"maxPostDataSize": 3}),
            Some(&session),
        )
        .expect("Network.enable");
    for (body, inline, stored) in [
        ("'abc'", json!("abc"), Some(("abc", false))),
        ("'abcd'", Value::Null, Some(("abcd", false))),
        (
            "new Uint8Array([255, 254, 253, 252])",
            Value::Null,
            Some(("//79/A==", true)),
        ),
        ("''", Value::Null, None),
    ] {
        evaluate(
            &mut client,
            &session,
            &format!("void fetch('/echo', {{method: 'POST', body: {body}}})"),
        );
        let sent = next_request(&mut client, "Network.requestWillBeSent");
        assert_eq!(sent["request"]["postData"], inline, "{body}");
        assert_eq!(
            sent["request"]["hasPostData"],
            stored.map_or(Value::Null, |_| json!(true)),
            "{body}"
        );
        // https://chromedevtools.github.io/devtools-protocol/tot/Network/#method-getRequestPostData
        let fetched = client.call(
            "Network.getRequestPostData",
            &json!({"requestId": sent["requestId"]}),
            Some(&session),
        );
        match stored {
            Some((data, base64)) => assert_eq!(
                fetched.expect("Network.getRequestPostData"),
                json!({"postData": data, "base64Encoded": base64}),
                "{body}"
            ),
            None => assert!(fetched.is_err(), "{body}"),
        }
    }
}
