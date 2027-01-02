// https://html.spec.whatwg.org/multipage/parsing.html#speculative-html-parsing

use serde_json::json;

use crate::fixture::{PIXEL, TestServer, evaluate, ok, open_page, request_header};

const SCRIPT: &[u8] =
    b"(globalThis.ran ??= []).push(document.currentScript?.getAttribute('src') ?? 'module')";
const SLOW: &[u8] = b"globalThis.ran = ['/slow.js']";

const PAGE: &[u8] = b"<!doctype html><html><head>\
    <script src=/slow.js></script>\
    <base href=/sub/>\
    <meta name=referrer content=no-referrer>\
    <meta http-equiv=content-security-policy content=\"img-src 'self'; script-src 'self' 'unsafe-inline' 'unsafe-eval'\">\
    <link rel=stylesheet href=sheet.css>\
    <link rel=stylesheet href=print.css media=print>\
    <link rel=stylesheet href=other.css type=text/other>\
    </head><body>\
    <script src=classic.js></script>\
    <script defer src=defer.js></script>\
    <script type=module src=module.js></script>\
    <script type=text/plain src=data.js></script>\
    <template><img src=inert.png></template>\
    <p id=host><template shadowrootmode=open><img src=shadow.png></template></p>\
    <img id=image src=image.png srcset='dense.png 9x'>\
    <img src=lazy.png loading=lazy style='margin-top:9999px'>\
    <svg><image href=vector.png /><script src=foreign.js></script></svg>\
    </body></html>";

const SPECULATED: [&str; 7] = [
    "/sub/sheet.css",
    "/sub/classic.js",
    "/sub/defer.js",
    "/sub/module.js",
    "/sub/shadow.png",
    "/sub/image.png",
    "/sub/vector.png",
];

const LEFT_ALONE: [&str; 7] = [
    "/sub/print.css",
    "/sub/other.css",
    "/sub/data.js",
    "/sub/inert.png",
    "/sub/dense.png",
    "/sub/lazy.png",
    "/sub/foreign.js",
];

#[test]
fn a_blocked_parser_fetches_what_follows_once() {
    let mut routes = vec![
        ("/", ok("text/html", PAGE)),
        ("/slow.js", ok("text/javascript", SLOW)),
    ];
    for path in SPECULATED.into_iter().chain(LEFT_ALONE) {
        routes.push((
            path,
            match path.rsplit_once('.').expect("an extension").1 {
                "css" => ok("text/css", b"body { color: rgb(1, 2, 3) }"),
                "js" => ok("text/javascript", SCRIPT),
                _ => ok("image/png", PIXEL),
            },
        ));
    }
    let server = TestServer::start(routes, Some("/slow.js"));
    let url = format!("http://{}/", server.address());
    std::thread::scope(|scope| {
        scope.spawn(|| {
            for path in SPECULATED {
                let head = server.wait(path);
                assert_eq!(request_header(&head, "referer"), None, "{path}");
            }
            for path in LEFT_ALONE {
                assert!(!server.requested(path), "{path} must wait for its element");
            }
            server.release();
        });
        let (_fixture, mut client, session) = open_page("tinybrowser-speculation", &url);
        assert_eq!(
            evaluate(
                &mut client,
                &session,
                "[ran, getComputedStyle(document.body).color, image.naturalWidth, \
                 host.shadowRoot.querySelector('img').naturalWidth, \
                 performance.getEntriesByType('resource').filter(entry => entry.name.endsWith('/sheet.css')).length]",
            ),
            json!([
                ["/slow.js", "classic.js", "defer.js", "module"],
                "rgb(1, 2, 3)",
                1,
                1,
                1
            ])
        );
    });
    for path in SPECULATED {
        assert_eq!(server.history(path).len(), 1, "{path}");
    }
}

// https://html.spec.whatwg.org/multipage/dynamic-markup-insertion.html#document-write-steps
#[test]
fn written_markup_is_scanned_ahead_of_the_network() {
    let page = b"<!doctype html><body><script>\
        document.write(\"<script src=/slow.js></scr\" + \"ipt><img src=/written.png><img src=/spl\")</script>\
        it.png><img src=/network.png>";
    let images = ["/written.png", "/split.png", "/network.png"];
    let mut routes = vec![
        ("/", ok("text/html", page)),
        ("/slow.js", ok("text/javascript", SLOW)),
    ];
    routes.extend(images.map(|path| (path, ok("image/png", PIXEL))));
    let server = TestServer::start(routes, Some("/slow.js"));
    let url = format!("http://{}/", server.address());
    std::thread::scope(|scope| {
        scope.spawn(|| {
            for path in images {
                server.wait(path);
            }
            server.release();
        });
        let (_fixture, mut client, session) = open_page("tinybrowser-written-speculation", &url);
        assert_eq!(
            evaluate(
                &mut client,
                &session,
                "[...document.images].map(image => image.naturalWidth)",
            ),
            json!([1, 1, 1])
        );
    });
    for path in images {
        assert_eq!(server.history(path).len(), 1, "{path}");
    }
}
