// https://html.spec.whatwg.org/multipage/browsing-the-web.html#navigate-to-a-fragment

use serde_json::{Value, json};

use crate::fixture::{Page, TestServer, evaluate, ok, open_page, poll_until};

const SETTLED_LOG: &str =
    "new Promise(done => setTimeout(() => done(log.splice(0).join(' ')), 50))";

const FRAGMENT: &[u8] = b"<!doctype html><a id=link href='#clicked'>x</a><script>\
    globalThis.log = [];\
    addEventListener('popstate', event => {\
      log.push(`popstate:${event.state}:${location.hash}`);\
      history.replaceState(log.length, '');\
    });\
    addEventListener('hashchange', () => log.push(`hashchange:${history.state}`));\
    </script>";

#[test]
fn a_fragment_link_fires_popstate_before_hashchange() {
    let mut page = Page::open("tinybrowser-fragment-link", FRAGMENT);
    page.click("#link");
    assert_eq!(
        page.evaluate(SETTLED_LOG),
        json!("popstate:null:#clicked hashchange:1")
    );
    assert_eq!(
        page.evaluate(&format!("location.hash = 'script'; {SETTLED_LOG}")),
        json!("popstate:null:#script hashchange:1")
    );
    assert_eq!(page.evaluate("history.length"), json!(3));
}

const SCROLL: &[u8] = b"<!doctype html><style>div { height: 3000px }</style>\
    <a id=link href='#a' style='position: fixed; top: 0'>x</a>\
    <div></div><p id=a>a</p><div></div><p id=b>b</p><div></div>\
    <script>\
    globalThis.log = [];\
    const state = name => log.push([name, location.hash, scrollY > 0 ? 'scrolled' : 'top',\
      document.querySelector(':target')?.id ?? '-'].join(':'));\
    addEventListener('popstate', () => {\
      state('popstate');\
      if (globalThis.redirect && location.hash === '#a') {\
        location.hash = redirect;\
        state('returned');\
      }\
    });\
    </script>";

const RESET: &str = "globalThis.redirect = undefined; history.replaceState(null, '', '/'); \
    location.hash = 'none'; history.replaceState(null, '', '/'); scrollTo(0, 0); \
    log.splice(0); document.querySelector(':target')?.id ?? '-'";

const AT_B: &str = "[Math.round(document.getElementById('b').getBoundingClientRect().top) < 50, \
    document.querySelector(':target').id]";

// https://html.spec.whatwg.org/multipage/browsing-the-web.html#scroll-to-the-fragment-identifier
#[test]
fn a_fragment_navigation_scrolls_and_targets_after_popstate() {
    let mut page = Page::open("tinybrowser-fragment-scroll", SCROLL);
    page.click("#link");
    assert_eq!(page.evaluate(SETTLED_LOG), json!("popstate:#a:top:-"));
    assert_eq!(page.evaluate("scrollY > 0"), json!(true));

    assert_eq!(page.evaluate(RESET), json!("-"));
    assert_eq!(
        page.evaluate("location.hash = 'a'; log.splice(0).join(' ')"),
        json!("popstate:#a:top:-")
    );
    assert_eq!(page.evaluate("scrollY > 0"), json!(true));

    for navigate in [
        "location.hash = 'a'",
        "document.getElementById('link').click()",
    ] {
        assert_eq!(page.evaluate(RESET), json!("-"));
        page.evaluate(&format!("globalThis.redirect = 'b'; {navigate}"));
        assert_eq!(
            page.evaluate(SETTLED_LOG),
            json!("popstate:#a:top:- popstate:#b:top:- returned:#b:scrolled:b"),
            "{navigate}"
        );
        assert_eq!(page.evaluate(AT_B), json!([true, "b"]), "{navigate}");
    }
}

const HASH_CHANGE: &[u8] = b"<!doctype html><a id=link href='#a'>x</a><script>\
    globalThis.log = [];\
    addEventListener('popstate', () => log.push(`popstate:${location.hash}`));\
    addEventListener('hashchange', event =>\
      log.push(`hashchange:${new URL(event.oldURL).hash}>${new URL(event.newURL).hash}`));\
    globalThis.back = () => new Promise(done => {\
      addEventListener('popstate', () => setTimeout(() => done(log.splice(0).join(' ')), 50), { once: true });\
      history.back();\
    });\
    </script>";

// https://html.spec.whatwg.org/multipage/browsing-the-web.html#update-document-for-history-step-application
#[test]
fn hashchange_fires_only_when_the_fragment_changes() {
    let mut page = Page::open("tinybrowser-hashchange", HASH_CHANGE);
    page.click("#link");
    assert_eq!(
        page.evaluate(SETTLED_LOG),
        json!("popstate:#a hashchange:>#a")
    );
    page.click("#link");
    assert_eq!(page.evaluate(SETTLED_LOG), json!("popstate:#a"));
    page.evaluate("history.pushState(null, '', '?q#a')");
    assert_eq!(page.evaluate("back()"), json!("popstate:#a"));
    assert_eq!(page.evaluate("back()"), json!("popstate: hashchange:#a>"));
}

const DOCUMENT: &[u8] = b"<!doctype html><title>document</title>";

fn documents() -> TestServer {
    TestServer::start(
        vec![
            ("/", ok("text/html", DOCUMENT)),
            ("/page", ok("text/html", DOCUMENT)),
            ("/child", ok("text/html", DOCUMENT)),
        ],
        None,
    )
}

const SUBMIT: &str = "const submit = (page, target) => {\
      const form = page.body.appendChild(page.createElement('form'));\
      form.method = 'post';\
      form.action = new URL('/page#x', page.baseURI).href;\
      form.target = target;\
      form.submit();\
    };";

fn wait_for_new_document(client: &mut cdp::Client, session: &str) {
    poll_until("a new document", || {
        let fresh = "globalThis.marker === undefined && document.readyState === 'complete'";
        (evaluate(client, session, fresh) == Value::Bool(true)).then_some(())
    });
}

// https://html.spec.whatwg.org/multipage/browsing-the-web.html#navigate
#[test]
fn a_reload_or_a_post_of_a_fragment_url_loads_a_new_document() {
    let server = documents();
    let (_fixture, mut client, session) = open_page(
        "tinybrowser-fragment-reload",
        &format!("http://{}/page#x", server.address()),
    );
    let length = evaluate(
        &mut client,
        &session,
        "globalThis.marker = 1; history.length",
    );

    evaluate(&mut client, &session, "location.reload()");
    server.wait_count("/page", 2);
    wait_for_new_document(&mut client, &session);
    assert_eq!(evaluate(&mut client, &session, "history.length"), length);

    evaluate(
        &mut client,
        &session,
        &format!("globalThis.marker = 1; {SUBMIT} submit(document, '')"),
    );
    let posted = server.wait_count("/page", 3);
    assert!(posted[2].starts_with("POST /page "), "{}", posted[2]);
    wait_for_new_document(&mut client, &session);
}

// https://html.spec.whatwg.org/multipage/nav-history-apis.html#window-open-steps
#[test]
fn a_post_to_a_named_window_at_a_fragment_url_is_sent() {
    let server = documents();
    let (_fixture, mut client, session) = open_page(
        "tinybrowser-fragment-named-post",
        &format!("http://{}/", server.address()),
    );
    evaluate(
        &mut client,
        &session,
        "globalThis.other = open('/page#x', 'other'); 0",
    );
    server.wait_count("/page", 1);
    poll_until("the opened window", || {
        let loaded = "other.location.hash === '#x' && other.document.readyState === 'complete'";
        (evaluate(&mut client, &session, loaded) == Value::Bool(true)).then_some(())
    });
    evaluate(
        &mut client,
        &session,
        &format!("{SUBMIT} submit(document, 'other')"),
    );
    let posted = server.wait_count("/page", 2);
    assert!(posted[1].starts_with("POST /page "), "{}", posted[1]);
}

const FRAME: &str = "const loaded = action => new Promise(done => {\
      frame.onload = () => done('loaded');\
      setTimeout(() => done('kept'), 3000);\
      action();\
    });\
    const frame = document.createElement('iframe');\
    await loaded(() => { frame.src = '/child#x'; document.body.append(frame); });\
    const child = () => frame.contentWindow;\
    const fresh = async action => {\
      child().marker = 1;\
      return [await loaded(action), child().marker === undefined, child().location.hash, history.length];\
    };";

// https://html.spec.whatwg.org/multipage/browsing-the-web.html#navigate
#[test]
fn a_frame_reload_traversal_or_post_at_a_fragment_url_loads_a_new_document() {
    let server = documents();
    let (_fixture, mut client, session) = open_page(
        "tinybrowser-fragment-frame",
        &format!("http://{}/", server.address()),
    );
    let outcomes = evaluate(
        &mut client,
        &session,
        &format!(
            "(async () => {{ {FRAME} const length = history.length;\
               const reload = await fresh(() => child().location.reload());\
               const go = await fresh(() => child().history.go(0));\
               const post = await fresh(() => {{\
                 const page = child().document;\
                 const form = page.body.appendChild(page.createElement('form'));\
                 form.method = 'post';\
                 form.action = child().location.href;\
                 form.submit();\
               }});\
               await loaded(() => {{ child().location.href = '/child'; }});\
               const back = await fresh(() => history.back());\
               return [[reload, go].map(outcome => outcome.slice(0, 3).concat(outcome[3] - length)),\
                 post.slice(0, 3), back.slice(0, 3)]; }})()"
        ),
    );
    assert_eq!(
        outcomes,
        json!([
            [["loaded", true, "#x", 0], ["loaded", true, "#x", 0]],
            ["loaded", true, "#x"],
            ["loaded", true, "#x"]
        ])
    );
    assert!(
        server
            .history("/child")
            .iter()
            .any(|head| head.starts_with("POST /child "))
    );
}

// https://wicg.github.io/scroll-to-text-fragment/#extracting-the-fragment-directive
#[test]
fn a_page_never_sees_the_fragment_directive() {
    let server = TestServer::start(
        vec![
            (
                "/",
                ok(
                    "text/html",
                    b"<!doctype html><iframe src='/frame#part:~:text=x'></iframe>",
                ),
            ),
            ("/frame", ok("text/html", b"<!doctype html>frame")),
        ],
        None,
    );
    let (_fixture, mut client, session) = open_page(
        "tinybrowser-fragment-directive",
        &format!("http://{}/#part:~:text=x", server.address()),
    );
    assert_eq!(
        evaluate(
            &mut client,
            &session,
            "(async () => { const seen = [location.hash, document.URL.endsWith('/#part'), frames[0].location.hash]; \
             addEventListener('hashchange', event => seen.push(new URL(event.newURL).hash)); \
             location.hash = 'part:~:text=y'; seen.push(location.hash); \
             await new Promise(done => setTimeout(done, 50)); \
             location.hash = 'next:~:text=y'; seen.push(location.hash); \
             await new Promise(done => setTimeout(done, 50)); \
             history.pushState(null, '', '#pushed:~:text=z'); seen.push(location.hash); \
             return seen; })()",
        ),
        json!(["#part", true, "#part", "#part", "#next", "#next", "#pushed"])
    );
}
