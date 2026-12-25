// https://html.spec.whatwg.org/multipage/document-sequences.html#child-navigable

use std::time::Duration;

use serde_json::{Value, json};

use crate::fixture::{
    Fixture, TestServer, attach, create_target, evaluate, load_page, navigate, ok, open_page,
    poll_until, start_daemon,
};

const CHILD: &[u8] = b"<!doctype html><p id=child title=kept>child</p>";
const BUSY_CHILD: &[u8] = b"<!doctype html><script>
const end = performance.now() + 50;
while (performance.now() < end);
parent.seen_by_child = parent.frames_seen;
</script>";
const POSTING_CHILD: &[u8] =
    b"<!doctype html><script>onload = () => parent.postMessage('loaded', '*');</script>";

fn blank_server() -> TestServer {
    TestServer::start(
        vec![
            ("/", ok("text/html", b"<!doctype html><body></body>")),
            ("/child", ok("text/html", CHILD)),
            ("/busy", ok("text/html", BUSY_CHILD)),
            ("/posting", ok("text/html", POSTING_CHILD)),
        ],
        Some("/beacon"),
    )
}

fn open_blank(name: &str) -> (TestServer, Fixture, cdp::Client, String) {
    let server = blank_server();
    let (fixture, client, session) = open_page(name, &format!("http://{}/", server.address()));
    (server, fixture, client, session)
}

fn in_frame(client: &mut cdp::Client, session: &str, source: &str) -> Value {
    evaluate(
        client,
        session,
        &format!(
            "(async () => {{
                const frame = document.createElement('iframe');
                const loaded = () => new Promise(resolve => {{ frame.onload = resolve; }});
                document.body.append(frame);
                {source}
            }})()"
        ),
    )
}

// https://webidl.spec.whatwg.org/#internally-create-a-new-object-implementing-the-interface
#[test]
fn nodes_of_an_untouched_iframe_belong_to_its_own_window() {
    let (_server, _fixture, mut client, session) = open_blank("tinybrowser-frame-realm");
    assert_eq!(
        in_frame(
            &mut client,
            &session,
            "frame.src = '/child';
             await loaded();
             const child = frame.contentDocument.getElementById('child');
             const title = child.getAttributeNode('title');
             const inner = frame.contentWindow;
             return [title.value, title instanceof inner.Attr, title instanceof Attr,
                 child instanceof inner.HTMLParagraphElement, frame.contentDocument.location.pathname,
                 inner instanceof inner.Window, inner.constructor === inner.Window];"
        ),
        json!(["kept", true, false, true, "/child", true, true])
    );
}

// https://html.spec.whatwg.org/multipage/browsing-the-web.html#unload
#[test]
fn removing_an_iframe_runs_the_unload_listeners_of_the_page_that_removes_it() {
    let (_server, _fixture, mut client, session) = open_blank("tinybrowser-frame-unload");
    assert_eq!(
        in_frame(
            &mut client,
            &session,
            "const seen = [];
             frame.contentWindow.addEventListener('pagehide', () => {
                 seen.push('pagehide');
                 document.body.append('changed');
             });
             frame.contentWindow.onunload = () => seen.push('unload');
             frame.remove();
             return [seen, document.body.textContent];"
        ),
        json!([["pagehide", "unload"], "changed"])
    );
}

// https://w3c.github.io/beacon/#sec-sendBeacon-method
// https://html.spec.whatwg.org/multipage/document-lifecycle.html#destroy-a-document
#[test]
fn many_short_lived_iframes_fit_in_one_task_and_send_their_beacons() {
    let server = blank_server();
    let (_fixture, mut client) =
        start_daemon("tinybrowser-frame-reuse", &["--js-heap-limit", "80"]);
    let url = format!("http://{}/", server.address());
    let session = load_page(&mut client, &url, Duration::from_secs(10));
    server.release();
    assert_eq!(
        evaluate(
            &mut client,
            &session,
            "(() => {
                let sent = 0;
                for (let index = 0; index < 60; index++) {
                    const frame = document.body.appendChild(document.createElement('iframe'));
                    const body = index < 20 ? new ArrayBuffer(4) : null;
                    if (body !== null) sent += frame.contentWindow.navigator.sendBeacon('/beacon', body);
                    frame.contentDocument.body.append(String(index));
                    frame.remove();
                }
                return sent;
            })()",
        ),
        json!(20)
    );
    poll_until("every beacon of a removed iframe", || {
        (server.history("/beacon").len() == 20).then_some(())
    });
}

// https://html.spec.whatwg.org/multipage/iframe-embed-object.html#iframe-load-event-steps
#[test]
fn a_blob_document_fires_one_load() {
    let (_server, _fixture, mut client, session) = open_blank("tinybrowser-frame-blob");
    assert_eq!(
        in_frame(
            &mut client,
            &session,
            "let loads = 0;
             frame.onload = () => { loads++; };
             frame.src = URL.createObjectURL(new Blob(['<p>blob'], { type: 'text/html' }));
             await new Promise(resolve => setTimeout(resolve, 200));
             return [loads, frame.contentDocument.body.textContent];"
        ),
        json!([1, "blob"])
    );
}

// https://html.spec.whatwg.org/multipage/window-object.html#windowproxy-delete
#[test]
fn deleting_through_a_window_proxy_deletes_from_its_window() {
    let (_server, _fixture, mut client, session) = open_blank("tinybrowser-frame-delete");
    assert_eq!(
        in_frame(
            &mut client,
            &session,
            "frame.src = '/child';
             await loaded();
             frame.contentWindow.marker = 1;
             const deleted = delete frame.contentWindow.marker;
             return [deleted, 'marker' in frame.contentWindow, delete frame.contentWindow[0]];"
        ),
        json!([true, false, true])
    );
}

// https://html.spec.whatwg.org/multipage/browsers.html#crossoriginset-(-o,-p,-v,-receiver-)
#[test]
fn a_cross_origin_window_takes_a_new_location_and_nothing_else() {
    let (server, _fixture, mut client, session) = open_blank("tinybrowser-frame-location");
    let other = format!("http://localhost:{}", server.address().port());
    assert_eq!(
        in_frame(
            &mut client,
            &session,
            &format!(
                "frame.src = '{other}/child';
                 await loaded();
                 const refused = [];
                 for (const attempt of [
                     () => {{ frame.contentWindow.other = 1; }},
                     () => frame.contentWindow.location.reload(),
                     () => frame.contentWindow.location.href,
                     () => {{ delete frame.contentWindow.other; }},
                 ]) {{
                     try {{ attempt(); }} catch (error) {{ refused.push(error.name); }}
                 }}
                 frame.contentWindow.location = location.origin + '/child';
                 await loaded();
                 return [refused, frame.contentDocument.location.pathname];"
            )
        ),
        json!([
            [
                "SecurityError",
                "SecurityError",
                "SecurityError",
                "SecurityError"
            ],
            "/child"
        ])
    );
}

// https://html.spec.whatwg.org/multipage/document-lifecycle.html#completely-finish-loading — the load of an iframe is a task of its own, so a rendering update that is already due runs before it.
#[test]
fn a_due_frame_runs_before_the_load_of_an_iframe() {
    let (_server, _fixture, mut client, session) = open_blank("tinybrowser-frame-load-task");
    assert_eq!(
        evaluate(
            &mut client,
            &session,
            "(async () => {
              window.frames_seen = 0;
              const count = () => { frames_seen++; requestAnimationFrame(count); };
              requestAnimationFrame(count);
              const iframe = document.createElement('iframe');
              iframe.src = '/busy';
              const loaded = new Promise(resolve => { iframe.onload = () => resolve(frames_seen); });
              document.body.append(iframe);
              return await loaded > seen_by_child;
            })()",
        ),
        json!(true),
    );
}

// https://html.spec.whatwg.org/multipage/iframe-embed-object.html#iframe-load-event-steps
#[test]
fn the_load_of_an_iframe_comes_before_a_message_its_document_posted() {
    let (_server, _fixture, mut client, session) = open_blank("tinybrowser-frame-load-message");
    assert_eq!(
        evaluate(
            &mut client,
            &session,
            "new Promise(resolve => {
              const order = [];
              const seen = name => { order.push(name); if (order.length === 2) resolve(order); };
              const iframe = document.createElement('iframe');
              iframe.src = '/posting';
              iframe.onload = () => seen('load');
              onmessage = () => seen('message');
              document.body.append(iframe);
            })",
        ),
        json!(["load", "message"]),
    );
}

// https://tc39.es/ecma262/#sec-weak-ref.prototype.deref
#[test]
fn a_quiet_page_releases_the_objects_of_an_iframe_it_removed() {
    let (_server, _fixture, mut client, session) = open_blank("tinybrowser-frame-collection");
    assert_eq!(
        in_frame(
            &mut client,
            &session,
            "const kept = new WeakRef(frame.contentWindow.Array);
             const alive = kept.deref() !== undefined;
             frame.remove();
             await new Promise(resolve => setTimeout(resolve, 1000));
             return [alive, kept.deref() === undefined];"
        ),
        json!([true, true])
    );
}

// https://html.spec.whatwg.org/multipage/webappapis.html#concept-n-noscript
#[test]
fn a_page_cannot_run_scripts_in_an_iframe_sandboxed_without_allow_scripts() {
    let (_server, _fixture, mut client, session) = open_blank("tinybrowser-frame-sandbox-scripts");
    let mut ran_in = |sandbox: &str| {
        in_frame(
            &mut client,
            &session,
            &format!(
                "frame.sandbox = '{sandbox}';
                 frame.remove();
                 document.body.append(frame);
                 const inner = frame.contentWindow, page = frame.contentDocument;
                 inner.ran = [];
                 const script = page.createElement('script');
                 script.textContent = 'ran.push(\"element\")';
                 page.body.append(script);
                 page.body.append(page.createRange()
                     .createContextualFragment('<script>ran.push(\"fragment\")</' + 'script>'));
                 inner.setTimeout('ran.push(\"timeout\")', 0);
                 const interval = inner.setInterval('ran.push(\"interval\")', 1);
                 await new Promise(resolve => inner.setTimeout(resolve, 50));
                 inner.clearInterval(interval);
                 return [...new Set(inner.ran)];"
            ),
        )
    };
    assert_eq!(ran_in("allow-same-origin"), json!([]));
    assert_eq!(
        ran_in("allow-same-origin allow-scripts"),
        json!(["element", "fragment", "timeout", "interval"])
    );
}

const BLOB_READER: &[u8] = b"<!doctype html><script>
onmessage = async event => {
  const fetched = await fetch(event.data).then(() => true, () => false);
  const child = document.createElement('iframe');
  child.src = event.data;
  await new Promise(resolve => { child.onload = resolve; document.body.append(child); });
  const loaded = child.contentDocument !== null;
  URL.revokeObjectURL(event.data);
  event.source.postMessage([fetched, loaded], '*');
};
</script><body>";

const READ_BLOB_IN_FRAME: &str = "(async (frame_url, blob_url) => {
  const frame = document.createElement('iframe');
  frame.src = frame_url;
  await new Promise(resolve => { frame.onload = resolve; document.body.append(frame); });
  const answer = new Promise(resolve => { onmessage = event => resolve(event.data); });
  frame.contentWindow.postMessage(blob_url, '*');
  return answer;
})";

// https://w3c.github.io/FileAPI/#check-for-same-partition-blob-url-usage
#[test]
fn a_blob_url_works_only_under_the_top_level_site_that_created_it() {
    let server = TestServer::start(
        vec![
            ("/", ok("text/html", b"<!doctype html><body>")),
            ("/reader", ok("text/html", BLOB_READER)),
        ],
        None,
    );
    let port = server.address().port();
    let owner_origin = format!("http://127.0.0.1:{port}");
    let (_fixture, mut client, owner) =
        open_page("tinybrowser-blob-partition", &format!("{owner_origin}/"));
    let other_target = create_target(&mut client, "about:blank");
    let other = attach(&mut client, &other_target);
    navigate(
        &mut client,
        &other,
        &format!("http://localhost:{port}/"),
        Duration::from_secs(10),
    );
    let blob_url = evaluate(
        &mut client,
        &owner,
        "URL.createObjectURL(new Blob(['<p>kept'], {type: 'text/html'}))",
    );
    let read = format!("{READ_BLOB_IN_FRAME}('{owner_origin}/reader', {blob_url})");
    assert_eq!(evaluate(&mut client, &other, &read), json!([false, false]));
    assert_eq!(evaluate(&mut client, &owner, &read), json!([true, true]));
    assert_eq!(
        evaluate(
            &mut client,
            &owner,
            &format!("fetch({blob_url}).then(() => 'kept', () => 'revoked')"),
        ),
        json!("revoked")
    );
}
