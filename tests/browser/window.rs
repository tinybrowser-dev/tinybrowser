// https://html.spec.whatwg.org/multipage/nav-history-apis.html#window-open-steps

use std::time::Duration;

use serde_json::json;

use crate::fixture::{
    Fixture, Page, TestServer, attach, evaluate, ok, open_page, poll_until, server,
};

fn open_popup(
    page_host: &str,
    head: &str,
    features: &str,
) -> (TestServer, String, Fixture, cdp::Client, String) {
    let popup = TestServer::start(vec![("/", ok("text/html", b"<!doctype html>peer"))], None);
    let target = format!("http://localhost:{}/", popup.address().port());
    let (listener, address) = server();
    let page = format!(
        r#"<!doctype html><html><head>{head}</head><body>
<script>window.__popup = window.open({target:?}, "peer", {features:?});</script>
"#
    );
    TestServer::serve_on(listener, vec![("/start", ok("text/html", page.as_bytes()))]);
    let page_origin = format!("http://{page_host}:{}", address.port());
    let (fixture, client, session) =
        open_page("tinybrowser-window-open", &format!("{page_origin}/start"));
    (popup, page_origin, fixture, client, session)
}

#[test]
fn a_cross_site_popup_sends_the_openers_origin_as_referrer() {
    let (popup, origin, _fixture, mut client, session) = open_popup("127.0.0.1", "", "");
    let head = popup.wait("/").to_ascii_lowercase();
    assert!(
        head.contains(&format!("referer: {origin}/")),
        "the popup carries the opener's origin: {head}"
    );
    assert!(head.contains("sec-fetch-site: cross-site"), "{head}");
    assert_eq!(
        evaluate(&mut client, &session, "window.__popup !== null"),
        json!(true),
        "with `noopener` absent the call returns a `WindowProxy`"
    );
}

#[test]
fn the_openers_referrer_policy_decides_how_much_travels() {
    let (popup, origin, _fixture, _client, _session) = open_popup(
        "127.0.0.1",
        r#"<meta name="referrer" content="unsafe-url">"#,
        "",
    );
    let head = popup.wait("/").to_ascii_lowercase();
    assert!(
        head.contains(&format!("referer: {origin}/start")),
        "`unsafe-url` sends the full opener URL: {head}"
    );
    assert!(head.contains("sec-fetch-site: cross-site"), "{head}");
}

#[test]
fn noreferrer_opens_the_popup_without_a_referrer() {
    let (popup, _origin, _fixture, _client, _session) = open_popup("127.0.0.1", "", "noreferrer");
    let head = popup.wait("/").to_ascii_lowercase();
    assert!(
        !head.contains("referer:"),
        "`noreferrer` withholds the header: {head}"
    );
    assert!(head.contains("sec-fetch-site: cross-site"), "{head}");
}

#[test]
fn a_same_site_popup_is_same_site_and_not_same_origin() {
    let (popup, origin, _fixture, _client, _session) = open_popup("localhost", "", "");
    let head = popup.wait("/").to_ascii_lowercase();
    assert!(
        head.contains(&format!("referer: {origin}/")),
        "the popup carries the opener's origin: {head}"
    );
    assert!(head.contains("sec-fetch-site: same-site"), "{head}");
}

// https://html.spec.whatwg.org/multipage/document-sequences.html#the-rules-for-choosing-a-navigable
// https://html.spec.whatwg.org/multipage/nav-history-apis.html#window-open-steps
#[test]
fn a_named_popup_is_reused_and_navigated() {
    let popup = TestServer::start(
        vec![
            ("/first", ok("text/html", b"<!doctype html>first")),
            ("/second", ok("text/html", b"<!doctype html>second")),
        ],
        None,
    );
    let port = popup.address().port();
    let (listener, address) = server();
    let page = format!(
        r#"<!doctype html><script>
window.__first = window.open('http://localhost:{port}/first', "shared");
</script>"#
    );
    TestServer::serve_on(listener, vec![("/start", ok("text/html", page.as_bytes()))]);
    let (_fixture, mut client, session) = open_page(
        "tinybrowser-window-open",
        &format!("http://127.0.0.1:{}/start", address.port()),
    );
    popup.wait_count("/first", 1);
    let second = format!(
        r#"window.__second = window.open('http://localhost:{port}/second', "shared");
           window.__first === window.__second"#
    );
    assert_eq!(
        evaluate(&mut client, &session, &second),
        json!(true),
        "the second call with the same name selects the first tab"
    );
    popup.wait_count("/second", 1);
    assert_eq!(
        popup.history("/first").len(),
        1,
        "the reused name did not open a second tab"
    );
    assert_eq!(
        popup.history("/second").len(),
        1,
        "the selected tab navigated to the second URL"
    );
}

// https://html.spec.whatwg.org/multipage/browsing-the-web.html#set-the-ongoing-navigation
fn retarget_popup(hold: Option<&'static str>) -> (TestServer, Fixture, cdp::Client, String) {
    let report = |name: &str| {
        format!(
            "<!doctype html><script>
fetch('/state').finally(() => opener.postMessage({name:?}, '*'));
</script>"
        )
    };
    let page = "<!doctype html><script>
window.__heard = [];
window.addEventListener('message', (event) => window.__heard.push(event.data));
fetch('/state').then(() => {
    window.__popup = window.open('/first');
    window.__popup.location = '/second';
});
</script>";
    let server = TestServer::start(
        vec![
            ("/start", ok("text/html", page.as_bytes())),
            (
                "/state",
                ok("text/html", b"").header("Clear-Site-Data", "\"clientHints\""),
            ),
            ("/first", ok("text/html", report("first").as_bytes())),
            ("/second", ok("text/html", report("second").as_bytes())),
        ],
        hold,
    );
    let (fixture, client, session) = open_page(
        "tinybrowser-window-retarget",
        &format!("http://{}/start", server.address()),
    );
    (server, fixture, client, session)
}

fn wait_for_the_second_document(client: &mut cdp::Client, session: &str) {
    poll_until("the second document reports to its opener", || {
        (evaluate(client, session, "window.__heard.join()") == json!("second")).then_some(())
    });
    assert_eq!(
        evaluate(client, session, "window.__popup.location.pathname"),
        json!("/second")
    );
}

#[test]
fn a_popup_navigated_while_it_loads_shows_only_the_second_url() {
    let (_server, _fixture, mut client, session) = retarget_popup(None);
    wait_for_the_second_document(&mut client, &session);
}

#[test]
fn a_late_response_does_not_replace_the_navigation_that_followed_it() {
    let (server, _fixture, mut client, session) = retarget_popup(Some("/first"));
    wait_for_the_second_document(&mut client, &session);
    server.release();
    evaluate(
        &mut client,
        &session,
        "window.__popup.fetch('/state').then(() => window.__heard.push('settled'))",
    );
    poll_until("the popup still runs scripts", || {
        (evaluate(&mut client, &session, "window.__heard.join()") == json!("second,settled"))
            .then_some(())
    });
    assert_eq!(
        evaluate(&mut client, &session, "window.__popup.location.pathname"),
        json!("/second")
    );
}

#[test]
fn a_replaced_navigation_never_shows_its_document() {
    let (server, _fixture, mut client, session) = retarget_popup(Some("/second"));
    server.wait("/second");
    assert_eq!(
        evaluate(&mut client, &session, "window.__heard.length"),
        json!(0)
    );
    server.release();
    wait_for_the_second_document(&mut client, &session);
}

// https://html.spec.whatwg.org/multipage/nav-history-apis.html#window-open-steps
#[test]
fn opening_the_current_context_with_no_url_keeps_its_document() {
    let (listener, address) = server();
    let page = "<!doctype html><title>stay</title><script>\
        window.__marker = 1;\
        window.__self = window.open('', '_self');\
        window.__top = window.open('', '_top');\
        </script>";
    TestServer::serve_on(listener, vec![("/start", ok("text/html", page.as_bytes()))]);
    let (_fixture, mut client, session) = open_page(
        "tinybrowser-window-open",
        &format!("http://127.0.0.1:{}/start", address.port()),
    );
    assert_eq!(
        evaluate(
            &mut client,
            &session,
            "[window.__self === window, window.__top === window, window.__marker, document.title].join(',')"
        ),
        json!("true,true,1,stay")
    );
}

// https://html.spec.whatwg.org/multipage/browsing-the-web.html#navigate-to-a-fragment
// https://html.spec.whatwg.org/multipage/nav-history-apis.html#shared-history-push/replace-state-steps
#[test]
fn a_blank_popup_records_a_fragment_and_a_pushed_url() {
    let (listener, address) = server();
    let port = address.port();
    let page = "<!doctype html><script>window.__popup = window.open('');</script>";
    TestServer::serve_on(listener, vec![("/start", ok("text/html", page.as_bytes()))]);
    let (_fixture, mut client, _session) = open_page(
        "tinybrowser-popup-history",
        &format!("http://127.0.0.1:{port}/start"),
    );
    let popup = popup_target(&mut client, "about:blank");
    let popup_session = attach(&mut client, &popup);
    assert_eq!(
        evaluate(&mut client, &popup_session, "history.length"),
        json!(1),
        "a new popup has the initial about:blank entry"
    );

    evaluate(&mut client, &popup_session, "location.hash = 'q'");
    wait_for_value(
        &mut client,
        &popup_session,
        "location.href === 'about:blank#q' && history.length === 2",
        &json!(true),
    );
    assert_eq!(
        target_url(&mut client, &popup),
        "about:blank#q",
        "the tab records the fragment navigation"
    );

    evaluate(
        &mut client,
        &popup_session,
        "history.pushState({step: 2}, '', '#pushed')",
    );
    wait_for_value(
        &mut client,
        &popup_session,
        "location.href === 'about:blank#pushed' && history.length === 3 && history.state.step === 2",
        &json!(true),
    );
    assert_eq!(
        target_url(&mut client, &popup),
        "about:blank#pushed",
        "the tab records the pushed URL"
    );
}

// https://html.spec.whatwg.org/multipage/nav-history-apis.html#shared-history-push/replace-state-steps
#[test]
fn a_sandboxed_frame_may_push_a_path() {
    let (listener, address) = server();
    let port = address.port();
    let page = "<!doctype html><script>window.__answers = [];\
        window.addEventListener('message', function (event) { window.__answers.push(String(event.data)); });\
        </script><iframe sandbox=\"allow-scripts\" src=\"/frame\"></iframe>";
    let frame = "<!doctype html><script>\
        try { history.pushState({pushed: 1}, '', '/moved'); }\
        catch (error) { parent.postMessage('threw:' + error.name, '*'); }\
        parent.postMessage('ok:' + location.pathname + ':' + history.length, '*');\
        </script>";
    TestServer::serve_on(
        listener,
        vec![
            ("/start", ok("text/html", page.as_bytes())),
            ("/frame", ok("text/html", frame.as_bytes())),
        ],
    );
    let (_fixture, mut client, session) = open_page(
        "tinybrowser-sandboxed-history",
        &format!("http://127.0.0.1:{port}/start"),
    );

    wait_for_value(&mut client, &session, "window.__answers.length", &json!(1));
    assert_eq!(
        evaluate(&mut client, &session, "window.__answers[0]"),
        json!("ok:/moved:2"),
        "an opaque-origin frame rewrites its own path and the browser records the entry"
    );
    poll_until("the browser to record the child frame URL", || {
        child_frame_url(&mut client, &session).filter(|url| url.ends_with("/moved"))
    });
}

// https://html.spec.whatwg.org/multipage/browsing-the-web.html#navigation-must-be-a-replace
#[test]
fn a_blank_popup_keeps_a_pushed_entry_when_it_navigates() {
    let (listener, address) = server();
    let port = address.port();
    let page = "<!doctype html><script>window.__popup = window.open('');</script>";
    TestServer::serve_on(
        listener,
        vec![
            ("/start", ok("text/html", page.as_bytes())),
            ("/next", ok("text/html", b"<!doctype html>next")),
        ],
    );
    let (_fixture, mut client, _session) = open_page(
        "tinybrowser-popup-replace",
        &format!("http://127.0.0.1:{port}/start"),
    );
    let popup = popup_target(&mut client, "about:blank");
    let popup_session = attach(&mut client, &popup);

    evaluate(
        &mut client,
        &popup_session,
        "history.pushState({step: 1}, '', '#pushed')",
    );
    wait_for_value(
        &mut client,
        &popup_session,
        "history.length === 2 && location.href === 'about:blank#pushed'",
        &json!(true),
    );

    evaluate(
        &mut client,
        &popup_session,
        &format!("location.href = 'http://127.0.0.1:{port}/next'"),
    );
    crate::fixture::wait_for_load(&mut client, &popup_session, Duration::from_secs(10));
    wait_for_value(
        &mut client,
        &popup_session,
        &format!("location.href === 'http://127.0.0.1:{port}/next' && history.length === 2"),
        &json!(true),
    );

    evaluate(&mut client, &popup_session, "history.back()");
    let after_back = poll_until("the popup to traverse back", || {
        let state = evaluate(
            &mut client,
            &popup_session,
            "[location.href, history.length].join('|')",
        );
        (state != json!(format!("http://127.0.0.1:{port}/next|2"))).then_some(state)
    });
    assert_eq!(
        after_back,
        json!("about:blank|2"),
        "the traversal replaces the pushed entry with the navigation and keeps the first entry"
    );
    assert_eq!(target_url(&mut client, &popup), "about:blank");
}

fn popup_target(client: &mut cdp::Client, url: &str) -> String {
    poll_until(&format!("a target at {url}"), || {
        target_infos(client)
            .iter()
            .find(|target| target["url"].as_str() == Some(url))
            .and_then(|target| target["targetId"].as_str())
            .map(str::to_owned)
    })
}

fn target_url(client: &mut cdp::Client, target_id: &str) -> String {
    target_infos(client)
        .iter()
        .find(|target| target["targetId"].as_str() == Some(target_id))
        .and_then(|target| target["url"].as_str())
        .unwrap_or_default()
        .to_owned()
}

fn target_infos(client: &mut cdp::Client) -> Vec<serde_json::Value> {
    client
        .call("Target.getTargets", &json!({}), None)
        .expect("targets")["targetInfos"]
        .as_array()
        .cloned()
        .unwrap_or_default()
}

fn child_frame_url(client: &mut cdp::Client, session: &str) -> Option<String> {
    let tree = client
        .call("Page.getFrameTree", &json!({}), Some(session))
        .expect("frame tree");
    tree["frameTree"]["childFrames"].as_array()?.first()?["frame"]["url"]
        .as_str()
        .map(str::to_owned)
}

// https://html.spec.whatwg.org/multipage/browsers.html#sandboxed-auxiliary-navigation-browsing-context-flag
#[test]
fn a_sandbox_without_allow_popups_cannot_open_a_context_by_spelling() {
    let popup = TestServer::start(
        vec![
            ("/allowed", ok("text/html", b"<!doctype html>allowed")),
            ("/blank", ok("text/html", b"<!doctype html>blank")),
            ("/upper", ok("text/html", b"<!doctype html>upper")),
            ("/named", ok("text/html", b"<!doctype html>named")),
        ],
        None,
    );
    let port = popup.address().port();
    let frame = |sandbox: &str, script: &str| {
        format!("<iframe sandbox=\"{sandbox}\" srcdoc=\"<script>{script}</script>\"></iframe>")
    };
    let page = format!(
        "<!doctype html><script>\
         window.__answers = [];\
         window.addEventListener('message', function (event) {{\
           window.__answers.push(String(event.data));\
         }});\
         </script>{}{}{}",
        frame(
            "allow-scripts allow-popups",
            &format!(
                "parent.postMessage('allowed:' + (window.open('http://localhost:{port}/allowed', '_blank') !== null), '*')"
            ),
        ),
        frame(
            "allow-scripts",
            &format!(
                "parent.postMessage(['refused', \
                 window.open('http://localhost:{port}/blank', '_blank') === null, \
                 window.open('http://localhost:{port}/upper', '_BLANK') === null, \
                 window.open('http://localhost:{port}/named', '_new') === null].join(','), '*')"
            ),
        ),
        frame(
            "allow-scripts",
            "parent.postMessage('self:' + (window.open('', '_self') === window), '*')",
        ),
    );
    let (listener, address) = server();
    TestServer::serve_on(listener, vec![("/start", ok("text/html", page.as_bytes()))]);
    let (_fixture, mut client, session) = open_page(
        "tinybrowser-window-open",
        &format!("http://127.0.0.1:{}/start", address.port()),
    );

    wait_for_answers(&mut client, &session);
    assert_eq!(
        evaluate(
            &mut client,
            &session,
            "window.__answers.slice().sort().join('|')"
        ),
        json!("allowed:true|refused,true,true,true|self:true")
    );
    popup.wait("/allowed");
    std::thread::sleep(std::time::Duration::from_millis(300));
    for path in ["/blank", "/upper", "/named"] {
        assert!(!popup.requested(path), "{path} opened without allow-popups");
    }
}

// https://html.spec.whatwg.org/multipage/nav-history-apis.html#get-noopener-for-window-open
#[test]
fn a_blob_popup_compares_its_entry_with_the_top_level_origin() {
    let (listener, address) = server();
    let port = address.port();
    let page = format!(
        r#"<!doctype html><script>
window.__cross_site_refused = null;
window.addEventListener('message', function (event) {{
  window.__cross_site_refused = event.data;
}});
const blob = new Blob(['<!doctype html>same'], {{type: 'text/html'}});
window.__same_site = window.open(URL.createObjectURL(blob), '_blank');
</script>
<iframe src="http://localhost:{port}/frame"></iframe>"#
    );
    let frame = "<!doctype html><script>
const blob = new Blob(['<!doctype html>peer'], {type: 'text/html'});
parent.postMessage(String(window.open(URL.createObjectURL(blob), '_blank') === null), '*');
</script>";
    TestServer::serve_on(
        listener,
        vec![
            ("/start", ok("text/html", page.as_bytes())),
            ("/frame", ok("text/html", frame.as_bytes())),
        ],
    );
    let (_fixture, mut client, session) = open_page(
        "tinybrowser-window-open",
        &format!("http://127.0.0.1:{port}/start"),
    );

    assert_eq!(
        evaluate(
            &mut client,
            &session,
            "window.__same_site !== null && window.__same_site.opener != null"
        ),
        json!(true),
        "a same-site blob keeps the opener"
    );
    wait_for_value(
        &mut client,
        &session,
        "window.__cross_site_refused !== null",
        &json!(true),
    );
    assert_eq!(
        evaluate(&mut client, &session, "window.__cross_site_refused"),
        json!("true"),
        "a cross-site iframe's blob severs the opener"
    );
}

fn wait_for_value(
    client: &mut cdp::Client,
    session: &str,
    expression: &str,
    expected: &serde_json::Value,
) {
    poll_until(expression, || {
        (&evaluate(client, session, expression) == expected).then_some(())
    });
}

fn wait_for_answers(client: &mut cdp::Client, session: &str) {
    poll_until("the sandboxed frames to report", || {
        (evaluate(client, session, "window.__answers.length") == json!(3)).then_some(())
    });
}

// https://html.spec.whatwg.org/multipage/nav-history-apis.html#dom-name
#[test]
fn a_browser_tab_reports_the_name_it_was_opened_with() {
    let popup = TestServer::start(
        vec![(
            "/",
            ok(
                "text/html",
                b"<!doctype html><script>fetch('/report?name=' + encodeURIComponent(window.name));</script>",
            ),
        )],
        None,
    );
    let port = popup.address().port();
    let (listener, address) = server();
    let page =
        format!("<!doctype html><script>window.open('http://localhost:{port}/', 'peer');</script>");
    TestServer::serve_on(listener, vec![("/start", ok("text/html", page.as_bytes()))]);
    let (_fixture, _client, _session) = open_page(
        "tinybrowser-window-name",
        &format!("http://127.0.0.1:{}/start", address.port()),
    );
    popup.wait("/report?name=peer");
}

// https://html.spec.whatwg.org/multipage/document-sequences.html#the-rules-for-choosing-a-navigable
#[test]
fn a_name_a_page_sets_is_what_the_group_opens_again() {
    let popup = TestServer::start(
        vec![
            (
                "/one",
                ok(
                    "text/html",
                    b"<!doctype html><script>window.name = 'later'; fetch('/ready');</script>",
                ),
            ),
            ("/two", ok("text/html", b"<!doctype html>two")),
        ],
        None,
    );
    let port = popup.address().port();
    let (listener, address) = server();
    let page = format!(
        "<!doctype html><script>\
         window.__first = window.open('http://localhost:{port}/one', '_blank');\
         </script>"
    );
    TestServer::serve_on(listener, vec![("/start", ok("text/html", page.as_bytes()))]);
    let (_fixture, mut client, session) = open_page(
        "tinybrowser-window-name",
        &format!("http://127.0.0.1:{}/start", address.port()),
    );
    popup.wait("/ready");
    let second = format!(
        "window.__second = window.open('http://localhost:{port}/two', 'later');\
         window.__second === window.__first"
    );
    assert_eq!(
        evaluate(&mut client, &session, &second),
        json!(true),
        "the name the popup set selects that tab instead of opening a new one"
    );
    popup.wait("/two");
    assert_eq!(
        popup.history("/one").len(),
        1,
        "the reused tab was navigated, not replaced"
    );
}

// https://html.spec.whatwg.org/multipage/browsing-the-web.html#resetBCName
#[test]
fn a_popups_name_follows_the_opener_it_was_opened_with() {
    for (features, first_name, second_name) in [("", "peer", "peer"), ("noopener", "", "")] {
        let second = TestServer::start(
            vec![(
                "/second",
                ok(
                    "text/html",
                    b"<!doctype html><script>fetch('/report?name=' + encodeURIComponent(window.name));</script>",
                ),
            )],
            None,
        );
        let second_port = second.address().port();
        let first_page = format!(
            "<!doctype html><script>\
             fetch('/first?name=' + encodeURIComponent(window.name)).then(function () {{\
               location.href = 'http://localhost:{second_port}/second';\
             }});\
             </script>"
        );
        let first = TestServer::start(
            vec![("/first", ok("text/html", first_page.as_bytes()))],
            None,
        );
        let first_port = first.address().port();
        let (listener, address) = server();
        let page = format!(
            "<!doctype html><script>\
             window.open('http://localhost:{first_port}/first', 'peer', {features:?});\
             </script>"
        );
        TestServer::serve_on(listener, vec![("/start", ok("text/html", page.as_bytes()))]);
        let (_fixture, _client, _session) = open_page(
            "tinybrowser-window-name",
            &format!("http://127.0.0.1:{}/start", address.port()),
        );
        first.wait(&format!("/first?name={first_name}"));
        second.wait("/second");
        second.wait(&format!("/report?name={second_name}"));
    }
}

// https://html.spec.whatwg.org/multipage/browsing-the-web.html#resetBCName
#[test]
fn a_target_name_is_restored_by_history_traversal() {
    let second = TestServer::start(
        vec![(
            "/second",
            ok(
                "text/html",
                b"<!doctype html><script>\
                  fetch('/seen?where=second&name=' + encodeURIComponent(window.name)).then(function () {\
                    if (!sessionStorage.getItem('visited')) {\
                      sessionStorage.setItem('visited', '1');\
                      history.back();\
                    }\
                  });\
                  </script>",
            ),
        )],
        None,
    );
    let second_port = second.address().port();
    let first_page = format!(
        "<!doctype html><script>\
         if (!sessionStorage.getItem('named')) {{\
           sessionStorage.setItem('named', '1');\
           window.name = 'peer';\
         }}\
         fetch('/seen?where=first&name=' + encodeURIComponent(window.name)).then(function () {{\
           if (!sessionStorage.getItem('visited')) {{\
             sessionStorage.setItem('visited', '1');\
             location.href = 'http://localhost:{second_port}/second';\
           }} else if (!sessionStorage.getItem('forwarded')) {{\
             sessionStorage.setItem('forwarded', '1');\
             history.forward();\
           }}\
         }});\
         </script>"
    );
    let first = TestServer::start(
        vec![("/first", ok("text/html", first_page.as_bytes()))],
        None,
    );
    let first_port = first.address().port();
    let (listener, address) = server();
    let page = format!(
        "<!doctype html><script>\
         window.open('http://localhost:{first_port}/first', '_blank', 'noopener');\
         </script>"
    );
    TestServer::serve_on(listener, vec![("/start", ok("text/html", page.as_bytes()))]);
    let (_fixture, _client, _session) = open_page(
        "tinybrowser-history-name",
        &format!("http://127.0.0.1:{}/start", address.port()),
    );
    first.wait_count("/seen?where=first&name=peer", 1);
    second.wait("/seen?where=second&name=");
    first.wait_count("/seen?where=first&name=peer", 2);
    second.wait_count("/seen?where=second&name=", 2);
}

// https://html.spec.whatwg.org/multipage/browsing-the-web.html#resetBCName
#[test]
fn the_next_documents_name_does_not_overwrite_the_entry_behind_it() {
    let second = TestServer::start(
        vec![(
            "/second",
            ok(
                "text/html",
                b"<!doctype html><script>\
                  window.name = 'second';\
                  fetch('/seen?where=second&name=' + encodeURIComponent(window.name)).then(function () {\
                    history.back();\
                  });\
                  </script>",
            ),
        )],
        None,
    );
    let second_port = second.address().port();
    let first_page = format!(
        "<!doctype html><script>\
         if (!sessionStorage.getItem('named')) {{\
           sessionStorage.setItem('named', '1');\
           window.name = 'first';\
         }}\
         fetch('/seen?where=first&name=' + encodeURIComponent(window.name)).then(function () {{\
           if (!sessionStorage.getItem('left')) {{\
             sessionStorage.setItem('left', '1');\
             location.href = 'http://localhost:{second_port}/second';\
           }}\
         }});\
         </script>"
    );
    let first = TestServer::start(
        vec![("/first", ok("text/html", first_page.as_bytes()))],
        None,
    );
    let first_port = first.address().port();
    let (listener, address) = server();
    let page = format!(
        "<!doctype html><script>\
         window.open('http://localhost:{first_port}/first', '_blank', 'noopener');\
         </script>"
    );
    TestServer::serve_on(listener, vec![("/start", ok("text/html", page.as_bytes()))]);
    let (_fixture, _client, _session) = open_page(
        "tinybrowser-history-name",
        &format!("http://127.0.0.1:{}/start", address.port()),
    );
    first.wait_count("/seen?where=first&name=first", 1);
    second.wait("/seen?where=second&name=second");
    first.wait_count("/seen?where=first&name=first", 2);
}

// https://html.spec.whatwg.org/multipage/browsing-the-web.html#resetBCName
#[test]
fn a_browser_navigation_keeps_the_entrys_name() {
    let second = TestServer::start(
        vec![(
            "/second",
            ok(
                "text/html",
                b"<!doctype html><script>fetch('/seen?where=second');</script>",
            ),
        )],
        None,
    );
    let second_port = second.address().port();
    let first_page = "<!doctype html><script>\
        if (!sessionStorage.getItem('named')) {\
          sessionStorage.setItem('named', '1');\
          window.name = 'kept';\
          history.pushState({}, '', '/first#kept');\
        }\
        fetch('/seen?where=first&name=' + encodeURIComponent(window.name));\
        </script>";
    let first = TestServer::start(
        vec![("/first", ok("text/html", first_page.as_bytes()))],
        None,
    );
    let first_port = first.address().port();
    let (_fixture, mut client, session) = open_page(
        "tinybrowser-history-name",
        &format!("http://localhost:{first_port}/first"),
    );
    first.wait("/seen?where=first&name=kept");
    client
        .call(
            "Page.navigate",
            &json!({"url": format!("http://localhost:{second_port}/second")}),
            Some(&session),
        )
        .expect("navigate");
    second.wait("/seen?where=second");
    evaluate(&mut client, &session, "history.back()");
    first.wait_count("/seen?where=first&name=kept", 2);
}

// https://html.spec.whatwg.org/multipage/browsing-the-web.html#resetBCName
#[test]
fn a_traversal_restores_the_name_the_group_opens() {
    let pages = TestServer::start(
        vec![
            (
                "/one",
                ok(
                    "text/html",
                    b"<!doctype html><script>\
                      fetch('/ready?where=one');\
                      if (sessionStorage.getItem('came-back')) {\
                        fetch('/ready?where=back');\
                      } else {\
                        sessionStorage.setItem('came-back', '1');\
                        onload = function () { setTimeout(function () { location.href = '/two'; }); };\
                      }\
                      </script>",
                ),
            ),
            (
                "/two",
                ok(
                    "text/html",
                    b"<!doctype html><script>\
                      window.name = 'other';\
                      fetch('/ready?where=two').then(function () { history.back(); });\
                      </script>",
                ),
            ),
            ("/check", ok("text/html", b"<!doctype html>check")),
        ],
        None,
    );
    let port = pages.address().port();
    let (listener, address) = server();
    let page = format!(
        "<!doctype html><script>\
         window.__first = window.open('http://localhost:{port}/one', 'peer');\
         </script>"
    );
    TestServer::serve_on(listener, vec![("/start", ok("text/html", page.as_bytes()))]);
    let (_fixture, mut client, session) = open_page(
        "tinybrowser-window-name",
        &format!("http://127.0.0.1:{}/start", address.port()),
    );
    pages.wait("/ready?where=one");
    pages.wait("/ready?where=two");
    pages.wait("/ready?where=back");
    assert_eq!(
        evaluate(
            &mut client,
            &session,
            &format!(
                "window.__peer = window.open('http://localhost:{port}/check', 'peer');\
                 window.__peer === window.__first"
            ),
        ),
        json!(true),
        "the traversal did not restore the browsing context's name"
    );
    pages.wait("/check");
    assert_eq!(
        evaluate(
            &mut client,
            &session,
            "window.__stale = window.open('', 'other');\
             window.__stale === window.__first",
        ),
        json!(false),
        "the replaced name still selects the traversed tab"
    );
}

// https://html.spec.whatwg.org/multipage/browsers.html#popup-sandboxing-flag-set
#[test]
fn a_sandboxed_popup_inherits_its_flags_in_the_browser_tab() {
    let popup = TestServer::start(
        vec![(
            "/",
            ok(
                "text/html",
                b"<!doctype html><script>\
                  let storage = 'ok';\
                  try { localStorage.setItem('k', 'v'); } catch (error) { storage = error.name; }\
                  fetch('/report?origin=' + encodeURIComponent(window.origin) + '&storage=' + storage);\
                  </script>",
            ),
        )],
        None,
    );
    let port = popup.address().port();
    let (listener, address) = server();
    let page = format!(
        "<!doctype html><iframe sandbox=\"allow-scripts allow-popups\" \
         srcdoc=\"<script>window.open('http://localhost:{port}/', '_blank')</script>\"></iframe>"
    );
    TestServer::serve_on(listener, vec![("/start", ok("text/html", page.as_bytes()))]);
    let (_fixture, _client, _session) = open_page(
        "tinybrowser-window-sandbox",
        &format!("http://127.0.0.1:{}/start", address.port()),
    );
    popup.wait("/report?origin=null&storage=SecurityError");
}

// https://html.spec.whatwg.org/multipage/browsers.html#sandbox-propagates-to-auxiliary-browsing-contexts-flag
#[test]
fn an_escaping_sandbox_popup_starts_unsandboxed() {
    let popup = TestServer::start(
        vec![(
            "/",
            ok(
                "text/html",
                b"<!doctype html><script>\
                  let storage = 'ok';\
                  try { localStorage.setItem('k', 'v'); } catch (error) { storage = error.name; }\
                  fetch('/report?origin=' + encodeURIComponent(window.origin) + '&storage=' + storage);\
                  </script>",
            ),
        )],
        None,
    );
    let port = popup.address().port();
    let (listener, address) = server();
    let page = format!(
        "<!doctype html><iframe sandbox=\"allow-scripts allow-popups allow-popups-to-escape-sandbox\" \
         srcdoc=\"<script>window.open('http://localhost:{port}/', '_blank')</script>\"></iframe>"
    );
    TestServer::serve_on(listener, vec![("/start", ok("text/html", page.as_bytes()))]);
    let (_fixture, _client, _session) = open_page(
        "tinybrowser-window-sandbox",
        &format!("http://127.0.0.1:{}/start", address.port()),
    );
    let expected = format!("/report?origin=http%3A%2F%2Flocalhost%3A{port}&storage=ok");
    popup.wait(&expected);
}

// https://html.spec.whatwg.org/multipage/browsers.html#popup-sandboxing-flag-set
#[test]
fn a_renderer_hosted_popup_keeps_its_flags_after_a_navigation() {
    let (listener, address) = server();
    let next = "<!doctype html><script>\
        try { opener.top.location.href = '/hijacked'; } catch (error) {}\
        setTimeout(function () { fetch('/report?attempted=1'); }, 0);\
        </script>";
    let page = "<!doctype html><iframe sandbox=\"allow-scripts allow-popups allow-same-origin\" \
        srcdoc=\"<script>window.open('/next', '_blank')</script>\"></iframe>";
    let pages = TestServer::serve_on(
        listener,
        vec![
            ("/start", ok("text/html", page.as_bytes())),
            ("/next", ok("text/html", next.as_bytes())),
            ("/hijacked", ok("text/html", b"<!doctype html>hijacked")),
        ],
    );
    let (_fixture, _client, _session) = open_page(
        "tinybrowser-window-sandbox",
        &format!("http://127.0.0.1:{}/start", address.port()),
    );
    pages.wait("/report?attempted=1");
    assert!(
        !pages.requested("/hijacked"),
        "a sandboxed popup without `allow-top-navigation` cannot navigate its opener's top level"
    );
}

// https://html.spec.whatwg.org/multipage/browsing-the-web.html#resetBCName
#[test]
fn a_scripted_name_does_not_survive_a_cross_origin_navigation() {
    let second = TestServer::start(
        vec![(
            "/second",
            ok(
                "text/html",
                b"<!doctype html><script>fetch('/report?name=' + encodeURIComponent(window.name));</script>",
            ),
        )],
        None,
    );
    let second_port = second.address().port();
    let first_page = format!(
        "<!doctype html><script>\
         window.name = 'later';\
         fetch('/first?name=' + encodeURIComponent(window.name)).then(function () {{\
           location.href = 'http://localhost:{second_port}/second';\
         }});\
         </script>"
    );
    let first = TestServer::start(
        vec![("/first", ok("text/html", first_page.as_bytes()))],
        None,
    );
    let first_port = first.address().port();
    let (listener, address) = server();
    let page = format!(
        "<!doctype html><script>\
         window.open('http://localhost:{first_port}/first', '_blank', 'noopener');\
         </script>"
    );
    TestServer::serve_on(listener, vec![("/start", ok("text/html", page.as_bytes()))]);
    let (_fixture, _client, _session) = open_page(
        "tinybrowser-window-name",
        &format!("http://127.0.0.1:{}/start", address.port()),
    );
    first.wait("/first?name=later");
    second.wait("/second");
    second.wait("/report?name=");
}

// https://html.spec.whatwg.org/multipage/browsers.html#popup-sandboxing-flag-set
#[test]
fn a_sandboxed_popup_stays_sandboxed_after_its_own_navigation() {
    let popup = TestServer::start(
        vec![
            (
                "/start",
                ok(
                    "text/html",
                    b"<!doctype html><script>\
                      fetch('/step').then(function () { location.href = '/next'; });\
                      </script>",
                ),
            ),
            (
                "/next",
                ok(
                    "text/html",
                    b"<!doctype html><script>\
                      let storage = 'ok';\
                      try { localStorage.setItem('k', 'v'); } catch (error) { storage = error.name; }\
                      fetch('/report?origin=' + encodeURIComponent(window.origin) + '&storage=' + storage);\
                      </script>",
                ),
            ),
        ],
        None,
    );
    let port = popup.address().port();
    let (listener, address) = server();
    let page = format!(
        "<!doctype html><iframe sandbox=\"allow-scripts allow-popups\" \
         srcdoc=\"<script>window.open('http://localhost:{port}/start', '_blank')</script>\"></iframe>"
    );
    TestServer::serve_on(listener, vec![("/start", ok("text/html", page.as_bytes()))]);
    let (_fixture, _client, _session) = open_page(
        "tinybrowser-window-sandbox",
        &format!("http://127.0.0.1:{}/start", address.port()),
    );
    popup.wait("/step");
    popup.wait("/next");
    popup.wait("/report?origin=null&storage=SecurityError");
}

// https://html.spec.whatwg.org/multipage/browsing-the-web.html#resetBCName
#[test]
fn a_name_the_new_document_sets_survives_its_mount() {
    let popup = TestServer::start(
        vec![
            (
                "/first",
                ok(
                    "text/html",
                    b"<!doctype html><script>\
                      window.name = 'chosen';\
                      fetch('/first?name=' + encodeURIComponent(window.name));\
                      </script>",
                ),
            ),
            (
                "/second",
                ok(
                    "text/html",
                    b"<!doctype html><script>fetch('/report?name=' + encodeURIComponent(window.name));</script>",
                ),
            ),
        ],
        None,
    );
    let port = popup.address().port();
    let (listener, address) = server();
    let page = format!(
        "<!doctype html><script>\
         window.open('http://localhost:{port}/first', '_blank', 'noopener');\
         </script>"
    );
    TestServer::serve_on(listener, vec![("/start", ok("text/html", page.as_bytes()))]);
    let (_fixture, mut client, _session) = open_page(
        "tinybrowser-window-name",
        &format!("http://127.0.0.1:{}/start", address.port()),
    );
    popup.wait("/first?name=chosen");
    let first = format!("http://localhost:{port}/first");
    let targets = client
        .call("Target.getTargets", &json!({}), None)
        .expect("targets");
    let target_id = targets["targetInfos"]
        .as_array()
        .expect("target list")
        .iter()
        .find(|target| target["url"].as_str() == Some(first.as_str()))
        .and_then(|target| target["targetId"].as_str())
        .expect("the popup target")
        .to_owned();
    let popup_session = crate::fixture::attach(&mut client, &target_id);
    client
        .call(
            "Page.navigate",
            &json!({"url": format!("http://localhost:{port}/second")}),
            Some(&popup_session),
        )
        .expect("navigate the popup");
    popup.wait("/second");
    popup.wait("/report?name=chosen");
}

// https://html.spec.whatwg.org/multipage/semantics.html#attr-meta-http-equiv-refresh
#[test]
fn a_refresh_delay_beyond_the_clock_never_fires() {
    let page = "<!doctype html><meta http-equiv=\"refresh\" content=\"99999999999999999999;url=/next\"><title>overflow</title>";
    let (listener, origin) = server();
    let served = TestServer::serve_on(
        listener,
        vec![
            ("/page/index.html", ok("text/html", page.as_bytes())),
            (
                "/page/next",
                ok("text/html", b"<!doctype html><title>next</title>"),
            ),
        ],
    );
    let (_fixture, mut client, session) = open_page(
        "tinybrowser-refresh-overflow",
        &format!("http://{origin}/page/index.html"),
    );

    std::thread::sleep(Duration::from_millis(500));
    assert_eq!(
        evaluate(&mut client, &session, "location.pathname"),
        json!("/page/index.html"),
        "the saturated delay never fires"
    );
    assert!(
        served.history("/page/next").is_empty(),
        "the page never asks for its refresh target"
    );
}

// https://html.spec.whatwg.org/multipage/browsers.html#popup-sandboxing-flag-set
fn sibling_navigation(sandboxed: bool) -> Vec<String> {
    let victim = TestServer::start(
        vec![
            (
                "/one",
                ok("text/html", b"<!doctype html><title>one</title>"),
            ),
            (
                "/two",
                ok("text/html", b"<!doctype html><title>two</title>"),
            ),
        ],
        None,
    );
    let popup_page = format!(
        "<!doctype html><script>setTimeout(() => {{ window.open('http://{}/two', 'victim'); }}, 500);</script>",
        victim.address()
    );
    let popup = TestServer::start(
        vec![("/popup", ok("text/html", popup_page.as_bytes()))],
        None,
    );
    let sandbox = if sandboxed {
        r#" sandbox="allow-scripts allow-popups""#
    } else {
        ""
    };
    let page = format!(
        r#"<!doctype html><script>window.open('http://{victim}/one', 'victim');</script>
<iframe{sandbox} srcdoc="<script>window.open('http://{popup}/popup', 'sandboxed');</script>"></iframe>"#,
        victim = victim.address(),
        popup = popup.address(),
    );
    let (listener, origin) = server();
    let _served = TestServer::serve_on(
        listener,
        vec![("/page/index.html", ok("text/html", page.as_bytes()))],
    );
    let (_fixture, _client, _session) = open_page(
        "tinybrowser-sandbox-sibling-navigation",
        &format!("http://{origin}/page/index.html"),
    );

    victim.wait("/one");
    popup.wait("/popup");
    std::thread::sleep(Duration::from_millis(1500));
    victim.history("/two")
}

fn sandboxed_frame_navigation(sandboxed: bool) -> Vec<String> {
    let victim = TestServer::start(
        vec![
            (
                "/one",
                ok("text/html", b"<!doctype html><title>one</title>"),
            ),
            (
                "/two",
                ok("text/html", b"<!doctype html><title>two</title>"),
            ),
        ],
        None,
    );
    let sandbox = if sandboxed {
        r#" sandbox="allow-scripts allow-popups""#
    } else {
        ""
    };
    let page = format!(
        r#"<!doctype html><script>window.open('http://{victim}/one', 'victim');</script>
<iframe{sandbox} srcdoc="<script>setTimeout(() => {{ window.open('http://{victim}/two', 'victim'); }}, 500);</script>"></iframe>"#,
        victim = victim.address(),
    );
    let (listener, origin) = server();
    let _served = TestServer::serve_on(
        listener,
        vec![("/page/index.html", ok("text/html", page.as_bytes()))],
    );
    let (_fixture, _client, _session) = open_page(
        "tinybrowser-sandbox-frame-navigation",
        &format!("http://{origin}/page/index.html"),
    );

    victim.wait("/one");
    std::thread::sleep(Duration::from_millis(1500));
    victim.history("/two")
}

// https://html.spec.whatwg.org/multipage/browsers.html#sandboxed-navigation-browsing-context-flag
#[test]
fn a_sandboxed_frame_cannot_navigate_a_sibling_tab_by_name() {
    assert!(
        sandboxed_frame_navigation(true).is_empty(),
        "a sandboxed frame must not navigate a tab it did not open"
    );
}

#[test]
fn an_unsandboxed_frame_may_navigate_a_sibling_tab_by_name() {
    assert_eq!(
        sandboxed_frame_navigation(false).len(),
        1,
        "an unsandboxed frame may navigate a tab in its group"
    );
}

// https://html.spec.whatwg.org/multipage/browsers.html#sandboxed-navigation-browsing-context-flag
#[test]
fn a_sandboxed_popup_cannot_navigate_a_sibling_tab_by_name() {
    assert!(
        sibling_navigation(true).is_empty(),
        "a sandboxed document must not navigate a tab it did not open"
    );
}

#[test]
fn an_unsandboxed_popup_may_navigate_a_sibling_tab_by_name() {
    assert_eq!(
        sibling_navigation(false).len(),
        1,
        "an unsandboxed document may navigate a tab in its group"
    );
}

// https://w3c.github.io/webappsec-csp/#sandbox
#[test]
fn a_csp_sandbox_without_allow_popups_cannot_open_a_popup() {
    let popup = TestServer::start(
        vec![("/popup", ok("text/html", b"<!doctype html>popup"))],
        None,
    );
    let page = format!(
        "<!doctype html><script>window.open('http://{}/popup', '_blank');</script>",
        popup.address()
    );
    let (listener, origin) = server();
    TestServer::serve_on(
        listener,
        vec![(
            "/page/index.html",
            ok("text/html", page.as_bytes())
                .header("Content-Security-Policy", "sandbox allow-scripts"),
        )],
    );
    let (_fixture, _client, _session) = open_page(
        "tinybrowser-csp-sandbox-popup",
        &format!("http://{origin}/page/index.html"),
    );
    std::thread::sleep(Duration::from_millis(800));
    assert!(
        popup.history("/popup").is_empty(),
        "a CSP sandbox without allow-popups blocks the popup"
    );
}

fn target_count(client: &mut cdp::Client) -> usize {
    client
        .call("Target.getTargets", &json!({}), None)
        .expect("targets")["targetInfos"]
        .as_array()
        .map_or(0, Vec::len)
}

fn wait_for_targets(client: &mut cdp::Client, expected: usize) {
    poll_until(&format!("the browser to have {expected} targets"), || {
        (target_count(client) == expected).then_some(())
    });
}

// https://html.spec.whatwg.org/multipage/web-messaging.html#broadcasting-to-other-browsing-contexts
#[test]
fn a_popup_and_its_opener_share_a_broadcast_channel() {
    let page = b"<!doctype html><script>\n\
const name = String(Math.round(Math.random()*1e12));\n\
window.__got = null;\n\
const channel = new BroadcastChannel(name);\n\
channel.addEventListener('message', function (event) { window.__got = event.data; });\n\
window.open('/popup', name, undefined);\n\
</script>";
    let popup = b"<!doctype html><script>\n\
const channel = new BroadcastChannel(window.name);\n\
channel.postMessage({hello: 'world', n: 7});\n\
</script>";
    let server = TestServer::start(
        vec![
            ("/", ok("text/html", page)),
            ("/popup", ok("text/html", popup)),
        ],
        None,
    );
    let origin = format!("http://{}", server.address());
    let (_fixture, mut client, session) = open_page("tinybrowser-popup-broadcast", &origin);
    wait_for_value(
        &mut client,
        &session,
        "window.__got && window.__got.hello === 'world' && window.__got.n === 7",
        &json!(true),
    );
}

// https://html.spec.whatwg.org/multipage/window-object.html#dom-window-close
#[test]
fn a_cross_origin_popup_tab_closes_itself_through_window_close() {
    let popup = b"<!doctype html><script>\n\
opener.postMessage('bye', '*');\n\
window.close();\n\
</script>";
    let (listener, address) = server();
    let port = address.port();
    let page = b"<!doctype html><script>\n\
window.addEventListener('message', function (event) { window.__said = event.data; });\n\
</script>";
    TestServer::serve_on(
        listener,
        vec![
            ("/", ok("text/html", page)),
            ("/popup", ok("text/html", popup)),
        ],
    );
    let origin = format!("http://127.0.0.1:{port}/");
    let (_fixture, mut client, session) = open_page("tinybrowser-popup-self-close", &origin);
    let baseline = target_count(&mut client);

    evaluate(
        &mut client,
        &session,
        &format!("window.__popup = window.open('http://localhost:{port}/popup', '_blank')"),
    );
    wait_for_targets(&mut client, baseline + 1);
    wait_for_value(
        &mut client,
        &session,
        "window.__said === 'bye'",
        &json!(true),
    );
    wait_for_targets(&mut client, baseline);
}

#[test]
fn an_opener_closes_its_popup_through_the_proxy() {
    let (listener, address) = server();
    let port = address.port();
    TestServer::serve_on(
        listener,
        vec![
            (
                "/",
                ok("text/html", b"<!doctype html><title>opener</title>"),
            ),
            ("/popup", ok("text/html", b"<!doctype html>peer")),
        ],
    );
    let origin = format!("http://127.0.0.1:{port}/");
    let (_fixture, mut client, session) = open_page("tinybrowser-popup-proxy-close", &origin);
    let baseline = target_count(&mut client);

    evaluate(
        &mut client,
        &session,
        &format!("window.__popup = window.open('http://localhost:{port}/popup')"),
    );
    wait_for_targets(&mut client, baseline + 1);
    evaluate(&mut client, &session, "window.__popup.close()");
    wait_for_targets(&mut client, baseline);
    wait_for_value(&mut client, &session, "window.__popup.closed", &json!(true));
}

// https://html.spec.whatwg.org/multipage/window-object.html#windowproxy-get
#[test]
fn a_same_origin_popup_exposes_the_full_window_surface() {
    let (listener, address) = server();
    let port = address.port();
    let page = "<!doctype html><script>\
        window.__marker = 'opener';\
        window.__popup = window.open('/peer', 'peer');\
        </script>";
    TestServer::serve_on(
        listener,
        vec![
            ("/start", ok("text/html", page.as_bytes())),
            (
                "/peer",
                ok(
                    "text/html",
                    b"<!doctype html><title>peer</title><script>window.__peer = 'ready';</script>",
                ),
            ),
        ],
    );
    let (_fixture, mut client, session) = open_page(
        "tinybrowser-same-origin-popup",
        &format!("http://127.0.0.1:{port}/start"),
    );
    wait_for_value(
        &mut client,
        &session,
        "window.__popup !== null && window.__popup.document.readyState === 'complete' && window.__popup.document.title === 'peer'",
        &json!(true),
    );
    let surface = evaluate(
        &mut client,
        &session,
        r"(() => {
          const popup = window.__popup;
          popup.document.title = 'changed';
          popup.name = 'renamed';
          return [
            popup !== window,
            popup.document !== document,
            popup.document.title,
            typeof popup.document.body,
            popup.opener === window,
            popup.top === popup,
            popup.window === popup,
            'document' in popup,
            popup.name,
          ].join('|');
        })()",
    );
    assert_eq!(
        surface,
        json!("true|true|changed|object|true|true|true|true|renamed"),
        "a same-origin popup exposes the real document and window identity"
    );
    let peer = client
        .call("Target.getTargets", &json!({}), None)
        .expect("targets")["targetInfos"]
        .as_array()
        .expect("targetInfos")
        .iter()
        .find(|info| {
            info["url"]
                .as_str()
                .is_some_and(|url| url.ends_with("/peer"))
        })
        .and_then(|info| info["targetId"].as_str())
        .expect("the popup target")
        .to_owned();
    let peer_session = attach(&mut client, &peer);
    assert_eq!(
        evaluate(
            &mut client,
            &peer_session,
            "[window.__peer, document.title, window.name, window.opener !== null, window.opener.__marker, window.top === window, window.parent === window].join('|')",
        ),
        json!("ready|changed|renamed|true|opener|true|true"),
        "the popup sees the opener and the browser-visible name"
    );
}

// https://html.spec.whatwg.org/multipage/web-messaging.html#window-post-message-steps
#[test]
fn a_message_from_a_cross_site_popup_names_its_source_window() {
    let popup = TestServer::start(
        vec![(
            "/",
            ok(
                "text/html",
                b"<!doctype html><script>addEventListener('message', event => \
                  opener.postMessage('from opener: ' + (event.source === opener), '*')); \
                  opener.postMessage('ping', '*');</script>",
            ),
        )],
        None,
    );
    let target = format!("http://localhost:{}/", popup.address().port());
    let page = format!(
        "<!doctype html><script>addEventListener('message', event => {{ \
           if (event.data !== 'ping') {{ window.__reply = event.data; return; }} \
           window.__source = event.source === window.__popup; \
           event.source.postMessage('pong', '*'); \
         }}); \
         window.__popup = window.open({target:?});</script>"
    );
    let opener = TestServer::start(vec![("/", ok("text/html", page.as_bytes()))], None);
    let (_fixture, mut client, session) = open_page(
        "tinybrowser-message-source",
        &format!("http://127.0.0.1:{}/", opener.address().port()),
    );
    let reply = poll_until("the popup answers", || {
        let value = evaluate(&mut client, &session, "window.__reply ?? null");
        (!value.is_null()).then_some(value)
    });
    assert_eq!(reply, json!("from opener: true"));
    assert_eq!(
        evaluate(&mut client, &session, "window.__source"),
        json!(true),
        "`event.source` is the popup's `WindowProxy`"
    );
}

// https://html.spec.whatwg.org/multipage/scripting.html#prepare-the-script-element
#[test]
fn a_script_written_into_a_new_iframe_runs_during_the_write() {
    let page = TestServer::start(
        vec![("/", ok("text/html", b"<!doctype html><body></body>"))],
        None,
    );
    let (_fixture, mut client, session) = open_page(
        "tinybrowser-iframe-write",
        &format!("http://{}/", page.address()),
    );
    let seen = evaluate(
        &mut client,
        &session,
        "(() => {
            const frame = document.body.appendChild(document.createElement('iframe'));
            const inner = frame.contentDocument;
            inner.open();
            inner.write('<script>var a = 1<\\/script><script>var b = a + 1<\\/script>');
            const during = [frame.contentWindow.a, frame.contentWindow.b];
            inner.close();
            return during;
        })()",
    );
    assert_eq!(seen, json!([1, 2]));
}

// https://html.spec.whatwg.org/multipage/document-lifecycle.html#initialise-the-document-object
#[test]
fn a_same_origin_document_takes_over_the_window_of_the_initial_blank_document() {
    let page = TestServer::start(
        vec![
            ("/", ok("text/html", b"<!doctype html><body></body>")),
            (
                "/child",
                ok(
                    "text/html",
                    b"<!doctype html><script>window.atParse = window.early</script>",
                ),
            ),
        ],
        None,
    );
    let (_fixture, mut client, session) = open_page(
        "tinybrowser-iframe-window",
        &format!("http://{}/", page.address()),
    );
    let seen = evaluate(
        &mut client,
        &session,
        "new Promise(resolve => {
            const frame = document.createElement('iframe');
            frame.src = '/child';
            document.body.append(frame);
            const array = frame.contentWindow.Array;
            const calls = [];
            frame.contentWindow.early = 'set before the load';
            frame.contentWindow.addEventListener('load', () => calls.push('window load'));
            frame.onload = () => {
                calls.push('frame load');
                resolve([
                    frame.contentWindow.atParse,
                    frame.contentWindow.Array === array,
                    array !== Array,
                    frame.contentWindow.location.pathname,
                    calls,
                ]);
            };
        })",
    );
    assert_eq!(
        seen,
        json!([
            "set before the load",
            true,
            true,
            "/child",
            ["window load", "frame load"]
        ])
    );
}

// https://webidl.spec.whatwg.org/#js-unsigned-long
// https://webidl.spec.whatwg.org/#js-long
#[test]
fn a_number_passed_for_a_handle_or_an_index_is_converted_by_web_idl() {
    let mut page = Page::open("tinybrowser-idl-numbers", b"<!doctype html><p id=p>ab</p>");
    assert_eq!(
        page.evaluate(
            "(async () => {
              const frames = [];
              cancelAnimationFrame(-1);
              cancelAnimationFrame(NaN);
              cancelAnimationFrame(1e20);
              const kept = requestAnimationFrame(() => frames.push('kept'));
              const dropped = requestAnimationFrame(() => frames.push('dropped'));
              cancelAnimationFrame(dropped + 2 ** 32);
              await new Promise(resolve => requestAnimationFrame(resolve));
              const timers = [];
              clearTimeout(-1);
              clearTimeout(1e10);
              clearInterval(Infinity);
              clearTimeout('length');
              clearTimeout(1000000);
              const first = setTimeout(() => timers.push('first'), 0);
              const second = setTimeout(() => timers.push('second'), 0);
              clearTimeout(first + 2 ** 32);
              await new Promise(resolve => setTimeout(resolve, 0));
              getSelection().collapse(p.firstChild, 0);
              let extended = 'no error';
              try { getSelection().extend(p.firstChild, -1); } catch (error) { extended = error.name; }
              const transfer = new DataTransfer();
              transfer.items.add(new File(['a'], 'a.txt'));
              return [frames, timers, second - first, extended,
                transfer.files.item(2 ** 32).name, transfer.files.item(0.5).name];
            })()"
        ),
        json!([
            ["kept"],
            ["second"],
            1,
            "IndexSizeError",
            "a.txt",
            "a.txt"
        ])
    );
}

// https://xhr.spec.whatwg.org/#xmlhttprequesteventtarget
#[test]
fn xml_http_request_event_target_is_the_parent_of_both_request_interfaces() {
    let mut page = Page::open("tinybrowser-xhr-event-target", b"<!doctype html>");
    let checks = r"(() => {
      const proto = XMLHttpRequestEventTarget.prototype;
      let illegal = [];
      for (const make of [XMLHttpRequestEventTarget, XMLHttpRequestUpload]) {
        try { new make(); } catch (error) { illegal.push(error.name); }
      }
      const request = new XMLHttpRequest();
      const order = [];
      request.addEventListener('load', () => order.push('first'));
      request.onload = () => order.push('handler');
      request.addEventListener('load', () => order.push('last'));
      request.dispatchEvent(new Event('load'));
      request.upload.onerror = () => false;
      const cancelled = !request.upload.dispatchEvent(new Event('error', { cancelable: true }));
      request.onabort = 5;
      return [
        Object.getPrototypeOf(XMLHttpRequest) === XMLHttpRequestEventTarget,
        Object.getPrototypeOf(XMLHttpRequestUpload.prototype) === proto,
        Object.getPrototypeOf(XMLHttpRequestEventTarget) === EventTarget,
        illegal,
        ['onload', 'onerror', 'onabort', 'onprogress', 'onloadstart', 'onloadend', 'ontimeout']
          .every(name => Object.hasOwn(proto, name) && !Object.hasOwn(XMLHttpRequest.prototype, name)),
        Object.hasOwn(XMLHttpRequest.prototype, 'onreadystatechange'),
        order,
        cancelled,
        request.onabort,
        String(request.upload),
      ];
    })()";
    let expected = json!([
        true,
        true,
        true,
        ["TypeError", "TypeError"],
        true,
        true,
        ["first", "handler", "last"],
        true,
        null,
        "[object XMLHttpRequestUpload]"
    ]);
    assert_eq!(page.evaluate(checks), expected, "window");
    let worker = format!(
        "new Promise(resolve => {{
          const source = `postMessage(eval(${{JSON.stringify({checks:?})}}))`;
          const worker = new Worker(URL.createObjectURL(new Blob([source])));
          worker.onmessage = event => resolve(event.data);
        }})"
    );
    assert_eq!(page.evaluate(&worker), expected, "dedicated worker");
}

// https://w3c.github.io/selection-api/#dom-selection-extend
#[test]
fn extend_to_a_doctype_is_an_invalid_node_type_at_any_offset() {
    let mut page = Page::open(
        "tinybrowser-extend-doctype",
        b"<!doctype html><p id=p>ab</p>",
    );
    assert_eq!(
        page.evaluate(
            "(() => {
              getSelection().collapse(p.firstChild, 0);
              return [-17, 0, 1].map(offset => {
                try { getSelection().extend(document.doctype, offset); }
                catch (error) { return error.name; }
                return 'no error';
              });
            })()"
        ),
        json!([
            "InvalidNodeTypeError",
            "InvalidNodeTypeError",
            "InvalidNodeTypeError"
        ])
    );
}
