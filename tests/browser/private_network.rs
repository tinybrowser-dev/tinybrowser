use serde_json::json;

use crate::fixture::{
    Fixture, PIXEL, TestServer, attach, evaluate, ok, open_page, poll_until, redirect,
    redirect_status, renderer_threads, server,
};

// https://wicg.github.io/private-network-access/#integration-with-fetch
#[test]
fn a_local_document_loads_its_subresources_during_the_initial_mount() {
    let page = r#"<!doctype html><body>
<img id="img" src="/pixel.png">
<script src="/probe.js"></script>
"#;
    let (listener, origin) = server();
    TestServer::serve_on(
        listener,
        vec![
            ("/", ok("text/html", page.as_bytes())),
            ("/pixel.png", ok("image/png", PIXEL)),
            (
                "/probe.js",
                ok("text/javascript", b"window.__script = true;"),
            ),
        ],
    );
    let (_fixture, mut client, session) = open_page(
        "tinybrowser-pna-initial-mount",
        &format!("http://{origin}/"),
    );
    let loaded = poll_until("the script and image", || {
        let state = evaluate(
            &mut client,
            &session,
            "String(window.__script) + ':' + document.getElementById('img').naturalWidth",
        );
        (state == json!("true:1")).then_some(state)
    });
    assert_eq!(loaded, json!("true:1"));
}

// https://wicg.github.io/private-network-access/#integration-with-fetch
#[test]
fn a_renderer_committed_navigation_commits_the_new_documents_space() {
    let second = TestServer::start(
        vec![
            (
                "/second",
                ok(
                    "text/html",
                    b"<!doctype html><script>fetch('/report?ok=1');</script>",
                ),
            ),
            ("/report", ok("text/plain", b"ok")),
        ],
        None,
    );
    let second_url = format!("http://localhost:{}/second", second.address().port());
    let page = format!("<!doctype html><script>location.href = {second_url:?};</script>");
    let (listener, origin) = server();
    TestServer::serve_on(listener, vec![("/", ok("text/html", page.as_bytes()))]);
    let (_fixture, _client, _session) = open_page(
        "tinybrowser-pna-renderer-navigation",
        &format!("http://localhost:{}/", origin.port()),
    );
    second.wait("/second");
    second.wait("/report?ok=1");
}

// https://fetch.spec.whatwg.org/#http-redirect-fetch
// https://chromium.googlesource.com/chromium/src/+/main/docs/process_model_and_site_isolation.md#process-locks
#[test]
fn a_same_site_redirect_to_loopback_hands_off_to_the_browser() {
    let local = TestServer::start(
        vec![
            (
                "/secret",
                ok(
                    "text/html",
                    b"<!doctype html><title>local</title><script>fetch('/report?ok=1');</script>",
                ),
            ),
            ("/report", ok("text/plain", b"ok")),
        ],
        None,
    );
    let local_url = format!("http://127.0.0.1:{}/secret", local.address().port());
    let page = "<!doctype html><script>location.href = '/r';</script>";
    let (listener, origin) = server();
    TestServer::serve_on(
        listener,
        vec![
            ("/", ok("text/html", page.as_bytes())),
            ("/r", redirect(&local_url)),
        ],
    );
    let (fixture, mut client, session) = open_page(
        "tinybrowser-pna-cross-site-redirect",
        &format!("http://localhost:{}/", origin.port()),
    );
    let daemon =
        u32::try_from(fixture.wait_json()["pid"].as_u64().expect("daemon pid")).expect("pid");
    let initial = poll_until("the first renderer", || {
        renderer_threads(daemon).first().copied()
    });
    let secret = local.wait("/secret");
    assert!(
        secret.starts_with("GET /secret"),
        "the browser dials the redirect target as a top-level navigation: {secret}"
    );
    local.wait("/report?ok=1");
    let href = poll_until("the loopback document", || {
        let href = evaluate(&mut client, &session, "location.href");
        (href == json!(local_url)).then_some(href)
    });
    assert_eq!(href, json!(local_url));
    poll_until("a renderer swap", || {
        let now = renderer_threads(daemon);
        now.iter().any(|thread| *thread != initial).then_some(())
    });
}

// https://fetch.spec.whatwg.org/#http-redirect-fetch
#[test]
fn a_form_post_see_other_becomes_a_get_across_sites() {
    let local = TestServer::start(
        vec![(
            "/secret",
            ok("text/html", b"<!doctype html><title>local</title>"),
        )],
        None,
    );
    let local_url = format!("http://127.0.0.1:{}/secret", local.address().port());
    let page = "<!doctype html><form method=post action=/login><input name=user value=t></form><script>document.forms[0].submit()</script>";
    let (listener, origin) = server();
    let site = TestServer::serve_on(
        listener,
        vec![
            ("/", ok("text/html", page.as_bytes())),
            ("/login", redirect_status(303, "See Other", &local_url)),
        ],
    );
    let (_fixture, mut client, session) = open_page(
        "tinybrowser-pna-form-see-other",
        &format!("http://localhost:{}/", origin.port()),
    );
    let login = site.wait("/login");
    assert!(
        login.starts_with("POST /login"),
        "the form reaches the server as a POST: {login}"
    );
    let secret = local.wait("/secret");
    assert!(
        secret.starts_with("GET /secret"),
        "a 303 turns the POST into a bodyless GET: {secret}"
    );
    assert!(
        secret
            .to_ascii_lowercase()
            .contains(&format!("referer: http://localhost:{}/\r\n", origin.port())),
        "the redirected GET keeps the form page referrer: {secret}"
    );
    let href = poll_until("the loopback document", || {
        let href = evaluate(&mut client, &session, "location.href");
        (href == json!(local_url)).then_some(href)
    });
    assert_eq!(href, json!(local_url));
}

// https://fetch.spec.whatwg.org/#http-redirect-fetch
#[test]
fn a_form_post_temporary_redirect_is_replayed_across_sites() {
    let local = TestServer::start(
        vec![(
            "/secret",
            ok("text/html", b"<!doctype html><title>local</title>"),
        )],
        None,
    );
    let local_url = format!("http://127.0.0.1:{}/secret", local.address().port());
    let page = "<!doctype html><form method=post action=/login><input name=user value=t></form><script>document.forms[0].submit()</script>";
    let (listener, origin) = server();
    let site = TestServer::serve_on(
        listener,
        vec![
            ("/", ok("text/html", page.as_bytes())),
            (
                "/login",
                redirect_status(307, "Temporary Redirect", &local_url),
            ),
        ],
    );
    let page_url = format!("http://localhost:{}/", origin.port());
    let (_fixture, mut client, session) = open_page("tinybrowser-pna-form-307", &page_url);
    let login = site.wait("/login");
    assert!(
        login.starts_with("POST /login"),
        "the form reaches the server as a POST: {login}"
    );
    let secret = local.wait("/secret").to_ascii_lowercase();
    assert!(
        secret.starts_with("post /secret"),
        "a 307 keeps the method: {secret}"
    );
    assert!(
        secret.contains("content-type: application/x-www-form-urlencoded\r\n")
            && secret.contains("content-length: 6\r\n"),
        "a 307 keeps the body: {secret}"
    );
    poll_until("the loopback document", || {
        (evaluate(&mut client, &session, "location.href") == json!(local_url)).then_some(())
    });
}

// https://wicg.github.io/private-network-access/#integration-with-html
#[test]
fn an_embedder_document_in_a_fresh_tab_reaches_the_local_network() {
    let frame = TestServer::start(
        vec![("/", ok("text/html", b"<!doctype html><title>frame</title>"))],
        None,
    );
    let html = format!(
        r#"<!doctype html><body><iframe src="http://{}/"></iframe>"#,
        frame.address()
    );
    let mut fixture = Fixture::new("tinybrowser-pna-embedder-document");
    fixture.spawn_daemon();
    fixture.wait_json();
    let mut client = fixture.connect();
    let created = client
        .call("Target.createTarget", &json!({"url": "about:blank"}), None)
        .expect("create");
    let target_id = created["targetId"].as_str().expect("id").to_owned();
    let session = attach(&mut client, &target_id);
    client
        .call(
            "Page.setDocumentContent",
            &json!({"frameId": "main", "html": html}),
            Some(&session),
        )
        .expect("set content");
    evaluate(&mut client, &session, "1");
    let request = frame.wait("/");
    assert!(
        request.starts_with("GET / HTTP/1.1"),
        "the iframe reached the local server: {request}"
    );
}
