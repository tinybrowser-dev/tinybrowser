// https://drafts.csswg.org/css-position-3/#sticky-pos

use serde_json::json;

use crate::fixture::Page;

const PAGE: &[u8] = b"<!doctype html><style>\
    body { margin: 0; height: 3000px }\
    #lead { height: 200px }\
    #bar { position: sticky; top: 0; height: 40px }\
    #menu { position: absolute; top: 40px; width: 50px; height: 60px }\
    table { border-spacing: 0; width: 300px; margin-left: 60px }\
    thead { position: sticky; top: 40px }\
    td, th { height: 40px; padding: 0 }\
    #notes { height: 400px; line-height: 20px }\
    #word { position: sticky; top: 50px }\
    </style>\
    <div id=lead></div><div id=bar>Title<div id=menu></div></div>\
    <table><thead><tr><th id=column>Name</th></tr></thead><tbody id=rows></tbody></table>\
    <div id=notes>Some <span id=word>words</span></div>\
    <script>\
    rows.innerHTML = '<tr><td>row</td></tr>'.repeat(20);\
    const top_of = id => document.getElementById(id).getBoundingClientRect().top;\
    const tops = () => ['bar', 'menu', 'column', 'word'].map(top_of);\
    const hit = (x, y) => { const e = document.elementFromPoint(x, y); return e.id || e.localName };\
    </script>";

#[test]
fn sticky_boxes_follow_every_scroll_and_stay_in_their_container() {
    let mut page = Page::open("tinybrowser-sticky", PAGE);
    assert_eq!(page.evaluate("tops()"), json!([200, 240, 240, 1080]));

    page.evaluate("scrollTo(0, 500)");
    assert_eq!(page.evaluate("tops()"), json!([0, 40, 40, 580]));
    assert_eq!(
        page.evaluate("[hit(5, 20), hit(5, 60), hit(100, 60), hit(100, 100)]"),
        json!(["bar", "menu", "column", "td"])
    );
    assert_eq!(page.evaluate("bar.offsetTop"), json!(500));

    page.evaluate("scrollTo(0, 1060)");
    assert_eq!(page.evaluate("tops()"), json!([0, 40, -20, 50]));

    page.evaluate("bar.scrollIntoView()");
    assert_eq!(page.evaluate("scrollY"), json!(200));
    assert_eq!(page.evaluate("tops()"), json!([0, 40, 40, 880]));
}
