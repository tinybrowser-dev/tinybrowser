// https://html.spec.whatwg.org/multipage/history.html#joint-session-history
// https://html.spec.whatwg.org/multipage/browsing-the-web.html#traverse-the-history

use crate::fixture::{TestServer, evaluate, ok, open_page, poll_until};

fn wait_for_value(
    client: &mut cdp::Client,
    session: &str,
    expression: &str,
    expected: &serde_json::Value,
) {
    poll_until(expression, || {
        (evaluate(client, session, expression) == *expected).then_some(())
    });
}

fn joint_history_page() -> (TestServer, cdp::Client, String, crate::fixture::Fixture) {
    let page = b"<!doctype html><body><iframe id=f src=/child1></iframe>";
    let child = |name: &'static str| {
        format!("<!doctype html><body>{name}<script>window.__marker = {name:?};</script>")
    };
    let server = TestServer::start(
        vec![
            ("/", ok("text/html", page)),
            ("/child1", ok("text/html", child("one").as_bytes())),
            ("/child2", ok("text/html", child("two").as_bytes())),
        ],
        None,
    );
    let origin = format!("http://{}", server.address());
    let (fixture, client, session) = open_page("tinybrowser-joint-history", &format!("{origin}/"));
    (server, client, session, fixture)
}

// https://html.spec.whatwg.org/multipage/browsing-the-web.html#attempt-to-populate-the-history-entry's-document
// https://html.spec.whatwg.org/multipage/browsing-the-web.html#finalize-a-cross-document-navigation
#[test]
fn a_failed_child_navigation_shows_an_error_document_in_its_own_step() {
    let (_server, mut client, session, _fixture) = joint_history_page();
    let frame = "document.getElementById('f')";
    let marker = format!("{frame}.contentWindow.__marker");
    wait_for_value(&mut client, &session, &marker, &serde_json::json!("one"));
    assert_eq!(evaluate(&mut client, &session, "history.length"), 1);

    evaluate(
        &mut client,
        &session,
        &format!("{frame}.contentWindow.location.href = 'http://127.0.0.1:9/never'"),
    );
    let shown = format!("[{frame}.contentDocument === null, history.length].join()");
    wait_for_value(&mut client, &session, &shown, &serde_json::json!("true,2"));

    evaluate(&mut client, &session, &format!("{frame}.src = '/child2'"));
    wait_for_value(&mut client, &session, &marker, &serde_json::json!("two"));
    assert_eq!(evaluate(&mut client, &session, "history.length"), 3);

    evaluate(&mut client, &session, "history.go(-2)");
    wait_for_value(&mut client, &session, &marker, &serde_json::json!("one"));
}

// https://html.spec.whatwg.org/multipage/nav-history-apis.html#dom-history-length
#[test]
fn a_fragment_step_keeps_the_main_history_mirror_in_sync() {
    let (_server, mut client, session, _fixture) = joint_history_page();
    let frame = "document.getElementById('f')";
    wait_for_value(
        &mut client,
        &session,
        &format!("{frame}.contentWindow.__marker"),
        &serde_json::json!("one"),
    );
    assert_eq!(evaluate(&mut client, &session, "history.length"), 1);

    evaluate(&mut client, &session, "location.hash = 'fragment'");
    wait_for_value(
        &mut client,
        &session,
        "location.hash",
        &serde_json::json!("#fragment"),
    );
    wait_for_value(
        &mut client,
        &session,
        "history.length",
        &serde_json::json!(2),
    );

    evaluate(
        &mut client,
        &session,
        &format!("{frame}.contentWindow.location.href = '/child2'"),
    );
    wait_for_value(
        &mut client,
        &session,
        &format!("{frame}.contentWindow.__marker"),
        &serde_json::json!("two"),
    );
    wait_for_value(
        &mut client,
        &session,
        "history.length",
        &serde_json::json!(3),
    );
}

#[test]
fn a_child_reports_the_joint_step_count_and_the_parent_backs_into_it() {
    let (_server, mut client, session, _fixture) = joint_history_page();
    let frame = "document.getElementById('f')";
    wait_for_value(
        &mut client,
        &session,
        &format!("{frame}.contentWindow.__marker"),
        &serde_json::json!("one"),
    );

    // https://html.spec.whatwg.org/multipage/browsing-the-web.html#getting-all-used-history-steps
    assert_eq!(evaluate(&mut client, &session, "history.length"), 1);
    assert_eq!(
        evaluate(
            &mut client,
            &session,
            &format!("{frame}.contentWindow.history.length")
        ),
        1,
        "a child's length is the tab's step count, not its own entry list"
    );

    evaluate(
        &mut client,
        &session,
        &format!("{frame}.contentWindow.location.href = '/child2'"),
    );
    wait_for_value(
        &mut client,
        &session,
        &format!("{frame}.contentWindow.__marker"),
        &serde_json::json!("two"),
    );
    assert_eq!(evaluate(&mut client, &session, "history.length"), 2);
    assert_eq!(
        evaluate(
            &mut client,
            &session,
            &format!("{frame}.contentWindow.history.length")
        ),
        2
    );

    evaluate(&mut client, &session, "history.back()");
    wait_for_value(
        &mut client,
        &session,
        &format!("{frame}.contentWindow.__marker"),
        &serde_json::json!("one"),
    );
    assert_eq!(
        evaluate(
            &mut client,
            &session,
            &format!("{frame}.contentWindow.history.length")
        ),
        2,
        "back moves the position, not the step count"
    );

    evaluate(&mut client, &session, "history.forward()");
    wait_for_value(
        &mut client,
        &session,
        &format!("{frame}.contentWindow.__marker"),
        &serde_json::json!("two"),
    );
}

// https://html.spec.whatwg.org/multipage/nav-history-apis.html#shared-history-push/replace-state-steps
#[test]
fn a_frame_that_lost_its_browsing_context_cannot_push_a_state() {
    let page = b"<!doctype html><iframe id=f src=/child></iframe>";
    let server = TestServer::start(
        vec![
            ("/", ok("text/html", page)),
            ("/child", ok("text/html", b"<!doctype html><p>child")),
        ],
        None,
    );
    let origin = format!("http://{}", server.address());
    let (_fixture, mut client, session) = open_page("tinybrowser-history-detached", &origin);
    poll_until("the child frame", || {
        (evaluate(
            &mut client,
            &session,
            "document.getElementById('f').contentWindow.document.readyState",
        ) == serde_json::json!("complete"))
        .then_some(())
    });
    let result = evaluate(
        &mut client,
        &session,
        r"(() => {
          const container = document.getElementById('f');
          const child = container.contentWindow;
          container.remove();
          try { child.history.pushState({}, '', '#pushed'); }
          catch (error) { return 'threw:' + error.name; }
          return 'pushed:' + child.location.href;
        })()",
    );
    assert_eq!(
        result,
        serde_json::json!("threw:SecurityError"),
        "the shared history push/replace state steps refuse a document that is not fully active"
    );
}
