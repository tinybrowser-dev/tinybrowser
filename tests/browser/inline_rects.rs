// https://drafts.csswg.org/cssom-view/#dom-element-getclientrects

use crate::fixture::{Page, TestServer, evaluate, ok, open_page};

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

// https://drafts.csswg.org/cssom-view/#dom-range-getclientrects
// https://drafts.csswg.org/cssom-view/#dom-range-getboundingclientrect
#[test]
fn a_range_measures_the_text_and_the_elements_it_selects() {
    const RANGES: &[u8] = b"<!doctype html><style>body { margin: 0; font: 16px/20px monospace }\
        #line { width: max-content; margin: 0 } #wrap { width: 6ch } #gone { display: none }</style>\
        <p id=line>hello world foo</p><div id=wrap>aaaa bbbb cccc</div>\
        <div id=mixed>one <b id=bold>two</b> three<br id=break>four</div>\
        <div id=emoji>a&#x1F600;b</div><div id=space>   </div><div id=gone>gone</div>";
    let server = TestServer::start(vec![("/", ok("text/html", RANGES))], None);
    let (_fixture, mut client, session) = open_page(
        "tinybrowser-range-rects",
        &format!("http://{}/", server.address()),
    );
    let script = "(() => {
      const text = (id, index = 0) => document.getElementById(id).childNodes[index];
      const ch = document.getElementById('bold').getBoundingClientRect().width / 3;
      const box = r => [Math.round(r.x / ch), Math.round(r.y / 20), Math.round(r.width / ch)];
      const make = (start, from, end, to) => {
        const range = document.createRange();
        range.setStart(start, from);
        range.setEnd(end, to);
        return range;
      };
      const rects = range => [...range.getClientRects()].map(box);
      const bounds = range => box(range.getBoundingClientRect());
      const hello = make(text('line'), 0, text('line'), 5);
      const wrapped = make(text('wrap'), 2, text('wrap'), 12);
      const mixed = make(text('mixed'), 2, text('mixed', 4), 2);
      const element = document.getElementById('mixed');
      const bold = document.getElementById('bold').getBoundingClientRect();
      const inner = make(text('bold'), 0, text('bold'), 3).getBoundingClientRect();
      return [
        hello instanceof Range && hello.getClientRects() instanceof DOMRectList,
        rects(hello),
        rects(wrapped), bounds(wrapped),
        rects(mixed), bounds(mixed),
        rects(make(element, 3, element, 4)),
        rects(make(text('line'), 3, text('line'), 3)),
        rects(make(text('line'), 15, text('line'), 15)),
        rects(make(text('wrap'), 5, text('wrap'), 5)),
        rects(make(element, 1, element, 1)),
        rects(make(text('emoji'), 2, text('emoji'), 3)),
        rects(make(text('space'), 0, text('space'), 3)),
        rects(make(text('gone'), 0, text('gone'), 4)),
        rects(document.createRange()),
        bounds(document.createRange()),
        Math.abs(inner.width - bold.width) < 0.1 && inner.left === bold.left
          && inner.height < bold.height,
      ];
    })()";
    assert_eq!(
        evaluate(&mut client, &session, script),
        serde_json::json!([
            true,
            [[0, 0, 5]],
            [[2, 1, 2], [0, 2, 4], [0, 3, 2]],
            [0, 1, 4],
            [
                [2, 4, 2],
                [4, 4, 3],
                [4, 4, 3],
                [7, 4, 6],
                [13, 4, 0],
                [0, 5, 2]
            ],
            [0, 4, 13],
            [[13, 4, 0]],
            [[3, 0, 0]],
            [[15, 0, 0]],
            [[0, 2, 0]],
            [],
            [[1, 6, 2]],
            [],
            [],
            [],
            [0, 0, 0],
            true,
        ])
    );
}

// https://drafts.csswg.org/cssom-view/#dom-element-getclientrects
// https://drafts.csswg.org/cssom-view/#dom-htmlelement-offsettop
#[test]
fn scrolling_a_box_moves_what_it_holds_and_not_the_box() {
    const SCROLLERS: &[u8] = b"<!doctype html><style>body { margin: 0; font: 16px/20px monospace }\
        div.scroller { height: 20px; width: 200px; overflow: auto }</style>\
        <div class=scroller id=lines><span id=inline>first</span><br>second</div>\
        <div class=scroller id=blocks><div id=block>first</div><div>second</div></div>";
    let server = TestServer::start(vec![("/", ok("text/html", SCROLLERS))], None);
    let (_fixture, mut client, session) = open_page(
        "tinybrowser-scrolled-rects",
        &format!("http://{}/", server.address()),
    );
    let script = "(() => {
      const nodes = ['lines', 'inline', 'blocks', 'block'].map(id => document.getElementById(id));
      const range = document.createRange();
      range.selectNodeContents(nodes[1].firstChild);
      const tops = () => [...nodes, range].map(node => node.getBoundingClientRect().top);
      const before = tops();
      nodes[0].scrollTop = nodes[2].scrollTop = 20;
      return [tops().map((top, index) => Math.round(top - before[index])),
        nodes[1].offsetTop, nodes[3].offsetTop];
    })()";
    assert_eq!(
        evaluate(&mut client, &session, script),
        serde_json::json!([[0, -20, 0, -20, -20], 0, 20])
    );
}

// https://drafts.csswg.org/css-text-4/#letter-spacing-property
#[test]
fn letter_spacing_skips_inline_box_edges_and_formatting_characters() {
    const SPACED: &[u8] = b"<!doctype html><style>span { font: 20px monospace; letter-spacing: 10px }\
        b { font-weight: normal; padding: 0 3px }</style>\
        <span id=plain>abc</span><br><span id=padded>a<b>b</b>c</span><br><span id=marked>a&#x202A;b&#x202C;c</span>";
    let mut page = Page::open("tinybrowser-letter-spacing", SPACED);
    assert_eq!(
        page.evaluate(
            "(() => { const width = id => document.getElementById(id).getBoundingClientRect().width; \
             return ['padded', 'marked'].map(id => Math.round(width(id) - width('plain'))); })()"
        ),
        serde_json::json!([6, 0])
    );
}

// https://drafts.csswg.org/cssom-view/#dom-range-getclientrects
#[test]
fn text_that_loses_its_box_has_no_client_rects() {
    let mut page = Page::open(
        "tinybrowser-emptied-text",
        b"<!doctype html><div id=host>a<p>b</p></div>",
    );
    assert_eq!(
        page.evaluate(
            "(() => { const text = host.firstChild; const range = document.createRange(); \
             range.selectNodeContents(text); const count = () => range.getClientRects().length; \
             const before = count(); text.data = ''; return [before, count()]; })()"
        ),
        serde_json::json!([1, 0])
    );
}
