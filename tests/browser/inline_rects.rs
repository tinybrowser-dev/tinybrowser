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

// https://drafts.csswg.org/css-position-3/#relpos-insets
#[test]
fn a_relatively_positioned_inline_moves_its_box_its_content_and_its_hits() {
    const RELATIVE: &[u8] = b"<!doctype html><style>body { margin: 0; font: 20px/20px monospace }\
        #outer, #inner { position: relative } #outer { left: 100px } #inner { top: 50px }</style>\
        <div><span id=outer>aaaa<span id=inner>bbbb<img id=image width=10 height=10></span></span></div>";
    let server = TestServer::start(vec![("/", ok("text/html", RELATIVE))], None);
    let (_fixture, mut client, session) = open_page(
        "tinybrowser-relative-inline",
        &format!("http://{}/", server.address()),
    );
    assert_eq!(
        evaluate(
            &mut client,
            &session,
            "(() => { const ids = ['outer', 'inner', 'image']; const nodes = ids.map(id => document.getElementById(id)); \
             const measure = () => nodes.map(node => { const { left, top } = node.getBoundingClientRect(); return [left, top]; }); \
             const middle = nodes[1].getClientRects()[0]; \
             const hit = document.elementFromPoint(middle.left + 5, middle.top + 10).id; \
             const moved = measure(); \
             nodes[0].style.position = nodes[1].style.position = 'static'; \
             const still = measure(); \
             return [hit, moved.map(([left, top], i) => [Math.round(left - still[i][0]), Math.round(top - still[i][1])])]; })()",
        ),
        serde_json::json!(["inner", [[100, 0], [100, 50], [100, 50]]])
    );
}
