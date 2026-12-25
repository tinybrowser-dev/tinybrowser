use serde_json::json;

use crate::cdp::next_screencast_frame;
use crate::fixture::{Page, Screenshot, TestServer, base64_decode, evaluate, ok, open_page};

const PAGE: &[u8] = b"<!doctype html>\
    <style>\
    body { margin: 0; font: 20px/30px monospace; color: black; background: white }\
    p { margin: 0; width: 300px; height: 30px }\
    #custom::selection { background: rgb(0, 255, 0); color: rgb(255, 0, 0) }\
    #backed::selection { background: rgb(255, 255, 0) }\
    input, textarea { font: 20px/30px monospace; border: 0; padding: 0; margin: 0; width: 300px;\
        display: block; outline: 0; caret-color: transparent }\
    </style>\
    <p id=plain>plain <b>bold</b> text</p>\
    <p id=custom>custom <span>inline</span></p>\
    <p id=backed>background only</p>\
    <p style='user-select: none'>unselectable</p>\
    <p id=rtl dir=rtl>&#1513;&#1500;&#1493;&#1501;</p>\
    <p><img width=40 height=30 src=\"data:image/svg+xml,<svg xmlns='http://www.w3.org/2000/svg' \
        width='40' height='30'><rect width='40' height='30'/></svg>\"></p>\
    <input id=field value=value style='height: 30px'>\
    <textarea id=area rows=2 style='height: 60px'>first&#10;second</textarea>";

const DEFAULT: [u8; 3] = [51, 103, 209];
const WHITE: [u8; 3] = [255, 255, 255];
const BLACK: [u8; 3] = [0, 0, 0];
const GREEN: [u8; 3] = [0, 255, 0];
const RED: [u8; 3] = [255, 0, 0];
const YELLOW: [u8; 3] = [255, 255, 0];

fn count(shot: &Screenshot, left: u32, top: u32, width: u32, color: [u8; 3]) -> usize {
    shot.region(left, top, width, 30)
        .iter()
        .filter(|pixel| {
            pixel
                .iter()
                .zip(color)
                .all(|(&actual, expected)| actual.abs_diff(expected) <= 2)
        })
        .count()
}

fn highlighted(shot: &Screenshot, top: u32) -> bool {
    count(shot, 0, top, 300, DEFAULT) > 100
}

// https://drafts.csswg.org/css-pseudo-4/#highlight-pseudos
#[test]
fn the_selection_paints_over_page_text_and_images() {
    let mut page = Page::open("tinybrowser-selection-paint", PAGE);
    let before = page.screenshot();
    assert!(!highlighted(&before, 0), "nothing selected yet");

    page.evaluate("getSelection().selectAllChildren(document.body)");
    let shot = page.screenshot();
    assert!(highlighted(&shot, 0), "the system highlight");
    assert!(count(&shot, 0, 0, 300, WHITE) > 100);
    assert_eq!(count(&shot, 0, 0, 160, BLACK), 0, "selected text is white");
    assert!(
        count(&shot, 0, 30, 300, GREEN) > 100,
        "::selection background"
    );
    assert!(count(&shot, 0, 30, 300, RED) > 20, "::selection color");
    assert_eq!(count(&shot, 0, 30, 140, BLACK), 0);
    assert!(count(&shot, 0, 60, 300, YELLOW) > 100);
    assert!(
        count(&shot, 0, 60, 300, BLACK) > 20,
        "a background alone keeps the text colour"
    );
    assert_eq!(
        shot.region(0, 90, 300, 30),
        before.region(0, 90, 300, 30),
        "user-select: none"
    );
    assert!(count(&shot, 250, 120, 50, DEFAULT) > 100, "right to left");
    assert_eq!(count(&shot, 0, 120, 200, DEFAULT), 0);
    assert_eq!(count(&shot, 5, 150, 30, BLACK), 0, "a tinted image");
    assert!(count(&shot, 5, 150, 30, [0, 52, 158]) > 500);

    page.evaluate(
        "const text = plain.firstChild; getSelection().setBaseAndExtent(text, 3, text, 1)",
    );
    let shot = page.screenshot();
    assert!(
        count(&shot, 0, 0, 60, DEFAULT) > 100,
        "a backward selection"
    );
    assert_eq!(count(&shot, 60, 0, 240, DEFAULT), 0);

    page.evaluate("getSelection().removeAllRanges()");
    assert_eq!(
        page.screenshot().region(0, 0, 300, 180),
        before.region(0, 0, 300, 180)
    );
}

// https://dom.spec.whatwg.org/#contained
#[test]
fn a_selection_that_ends_inside_an_svg_stops_there() {
    let mut page = Page::open(
        "tinybrowser-selection-svg",
        b"<!doctype html><style>body { margin: 0; font: 20px/30px monospace } svg { display: block }\
          p { margin: 0 }</style><p id=first>first</p>\
          <svg width=40 height=30><g id=inner><rect width=1 height=1 /></g><g></g></svg>\
          <p>last</p>",
    );
    page.evaluate("getSelection().setBaseAndExtent(first, 0, inner, 1)");
    let shot = page.screenshot();
    assert!(highlighted(&shot, 0));
    assert!(count(&shot, 0, 30, 40, DEFAULT) > 100, "the svg");
    assert_eq!(count(&shot, 0, 60, 300, DEFAULT), 0, "after the end");
}

// https://html.spec.whatwg.org/multipage/form-control-infrastructure.html#textFieldSelection
#[test]
fn a_focused_text_field_paints_its_selection() {
    let mut page = Page::open("tinybrowser-field-selection-paint", PAGE);
    page.evaluate("field.setSelectionRange(1, 4)");
    assert!(!highlighted(&page.screenshot(), 180), "not focused");

    page.evaluate("field.focus()");
    let shot = page.screenshot();
    assert!(highlighted(&shot, 180));
    assert_eq!(count(&shot, 0, 180, 10, DEFAULT), 0, "before the selection");
    assert_eq!(
        count(&shot, 60, 180, 240, DEFAULT),
        0,
        "after the selection"
    );

    page.evaluate("field.setSelectionRange(0, 0)");
    assert!(!highlighted(&page.screenshot(), 180));

    page.evaluate("area.focus(); area.select()");
    let shot = page.screenshot();
    assert!(!highlighted(&shot, 180), "the input lost focus");
    assert!(highlighted(&shot, 210), "the first line");
    assert!(highlighted(&shot, 240), "the second line");

    page.evaluate("field.value = 'x'.repeat(60); field.focus(); field.setSelectionRange(58, 60)");
    assert!(highlighted(&page.screenshot(), 180), "scrolled into view");

    page.evaluate("area.focus(); area.select(); area.blur()");
    assert!(!highlighted(&page.screenshot(), 210));
    assert_eq!(page.evaluate("area.selectionEnd"), json!(12));
}

// https://html.spec.whatwg.org/multipage/iframe-embed-object.html#the-iframe-element
#[test]
fn the_selection_in_a_frame_paints() {
    let mut page = Page::open(
        "tinybrowser-frame-selection-paint",
        b"<!doctype html><body style='margin:0'><iframe style='border:0;width:300px;height:60px' \
            srcdoc=\"<body style='margin:0;font:20px/30px monospace'>framed text\"></iframe>",
    );
    page.evaluate(
        "new Promise(resolve => { const frame = document.querySelector('iframe'); \
         const select = () => resolve(frame.contentDocument.getSelection()\
             .selectAllChildren(frame.contentDocument.body)); \
         frame.contentDocument.body?.textContent ? select() : frame.onload = select; })",
    );
    assert!(highlighted(&page.screenshot(), 0));
}

// https://chromedevtools.github.io/devtools-protocol/tot/Page/#method-startScreencast
#[test]
fn a_selection_change_sends_a_screencast_frame() {
    let server = TestServer::start(
        vec![(
            "/",
            ok(
                "text/html",
                b"<!doctype html><body style='margin:0;font:20px/30px monospace'>some text",
            ),
        )],
        None,
    );
    let url = format!("http://{}/", server.address());
    let (_fixture, mut client, session) = open_page("tinybrowser-selection-screencast", &url);
    client
        .call(
            "Page.startScreencast",
            &json!({"format": "png"}),
            Some(&session),
        )
        .expect("start screencast");
    let first = next_screencast_frame(&mut client, &session);
    client
        .call(
            "Page.screencastFrameAck",
            &json!({"sessionId": first["params"]["sessionId"]}),
            Some(&session),
        )
        .expect("ack");

    evaluate(
        &mut client,
        &session,
        "getSelection().selectAllChildren(document.body)",
    );
    let second = next_screencast_frame(&mut client, &session);
    let data = |frame: &serde_json::Value| {
        base64_decode(frame["params"]["data"].as_str().expect("frame data"))
    };
    assert_ne!(data(&first), data(&second));
}
