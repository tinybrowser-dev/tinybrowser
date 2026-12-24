// https://html.spec.whatwg.org/multipage/links.html#link-type-stylesheet

use serde_json::json;

use crate::fixture::{TestServer, evaluate, ok, open_page, server};

// https://html.spec.whatwg.org/multipage/links.html#link-type-stylesheet — Chromium and WPT keep an empty sheet for a link that failed; the spec gives it none.
#[test]
fn a_link_whose_stylesheet_fails_fires_only_error_and_keeps_an_empty_sheet() {
    let (listener, address) = server();
    TestServer::serve_on(
        listener,
        vec![
            ("/", ok("text/html", b"<!doctype html><body>")),
            ("/good.css", ok("text/css", b"body { color: rgb(1, 2, 3) }")),
        ],
    );
    let (_fixture, mut client, session) = open_page(
        "tinybrowser-failed-stylesheet",
        &format!("http://localhost:{}/", address.port()),
    );
    assert_eq!(
        evaluate(
            &mut client,
            &session,
            "(async () => {
                const link = document.createElement('link');
                link.rel = 'stylesheet';
                document.head.append(link);
                const events = [];
                for (const type of ['load', 'error']) {
                    link.addEventListener(type, () => events.push(type));
                }
                const load = async href => {
                    events.length = 0;
                    link.href = href;
                    await new Promise(resolve => {
                        link.onload = link.onerror = resolve;
                    });
                    await new Promise(resolve => setTimeout(resolve, 100));
                    return [
                        events.join(),
                        link.sheet !== null,
                        document.styleSheets.length,
                        getComputedStyle(document.body).color,
                    ];
                };
                return [
                    await load('/missing.css'),
                    await load('/good.css'),
                    await load('/missing.css?again'),
                    await load('file:///missing.css'),
                ];
            })()",
        ),
        json!([
            ["error", true, 1, "rgb(0, 0, 0)"],
            ["load", true, 1, "rgb(1, 2, 3)"],
            ["error", true, 1, "rgb(0, 0, 0)"],
            ["error", true, 1, "rgb(0, 0, 0)"]
        ])
    );
}

// https://html.spec.whatwg.org/multipage/links.html#link-type-stylesheet
#[test]
fn a_stylesheet_the_link_no_longer_names_is_ignored_when_it_arrives() {
    let server = TestServer::start(
        vec![
            ("/", ok("text/html", b"<!doctype html><body>")),
            ("/slow.css", ok("text/css", b"body { color: rgb(9, 9, 9) }")),
            ("/good.css", ok("text/css", b"body { color: rgb(1, 2, 3) }")),
        ],
        Some("/slow.css"),
    );
    let (_fixture, mut client, session) = open_page(
        "tinybrowser-replaced-stylesheet",
        &format!("http://{}/", server.address()),
    );
    evaluate(
        &mut client,
        &session,
        "globalThis.events = [];
        globalThis.link = document.createElement('link');
        link.rel = 'stylesheet';
        link.onload = link.onerror = event => events.push(event.type);
        link.href = '/slow.css';
        document.head.append(link);
        true",
    );
    server.wait("/slow.css");
    evaluate(
        &mut client,
        &session,
        "new Promise(resolve => {
            link.addEventListener('load', () => resolve(true));
            link.href = '/good.css';
        })",
    );
    server.release();
    assert_eq!(
        evaluate(
            &mut client,
            &session,
            "(async () => {
                while (!performance.getEntriesByName(new URL('/slow.css', location)).length) {
                    await new Promise(resolve => setTimeout(resolve, 10));
                }
                await new Promise(resolve => setTimeout(resolve, 100));
                return [events, getComputedStyle(document.body).color];
            })()",
        ),
        json!([["load"], "rgb(1, 2, 3)"])
    );
}
