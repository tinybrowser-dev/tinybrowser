// https://drafts.csswg.org/cssom-view/#dom-element-getclientrects

use crate::fixture::{TestServer, evaluate, ok, open_page};

const PAGE: &[u8] =
    b"<!doctype html><p><span id=text>text</span><span id=empty></span><a id=after>after</a></p>";

#[test]
fn an_empty_inline_element_has_one_box_where_it_sits_in_the_line() {
    let server = TestServer::start(vec![("/", ok("text/html", PAGE))], None);
    let (_fixture, mut client, session) = open_page(
        "tinybrowser-inline-rects",
        &format!("http://{}/", server.address()),
    );
    assert_eq!(
        evaluate(
            &mut client,
            &session,
            "(() => { const [text, empty, after] = ['text', 'empty', 'after'].map(id => document.getElementById(id)); \
             const rects = empty.getClientRects(); \
             return [rects.length, rects[0].width, rects[0].height === text.getClientRects()[0].height, \
             rects[0].left === text.getBoundingClientRect().right, rects[0].left === after.getBoundingClientRect().left, \
             empty.offsetLeft === after.offsetLeft]; })()",
        ),
        serde_json::json!([1, 0, true, true, true, true])
    );
}
