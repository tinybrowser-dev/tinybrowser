// https://html.spec.whatwg.org/multipage/history.html#joint-session-history
// https://html.spec.whatwg.org/multipage/browsing-the-web.html#traverse-the-history

use crate::fixture::{Page, TestServer, evaluate, navigate, ok, open_page, poll_until};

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

// https://html.spec.whatwg.org/multipage/browsing-the-web.html#traverse-the-history-by-a-delta
#[test]
fn traversals_from_one_task_load_only_the_last_target() {
    let page = b"<!doctype html><body><script>window.__seen = [];</script>\
        <iframe id=f src=/a onload='__seen.push(this.contentWindow.__marker)'></iframe>";
    let child = |name: &'static str| {
        ok(
            "text/html",
            format!("<!doctype html><script>window.__marker = {name:?};</script>").as_bytes(),
        )
    };
    let server = TestServer::start(
        vec![
            ("/", ok("text/html", page)),
            ("/a", child("a")),
            ("/b", child("b")),
            ("/c", child("c")),
        ],
        None,
    );
    let (_fixture, mut client, session) = open_page(
        "tinybrowser-queued-traversals",
        &format!("http://{}/", server.address()),
    );
    let frame = "document.getElementById('f')";
    let seen = "window.__seen.join()";
    wait_for_value(&mut client, &session, seen, &serde_json::json!("a"));
    for (name, loaded) in [("b", "a,b"), ("c", "a,b,c")] {
        evaluate(
            &mut client,
            &session,
            &format!("{frame}.contentWindow.location.href = '/{name}'"),
        );
        wait_for_value(&mut client, &session, seen, &serde_json::json!(loaded));
    }

    evaluate(&mut client, &session, "history.back(); history.forward()");
    evaluate(&mut client, &session, "history.back(); history.back()");
    wait_for_value(&mut client, &session, seen, &serde_json::json!("a,b,c,a"));

    evaluate(
        &mut client,
        &session,
        "history.forward(); history.forward()",
    );
    wait_for_value(&mut client, &session, seen, &serde_json::json!("a,b,c,a,c"));
}

// https://html.spec.whatwg.org/multipage/browsing-the-web.html#apply-the-history-step — a traversal sets the ongoing navigation, which cancels a navigation that did not commit yet and refuses one that starts later.
#[test]
fn a_traversal_wins_over_a_navigation_of_the_same_task() {
    let page = b"<!doctype html><body><iframe id=f src=/a></iframe><script>
        const frame = document.getElementById('f');
        const loaded = () => new Promise(resolve =>
            frame.addEventListener('load', () => setTimeout(resolve), { once: true }));
        const race = async start => {
            const shown = new Set();
            for (let round = 0; round < 20; round++) {
                frame.contentWindow.location.href = '/b';
                await loaded();
                for (let line = 0; line < 1000; line++) console.log(line);
                start(frame.contentWindow);
                await loaded();
                shown.add(frame.contentWindow.__marker);
            }
            return [...shown].join();
        };
        window.navigateThenBack = () => race(child => {
            child.location.href = '/c';
            child.history.back();
        });
        window.backThenNavigate = () => race(child => {
            child.history.back();
            child.location.href = '/c';
        });
    </script>";
    let child = |name: &'static str| {
        ok(
            "text/html",
            format!("<!doctype html><script>window.__marker = {name:?};</script>").as_bytes(),
        )
    };
    let server = TestServer::start(
        vec![
            ("/", ok("text/html", page)),
            ("/a", child("a")),
            ("/b", child("b")),
            ("/c", child("c")),
        ],
        None,
    );
    let (_fixture, mut client, session) = open_page(
        "tinybrowser-traversal-wins",
        &format!("http://{}/", server.address()),
    );
    wait_for_value(
        &mut client,
        &session,
        "document.getElementById('f').contentWindow.__marker",
        &serde_json::json!("a"),
    );
    assert_eq!(evaluate(&mut client, &session, "navigateThenBack()"), "a");
    assert_eq!(evaluate(&mut client, &session, "backThenNavigate()"), "a");
}

// https://html.spec.whatwg.org/multipage/browsing-the-web.html#tn-session-history-traversal-queue — the queue belongs to the traversable, so removing the frame that asked does not cancel the traversal or hold back later loads.
#[test]
fn a_traversal_outlives_the_frame_that_asked_for_it() {
    let page = b"<!doctype html><body><iframe id=f src=/a></iframe><script>
        window.run = async () => {
            history.pushState(1, '', '#one');
            const popped = new Promise(resolve =>
                addEventListener('popstate', () => resolve(location.hash), { once: true }));
            const frame = document.getElementById('f');
            frame.contentWindow.history.back();
            frame.remove();
            const hash = await popped;
            const next = document.createElement('iframe');
            next.src = '/b';
            const loaded = new Promise(resolve => next.addEventListener('load', resolve));
            document.body.append(next);
            await loaded;
            return [hash, next.contentWindow.__marker].join();
        };
    </script>";
    let child = |name: &'static str| {
        ok(
            "text/html",
            format!("<!doctype html><script>window.__marker = {name:?};</script>").as_bytes(),
        )
    };
    let server = TestServer::start(
        vec![
            ("/", ok("text/html", page)),
            ("/a", child("a")),
            ("/b", child("b")),
        ],
        None,
    );
    let (_fixture, mut client, session) = open_page(
        "tinybrowser-traversal-outlives",
        &format!("http://{}/", server.address()),
    );
    wait_for_value(
        &mut client,
        &session,
        "document.getElementById('f').contentWindow.__marker",
        &serde_json::json!("a"),
    );
    assert_eq!(evaluate(&mut client, &session, "run()"), ",b");
}

// https://html.spec.whatwg.org/multipage/browsing-the-web.html#checking-if-unloading-is-canceled
#[test]
fn a_traversal_asked_for_in_beforeunload_does_not_replace_the_navigation() {
    let server = TestServer::start(
        vec![
            ("/start", ok("text/html", b"<!doctype html><body>start")),
            (
                "/middle",
                ok(
                    "text/html",
                    b"<!doctype html><script>onbeforeunload = () => { history.back(); };</script>",
                ),
            ),
            (
                "/destination",
                ok("text/html", b"<!doctype html><body>destination"),
            ),
        ],
        Some("/destination"),
    );
    let origin = format!("http://{}", server.address());
    let (_fixture, mut client, session) = open_page(
        "tinybrowser-traversal-in-beforeunload",
        &format!("{origin}/start"),
    );
    navigate(
        &mut client,
        &session,
        &format!("{origin}/middle"),
        std::time::Duration::from_secs(10),
    );
    wait_for_value(
        &mut client,
        &session,
        "location.pathname + document.readyState",
        &serde_json::json!("/middlecomplete"),
    );
    evaluate(
        &mut client,
        &session,
        "void setTimeout(() => { location.href = '/destination'; })",
    );
    server.wait("/destination");
    evaluate(&mut client, &session, "1");
    server.release();
    wait_for_value(
        &mut client,
        &session,
        "location.pathname",
        &serde_json::json!("/destination"),
    );
}

// https://html.spec.whatwg.org/multipage/browsing-the-web.html#tn-session-history-traversal-queue
#[test]
fn traversals_from_one_task_run_each_same_document_step() {
    let server = TestServer::start(
        vec![("/", ok("text/html", b"<!doctype html><body>page</body>"))],
        None,
    );
    let (_fixture, mut client, session) = open_page(
        "tinybrowser-queued-same-document-traversals",
        &format!("http://{}/", server.address()),
    );
    evaluate(
        &mut client,
        &session,
        "window.__states = []; onpopstate = event => __states.push(event.state); \
         for (const state of [1, 2, 3]) history.pushState(state, '')",
    );

    let states = "window.__states.join()";
    evaluate(&mut client, &session, "history.back(); history.back()");
    wait_for_value(&mut client, &session, states, &serde_json::json!("2,1"));
    evaluate(&mut client, &session, "history.forward(); history.back()");
    wait_for_value(&mut client, &session, states, &serde_json::json!("2,1,2,1"));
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

// https://html.spec.whatwg.org/multipage/browsing-the-web.html#url-and-history-update-steps
// https://html.spec.whatwg.org/multipage/browsing-the-web.html#finalize-a-cross-document-navigation
#[test]
fn a_browser_snapshot_never_takes_back_a_newer_history_update() {
    let (_server, mut client, session, _fixture) = joint_history_page();
    wait_for_value(
        &mut client,
        &session,
        "document.getElementById('f').contentWindow.__marker",
        &serde_json::json!("one"),
    );
    evaluate(
        &mut client,
        &session,
        "window.__stale = []; window.__done = false;\
         for (let i = 1; i <= 100; i++) history.pushState(i, '');\
         let samples = 0;\
         const sample = () => {\
             if (history.state !== 100 || history.length !== 101)\
                 window.__stale.push([history.state, history.length].join(':'));\
             if (++samples < 500) setTimeout(sample, 0); else window.__done = true;\
         };\
         sample();",
    );
    wait_for_value(&mut client, &session, "__done", &serde_json::json!(true));
    assert_eq!(
        evaluate(&mut client, &session, "__stale.slice(0, 5).join()"),
        ""
    );
}

// https://html.spec.whatwg.org/multipage/browsing-the-web.html#finalize-a-cross-document-navigation
// https://html.spec.whatwg.org/multipage/browsing-the-web.html#update-document-for-history-step-application
// https://html.spec.whatwg.org/multipage/document-sequences.html#destroy-a-child-navigable
#[test]
fn history_length_is_right_in_every_document_when_a_frame_load_fires() {
    let (_server, mut client, session, _fixture) = joint_history_page();
    wait_for_value(
        &mut client,
        &session,
        "document.getElementById('f').contentWindow.__marker",
        &serde_json::json!("one"),
    );
    evaluate(
        &mut client,
        &session,
        "window.__seen = [];\
         (async () => {\
             for (let round = 0; round < 10; round++) {\
                 const frame = document.createElement('iframe');\
                 document.body.append(frame);\
                 const load = url => new Promise(done => {\
                     frame.onload = () => done([history.length, frame.contentWindow.history.length]);\
                     frame.src = url;\
                 });\
                 const first = await load('/child1?' + round);\
                 const second = await load('/child2?' + round);\
                 frame.remove();\
                 const removed = history.length;\
                 await new Promise(done => setTimeout(done, 0));\
                 window.__seen.push([...first, ...second, removed, history.length].join('/'));\
             }\
             window.__done = true;\
         })();",
    );
    wait_for_value(
        &mut client,
        &session,
        "__done === true",
        &serde_json::json!(true),
    );
    assert_eq!(
        evaluate(&mut client, &session, "[...new Set(__seen)].join()"),
        "1/1/2/2/1/1"
    );
}

// https://html.spec.whatwg.org/multipage/document-sequences.html#destroy-a-child-navigable
// https://html.spec.whatwg.org/multipage/browsing-the-web.html#navigate
#[test]
fn a_new_frame_starts_its_history_at_the_current_step() {
    let (_server, mut client, session, _fixture) = joint_history_page();
    wait_for_value(
        &mut client,
        &session,
        "document.getElementById('f').contentWindow.__marker",
        &serde_json::json!("one"),
    );
    let load = |client: &mut cdp::Client, prepare: &str, url: &str| {
        evaluate(
            client,
            &session,
            &format!(
                "{prepare} window.__loaded = false;\
                 frame.onload = () => {{ window.__loaded = true; }};\
                 frame.src = '{url}';"
            ),
        );
        wait_for_value(client, &session, "__loaded", &serde_json::json!(true));
        evaluate(client, &session, "history.length")
    };
    let insert = "window.frame = document.body.appendChild(document.createElement('iframe'));";
    let replace = format!("frame.remove(); {insert}");

    assert_eq!(load(&mut client, insert, "/child1"), 1);
    assert_eq!(load(&mut client, "", "/child2"), 2);
    assert_eq!(load(&mut client, &replace, "/child1"), 1);
    assert_eq!(evaluate(&mut client, &session, "history.length"), 1);
    assert_eq!(load(&mut client, &replace, "about:blank"), 1);
    assert_eq!(load(&mut client, "", "/child2"), 2);
}

fn open_history_pages() -> (TestServer, cdp::Client, String, crate::fixture::Fixture) {
    let server = TestServer::start(
        vec![
            ("/", ok("text/html", b"<!doctype html><body>")),
            (
                "/submit",
                ok(
                    "text/html",
                    b"<!doctype html><body onload='document.forms[0].submit()'>\
                      <form method=post action=/done></form>",
                ),
            ),
            (
                "/assign",
                ok(
                    "text/html",
                    b"<!doctype html><script>onload = () => location.assign('/done');</script>",
                ),
            ),
            (
                "/replace",
                ok(
                    "text/html",
                    b"<!doctype html><body><script>\
                      onload = () => setTimeout(() => location.replace('/done'));</script>",
                ),
            ),
            (
                "/redirect",
                ok(
                    "text/html",
                    b"<!doctype html><script>location.replace('/done');</script>",
                ),
            ),
            (
                "/reframe",
                ok(
                    "text/html",
                    b"<!doctype html><script>parent.frame.src = '/done';</script>",
                ),
            ),
            (
                "/done",
                ok(
                    "text/html",
                    b"<!doctype html><script>onload = () => setTimeout(() => window.__marker = 'done');</script>",
                ),
            ),
            (
                "/outer",
                ok("text/html", b"<!doctype html><iframe src=/done></iframe>"),
            ),
        ],
        None,
    );
    let origin = format!("http://{}", server.address());
    let (fixture, client, session) =
        open_page("tinybrowser-history-handling", &format!("{origin}/"));
    (server, client, session, fixture)
}

// https://html.spec.whatwg.org/multipage/browsing-the-web.html#url-and-history-update-steps
// https://html.spec.whatwg.org/multipage/browsing-the-web.html#navigate-to-a-fragment
#[test]
fn a_history_update_on_the_initial_about_blank_replaces_its_entry() {
    let (_server, mut client, session, _fixture) = open_history_pages();
    let lengths = evaluate(
        &mut client,
        &session,
        "(() => {\
             const frame = document.body.appendChild(document.createElement('iframe'));\
             const inner = frame.contentWindow;\
             const seen = [history.length];\
             inner.history.pushState(1, '', 'about:blank#pushed');\
             seen.push(history.length);\
             inner.location.hash = 'fragment';\
             seen.push(history.length);\
             inner.history.pushState(2, '', 'about:blank#again');\
             seen.push(history.length);\
             return seen.join();\
         })()",
    );
    assert_eq!(lengths, "1,1,1,1");
    assert_eq!(evaluate(&mut client, &session, "history.length"), 1);
}

// https://html.spec.whatwg.org/multipage/form-control-infrastructure.html#form-submission-algorithm
// https://html.spec.whatwg.org/multipage/nav-history-apis.html#location-object-navigate
#[test]
fn a_navigation_before_the_load_event_ends_replaces_its_entry() {
    let (_server, mut client, session, _fixture) = open_history_pages();
    let arrived = "location.pathname === '/done' && window.__marker === 'done'";
    for (page, length) in [("/submit", 2), ("/assign", 3)] {
        evaluate(
            &mut client,
            &session,
            &format!("delete window.__marker; location.href = '{page}'"),
        );
        wait_for_value(&mut client, &session, arrived, &serde_json::json!(true));
        assert_eq!(evaluate(&mut client, &session, "history.length"), length);
    }

    evaluate(&mut client, &session, "location.href = '/'");
    wait_for_value(
        &mut client,
        &session,
        "location.pathname === '/' && document.readyState === 'complete'",
        &serde_json::json!(true),
    );
    evaluate(
        &mut client,
        &session,
        "window.frame = document.body.appendChild(document.createElement('iframe'));\
         frame.src = '/done';",
    );
    let marker = "frame.contentWindow.__marker === 'done' && \
                  frame.contentWindow.location.pathname === '/done'";
    wait_for_value(&mut client, &session, marker, &serde_json::json!(true));
    assert_eq!(evaluate(&mut client, &session, "history.length"), 4);
    for (page, length) in [
        ("/submit", 5),
        ("/assign", 6),
        ("/replace", 7),
        ("/redirect", 8),
        ("/reframe", 9),
    ] {
        evaluate(
            &mut client,
            &session,
            &format!("delete frame.contentWindow.__marker; frame.src = '{page}'"),
        );
        wait_for_value(&mut client, &session, marker, &serde_json::json!(true));
        assert_eq!(evaluate(&mut client, &session, "history.length"), length);
    }
}

// https://html.spec.whatwg.org/multipage/browsing-the-web.html#navigate
#[test]
fn a_navigation_to_the_current_url_replaces_its_entry() {
    let (server, mut client, session, _fixture) = open_history_pages();
    let done = format!("http://{}/done", server.address());
    let arrived = "location.pathname === '/done' && window.__marker === 'done'";
    let load = |client: &mut cdp::Client, start: &str| {
        evaluate(
            client,
            &session,
            &format!("delete window.__marker; {start}"),
        );
        wait_for_value(client, &session, arrived, &serde_json::json!(true));
        assert_eq!(evaluate(client, &session, "history.length"), 2);
    };
    load(&mut client, "location.href = '/done'");
    load(&mut client, "location.href = '/done'");
    load(
        &mut client,
        "const form = document.body.appendChild(document.createElement('form'));\
         form.method = 'post';\
         form.submit()",
    );
    navigate(
        &mut client,
        &session,
        &done,
        std::time::Duration::from_secs(10),
    );
    wait_for_value(&mut client, &session, arrived, &serde_json::json!(true));
    assert_eq!(evaluate(&mut client, &session, "history.length"), 2);

    evaluate(
        &mut client,
        &session,
        "window.frame = document.body.appendChild(document.createElement('iframe'));\
         frame.src = '/done';",
    );
    let marker = "frame.contentWindow.__marker === 'done'";
    wait_for_value(&mut client, &session, marker, &serde_json::json!(true));
    for start in [
        "frame.src = '/done'",
        "frame.contentWindow.location.href = '/done'",
        "frame.contentWindow.location.href = 'javascript:void 0';\\
         location.href = 'javascript:void 0'",
    ] {
        evaluate(
            &mut client,
            &session,
            &format!("delete frame.contentWindow.__marker; {start}"),
        );
        if !start.contains("javascript:") {
            wait_for_value(&mut client, &session, marker, &serde_json::json!(true));
        }
        assert_eq!(evaluate(&mut client, &session, "history.length"), 2);
    }
}

// https://html.spec.whatwg.org/multipage/browsing-the-web.html#getting-all-used-history-steps
// https://html.spec.whatwg.org/multipage/document-sequences.html#destroy-a-child-navigable
#[test]
fn a_nested_history_outlives_its_document_but_not_its_iframe_element() {
    let (_server, mut client, session, _fixture) = open_history_pages();
    evaluate(
        &mut client,
        &session,
        "window.frame = document.body.appendChild(document.createElement('iframe'));\
         frame.src = '/outer';",
    );
    let nested = "frame.contentWindow.frames[0]?.__marker === 'done'";
    wait_for_value(&mut client, &session, nested, &serde_json::json!(true));
    assert_eq!(evaluate(&mut client, &session, "history.length"), 1);
    evaluate(
        &mut client,
        &session,
        "frame.contentWindow.frames[0].history.pushState(1, '', '#one')",
    );
    assert_eq!(evaluate(&mut client, &session, "history.length"), 2);

    evaluate(&mut client, &session, "frame.src = '/done'");
    wait_for_value(
        &mut client,
        &session,
        "frame.contentWindow.__marker === 'done'",
        &serde_json::json!(true),
    );
    assert_eq!(evaluate(&mut client, &session, "history.length"), 3);

    evaluate(&mut client, &session, "frame.remove()");
    wait_for_value(
        &mut client,
        &session,
        "history.length",
        &serde_json::json!(1),
    );
}

const TALL: &[u8] = b"<!doctype html><body style='height:3000px;margin:0'>\
    <a id=x href='#x'>x</a>\
    <div id=box style='height:100px;overflow:auto'><div style='height:900px'></div></div>";

fn open_tall_pages() -> (
    TestServer,
    cdp::Client,
    String,
    crate::fixture::Fixture,
    String,
) {
    let server = TestServer::start(
        vec![
            ("/p", ok("text/html", TALL)),
            ("/other", ok("text/html", TALL)),
        ],
        None,
    );
    let port = server.address().port();
    let origin = format!("http://127.0.0.1:{port}");
    let (fixture, client, session) = open_page("tinybrowser-scroll", &format!("{origin}/p"));
    (
        server,
        client,
        session,
        fixture,
        format!("http://localhost:{port}"),
    )
}

fn go_to(client: &mut cdp::Client, session: &str, script: &str, path: &str) {
    evaluate(client, session, "window.leaving = true");
    evaluate(client, session, script);
    let arrived = format!(
        "location.pathname === '{path}' && !window.leaving && document.readyState === 'complete'"
    );
    wait_for_value(client, session, &arrived, &serde_json::json!(true));
}

// https://html.spec.whatwg.org/multipage/browsing-the-web.html#restore-scroll-position-data
#[test]
fn going_back_to_a_document_restores_its_scroll_position() {
    let (_server, mut client, session, _fixture, other_site) = open_tall_pages();
    for away in ["/other".to_owned(), format!("{other_site}/other")] {
        evaluate(
            &mut client,
            &session,
            "scrollTo(0, 700); box.scrollTop = 300",
        );
        go_to(
            &mut client,
            &session,
            &format!("location.href = '{away}'"),
            "/other",
        );
        go_to(&mut client, &session, "history.back()", "/p");
        assert_eq!(
            evaluate(&mut client, &session, "[scrollY, box.scrollTop].join()"),
            "700,300"
        );
    }

    evaluate(
        &mut client,
        &session,
        "scrollTo(0, 500); window.leaving = true",
    );
    go_to(&mut client, &session, "location.reload()", "/p");
    assert_eq!(evaluate(&mut client, &session, "scrollY"), 500);

    evaluate(
        &mut client,
        &session,
        "history.scrollRestoration = 'manual'; scrollTo(0, 600)",
    );
    go_to(&mut client, &session, "location.href = '/other'", "/other");
    go_to(&mut client, &session, "history.back()", "/p");
    assert_eq!(
        evaluate(
            &mut client,
            &session,
            "[scrollY, history.scrollRestoration].join()"
        ),
        "0,manual"
    );
}

// https://html.spec.whatwg.org/multipage/browsing-the-web.html#update-document-for-history-step-application
#[test]
fn a_traversal_in_one_document_restores_scroll_between_popstate_and_hashchange() {
    let (_server, mut client, session, _fixture, _other_site) = open_tall_pages();
    evaluate(
        &mut client,
        &session,
        "scrollTo(0, 700); history.pushState(1, '', '#a')",
    );
    evaluate(
        &mut client,
        &session,
        "scrollTo(0, 100);\
         window.log = [];\
         addEventListener('popstate', () => log.push(`popstate ${scrollY}`));\
         addEventListener('hashchange', () => log.push(`hashchange ${scrollY}`));\
         history.back();",
    );
    wait_for_value(
        &mut client,
        &session,
        "log.join()",
        &serde_json::json!("popstate 100,hashchange 700"),
    );
}

// https://html.spec.whatwg.org/multipage/browsing-the-web.html#document-state
#[test]
fn entries_of_one_document_stay_one_document_after_it_is_loaded_again() {
    let (_server, mut client, session, _fixture, _other_site) = open_tall_pages();
    evaluate(&mut client, &session, "x.click()");
    go_to(&mut client, &session, "location.href = '/other'", "/other");
    go_to(&mut client, &session, "history.back()", "/p");
    evaluate(
        &mut client,
        &session,
        "window.log = [];\
         addEventListener('popstate', () => log.push('popstate'));\
         addEventListener('hashchange', () => log.push('hashchange'));\
         history.back();",
    );
    wait_for_value(
        &mut client,
        &session,
        "window.log?.join()",
        &serde_json::json!("popstate,hashchange"),
    );
    assert_eq!(evaluate(&mut client, &session, "location.hash"), "");
}

// https://html.spec.whatwg.org/multipage/browsing-the-web.html#finalize-a-cross-document-navigation
#[test]
fn a_replaced_parent_document_takes_its_nested_history_with_it() {
    let (_server, mut client, session, _fixture) = open_history_pages();
    evaluate(
        &mut client,
        &session,
        "window.frame = document.body.appendChild(document.createElement('iframe'));\
         frame.src = '/outer';",
    );
    let nested = "frame.contentWindow.frames[0]?.__marker === 'done'";
    wait_for_value(&mut client, &session, nested, &serde_json::json!(true));
    evaluate(
        &mut client,
        &session,
        "frame.contentWindow.frames[0].history.pushState(1, '', '#one')",
    );
    assert_eq!(evaluate(&mut client, &session, "history.length"), 2);
    evaluate(
        &mut client,
        &session,
        "frame.contentWindow.location.replace('data:text/html,replaced')",
    );
    wait_for_value(
        &mut client,
        &session,
        "history.length",
        &serde_json::json!(1),
    );
}

fn open_redirecting_pages() -> Page {
    let script = |source: &str| {
        let page =
            format!("<!doctype html><body><a id=other href=/other>x</a><script>{source}</script>");
        ok("text/html", page.as_bytes())
    };
    Page::serve(
        "tinybrowser-history-redirects",
        vec![
            (
                "/",
                ok(
                    "text/html",
                    b"<!doctype html><a id=href href=/href>x</a> <a id=assign href=/assign>x</a> \
                      <a id=dcl href=/dcl>x</a> <a id=load href=/load>x</a> \
                      <a id=form href=/form>x</a> <a id=anchor href=/anchor>x</a> \
                      <a id=later href=/later>x</a> <a id=head href=/head>x</a> \
                      <a id=body href=/body>x</a>",
                ),
            ),
            ("/href", script("location.href = '/other'")),
            ("/assign", script("location.assign('/other')")),
            (
                "/dcl",
                script("addEventListener('DOMContentLoaded', () => location.href = '/other')"),
            ),
            ("/load", script("onload = () => location.href = '/other'")),
            (
                "/form",
                script(
                    "const form = document.body.appendChild(document.createElement('form')); form.action = '/other'; form.method = 'post'; form.submit()",
                ),
            ),
            ("/anchor", script("other.click()")),
            (
                "/later",
                script("onload = () => setTimeout(() => location.href = '/other')"),
            ),
            (
                "/head",
                ok(
                    "text/html",
                    b"<!doctype html><head><meta http-equiv=refresh content='0;url=/other'></head>",
                ),
            ),
            (
                "/body",
                ok(
                    "text/html",
                    b"<!doctype html><body><template><meta http-equiv=refresh content='0;url=/'></template>\
                    <meta http-equiv=Refresh content='1; URL=/other'>",
                ),
            ),
            ("/other", ok("text/html", b"<!doctype html><body>other")),
        ],
    )
}

fn assert_redirect(page: &mut Page, link: &str, length: u64) {
    page.click(&format!("#{link}"));
    poll_until("the redirect to finish", || {
        (page.evaluate("location.pathname === '/other' && document.readyState === 'complete'")
            == true)
            .then_some(())
    });
    assert_eq!(page.evaluate("history.length"), length, "{link}");
    page.evaluate(&format!(
        "history.go({})",
        1 - i64::try_from(length).expect("length")
    ));
    poll_until("the first page to come back", || {
        (page.evaluate("location.pathname === '/' && document.readyState === 'complete'") == true)
            .then_some(())
    });
}

// https://html.spec.whatwg.org/multipage/nav-history-apis.html#location-object-navigate
// https://html.spec.whatwg.org/multipage/form-control-infrastructure.html#form-submission-algorithm
// https://html.spec.whatwg.org/multipage/links.html#following-hyperlinks-2
// https://html.spec.whatwg.org/multipage/interaction.html#user-activation-data-model
#[test]
fn a_script_redirect_before_the_load_event_ends_replaces_the_clicked_entry() {
    let mut page = open_redirecting_pages();
    for link in ["href", "assign", "dcl", "load", "form"] {
        assert_redirect(&mut page, link, 2);
    }
    for link in ["anchor", "later"] {
        assert_redirect(&mut page, link, 3);
    }
}

// https://html.spec.whatwg.org/multipage/semantics.html#attr-meta-http-equiv-refresh
// https://html.spec.whatwg.org/multipage/document-lifecycle.html#shared-declarative-refresh-steps
#[test]
fn a_meta_refresh_in_served_html_replaces_its_entry() {
    let mut page = open_redirecting_pages();
    for link in ["head", "body"] {
        assert_redirect(&mut page, link, 2);
    }
}

fn open_nested_pages() -> (TestServer, cdp::Client, String, crate::fixture::Fixture) {
    let named = |name: &str| {
        let page = format!("<!doctype html><script>window.__marker = '{name}';</script>");
        ok("text/html", page.as_bytes())
    };
    let server = TestServer::start(
        vec![
            (
                "/",
                ok(
                    "text/html",
                    b"<!doctype html><iframe id=a src=/middle></iframe><iframe id=b srcdoc='<p>b'></iframe>\
                      <form method=post action=/posted></form>",
                ),
            ),
            (
                "/middle",
                ok("text/html", b"<!doctype html><iframe id=c src=/first></iframe>"),
            ),
            ("/first", named("first")),
            ("/second", named("second")),
            ("/other", named("other")),
            ("/posted", named("posted")),
        ],
        None,
    );
    let origin = format!("http://{}", server.address());
    let (fixture, client, session) = open_page("tinybrowser-nested-history", &format!("{origin}/"));
    (server, client, session, fixture)
}

// https://html.spec.whatwg.org/multipage/browsing-the-web.html#nested-history
// https://github.com/whatwg/html/issues/12872
#[test]
fn going_back_to_a_page_restores_what_its_iframes_showed() {
    let (_server, mut client, session, _fixture) = open_nested_pages();
    let nested = "a.contentWindow.c.contentWindow";
    let shown = format!(
        "[{nested}.__marker, {nested}.location.hash, JSON.stringify({nested}.history.state), \
          b.contentDocument?.body.textContent, b.contentWindow.location.hash, history.length].join()"
    );
    wait_for_value(
        &mut client,
        &session,
        &shown,
        &serde_json::json!("first,,null,b,,1"),
    );
    evaluate(
        &mut client,
        &session,
        &format!("{nested}.location.href = '/second'"),
    );
    wait_for_value(
        &mut client,
        &session,
        &shown,
        &serde_json::json!("second,,null,b,,2"),
    );
    evaluate(
        &mut client,
        &session,
        &format!("{nested}.history.pushState({{n: 1}}, '', '#deep')"),
    );
    let deep = serde_json::json!("second,#deep,{\"n\":1},b,,3");
    wait_for_value(&mut client, &session, &shown, &deep);

    for back in ["history.back()", "history.back()"] {
        go_to(&mut client, &session, "location.href = '/other'", "/other");
        assert_eq!(evaluate(&mut client, &session, "history.length"), 4);
        go_to(&mut client, &session, back, "/");
        let after = serde_json::json!("second,#deep,{\"n\":1},b,,4");
        wait_for_value(&mut client, &session, &shown, &after);
    }

    evaluate(&mut client, &session, "history.go(-2)");
    wait_for_value(
        &mut client,
        &session,
        &shown,
        &serde_json::json!("first,,null,b,,4"),
    );
    evaluate(&mut client, &session, "history.go(1)");
    wait_for_value(
        &mut client,
        &session,
        &shown,
        &serde_json::json!("second,,null,b,,4"),
    );

    go_to(&mut client, &session, "location.reload()", "/");
    wait_for_value(
        &mut client,
        &session,
        &shown,
        &serde_json::json!("first,,null,b,,4"),
    );
}

// https://html.spec.whatwg.org/multipage/browsers.html#determining-the-creation-sandboxing-flags
#[test]
fn a_reload_or_a_traversal_of_an_iframe_applies_its_current_sandbox() {
    let (_server, mut client, session, _fixture) = open_nested_pages();
    let shown = "[c.contentDocument === null, c.contentWindow.length, history.length].join()";
    let scripted = "c.contentWindow.__marker";
    evaluate(
        &mut client,
        &session,
        "window.c = document.body.appendChild(document.createElement('iframe'));\
         c.src = '/first';",
    );
    wait_for_value(&mut client, &session, scripted, &serde_json::json!("first"));
    evaluate(
        &mut client,
        &session,
        "c.contentWindow.history.pushState(1, '', '#x')",
    );
    evaluate(
        &mut client,
        &session,
        "c.contentWindow.location.href = '/second'",
    );
    wait_for_value(
        &mut client,
        &session,
        scripted,
        &serde_json::json!("second"),
    );
    evaluate(&mut client, &session, "c.sandbox = ''; history.back()");
    wait_for_value(&mut client, &session, shown, &serde_json::json!("true,0,3"));
    evaluate(
        &mut client,
        &session,
        "c.sandbox = 'allow-same-origin allow-scripts'; history.go(1)",
    );
    wait_for_value(
        &mut client,
        &session,
        scripted,
        &serde_json::json!("second"),
    );
}

// https://html.spec.whatwg.org/multipage/iframe-embed-object.html#attr-iframe-srcdoc
#[test]
fn a_new_srcdoc_document_is_a_step_of_the_joint_history() {
    let (_server, mut client, session, _fixture) = open_nested_pages();
    let text = "b.contentDocument?.body.textContent";
    wait_for_value(&mut client, &session, text, &serde_json::json!("b"));
    evaluate(
        &mut client,
        &session,
        "b.contentWindow.location.href = '/other'",
    );
    let marker = "b.contentWindow.__marker";
    wait_for_value(&mut client, &session, marker, &serde_json::json!("other"));
    evaluate(&mut client, &session, "b.srcdoc = '<p>two'");
    wait_for_value(&mut client, &session, text, &serde_json::json!("two"));
    evaluate(&mut client, &session, "location.hash = '#x'");
    assert_eq!(evaluate(&mut client, &session, "history.length"), 4);
    evaluate(&mut client, &session, "history.go(-2)");
    wait_for_value(&mut client, &session, marker, &serde_json::json!("other"));
    evaluate(&mut client, &session, "history.go(1)");
    wait_for_value(&mut client, &session, text, &serde_json::json!("two"));
    assert_eq!(evaluate(&mut client, &session, "history.length"), 4);
}

// https://html.spec.whatwg.org/multipage/browsing-the-web.html#document-state-resource
#[test]
fn a_reload_sends_the_form_of_a_posted_page_again() {
    let (server, mut client, session, _fixture) = open_nested_pages();
    go_to(
        &mut client,
        &session,
        "document.forms[0].submit()",
        "/posted",
    );
    let referrer = evaluate(&mut client, &session, "document.referrer");
    go_to(&mut client, &session, "location.reload()", "/posted");
    assert_eq!(
        evaluate(&mut client, &session, "document.referrer"),
        referrer
    );
    for head in server.wait_count("/posted", 2) {
        assert!(head.starts_with("POST /posted "), "{head}");
    }
}

// https://html.spec.whatwg.org/multipage/document-lifecycle.html#initialise-the-document-object
#[test]
fn a_popup_keeps_its_window_for_the_first_page_it_loads() {
    let (_server, mut client, session, _fixture) = open_nested_pages();
    evaluate(
        &mut client,
        &session,
        "window.log = [];\
         window.popup = open('/other');\
         popup.early = 1;\
         popup.addEventListener('load', () => log.push('load'));\
         1",
    );
    wait_for_value(
        &mut client,
        &session,
        "[popup.__marker, popup.early, log].join()",
        &serde_json::json!("other,1,load"),
    );
}

// https://html.spec.whatwg.org/multipage/nav-history-apis.html#dom-location-replace
#[test]
fn replacing_a_page_with_another_site_adds_no_step() {
    let (_server, mut client, session, _fixture, other_site) = open_tall_pages();
    assert_eq!(evaluate(&mut client, &session, "history.length"), 1);
    go_to(
        &mut client,
        &session,
        &format!("location.replace('{other_site}/other')"),
        "/other",
    );
    assert_eq!(evaluate(&mut client, &session, "history.length"), 1);
}

// https://html.spec.whatwg.org/multipage/browsing-the-web.html#sync-navigation-steps-queue-jumping-examples
#[test]
fn a_traversal_counts_from_the_step_it_was_queued_in() {
    let (_server, mut client, session, _fixture) = open_nested_pages();
    evaluate(
        &mut client,
        &session,
        "location.hash = '#1'; location.hash = '#2';\
         window.log = [];\
         addEventListener('popstate', () => log.push(location.hash));\
         history.back(); location.hash = '#3';",
    );
    wait_for_value(
        &mut client,
        &session,
        "log.join()",
        &serde_json::json!("#3,#1"),
    );
}

// https://html.spec.whatwg.org/multipage/nav-history-apis.html#shared-history-push/replace-state-steps
#[test]
fn a_full_history_forgets_its_oldest_steps() {
    let (_server, mut client, session, _fixture) = open_nested_pages();
    evaluate(
        &mut client,
        &session,
        "for (let i = 1; i <= 200; i++) history.pushState(i, '');\
         history.length",
    );
    assert_eq!(evaluate(&mut client, &session, "history.length"), 128);
    evaluate(&mut client, &session, "history.go(-127)");
    wait_for_value(
        &mut client,
        &session,
        "history.state",
        &serde_json::json!(73),
    );
    assert_eq!(evaluate(&mut client, &session, "history.length"), 128);
}

// https://html.spec.whatwg.org/multipage/browsing-the-web.html#restorable-scrollable-regions
#[test]
fn going_back_restores_the_scroll_position_of_a_shadow_tree() {
    let page = b"<!doctype html><div id=host><template shadowrootmode=open>\
        <div style='height:100px;overflow:auto'><p style='height:900px'></div></template></div>";
    let server = TestServer::start(
        vec![
            ("/", ok("text/html", page)),
            ("/other", ok("text/html", b"<!doctype html>")),
        ],
        None,
    );
    let origin = format!("http://{}", server.address());
    let (_fixture, mut client, session) =
        open_page("tinybrowser-shadow-scroll", &format!("{origin}/"));
    let scroller = "host.shadowRoot.querySelector('div')";
    evaluate(
        &mut client,
        &session,
        &format!("{scroller}.scrollTop = 300"),
    );
    go_to(&mut client, &session, "location.href = '/other'", "/other");
    go_to(&mut client, &session, "history.back()", "/");
    assert_eq!(
        evaluate(&mut client, &session, &format!("{scroller}.scrollTop")),
        300
    );
}

// https://w3c.github.io/navigation-timing/#dom-performancenavigationtiming-type
#[test]
fn a_document_knows_how_it_was_reached() {
    let server = TestServer::start(
        vec![
            (
                "/",
                ok("text/html", b"<!doctype html><iframe src=/child></iframe>"),
            ),
            ("/child", ok("text/html", b"<!doctype html>child")),
            ("/next", ok("text/html", b"<!doctype html>next")),
        ],
        None,
    );
    let url = format!("http://{}/", server.address());
    let (_fixture, mut client, session) = open_page("tinybrowser-navigation-type", &url);
    let types = "[self, ...Array.from(frames)].map(view => view.performance.getEntriesByType('navigation')[0].type).concat(performance.navigation.type)";
    let expect = |client: &mut cdp::Client, expected: &serde_json::Value| {
        wait_for_value(client, &session, types, expected);
    };
    expect(&mut client, &serde_json::json!(["navigate", "navigate", 0]));
    client
        .call("Page.reload", &serde_json::json!({}), Some(&session))
        .expect("reload");
    expect(&mut client, &serde_json::json!(["reload", "navigate", 1]));
    evaluate(&mut client, &session, "frames[0].location.reload()");
    expect(&mut client, &serde_json::json!(["reload", "reload", 1]));
    navigate(
        &mut client,
        &session,
        &format!("{url}next"),
        std::time::Duration::from_secs(10),
    );
    expect(&mut client, &serde_json::json!(["navigate", 0]));
    evaluate(&mut client, &session, "history.back()");
    expect(
        &mut client,
        &serde_json::json!(["back_forward", "back_forward", 2]),
    );
}
