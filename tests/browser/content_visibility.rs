// https://drafts.csswg.org/css-contain-2/#proximity-to-the-viewport

use serde_json::json;

use crate::fixture::Page;

const PAGE: &[u8] = b"<!doctype html><style>\
    body { margin: 0 }\
    #lead { height: 20000px }\
    #auto { content-visibility: auto; contain-intrinsic-size: 300px 5000px }\
    #inner { height: 5000px; background: rgb(0, 128, 0) }\
    </style>\
    <div id=lead></div><div id=auto><div id=inner></div></div>\
    <script>\
    const states = [];\
    auto.addEventListener('contentvisibilityautostatechange', e => states.push(e.skipped));\
    const frame = () => new Promise(requestAnimationFrame);\
    const skips = () => !inner.checkVisibility({ contentVisibilityAuto: true });\
    const skips_after_scroll = async () => {\
      await frame();\
      await frame();\
      scrollTo(0, 20000);\
      const seen = [];\
      for (let i = 0; i < 3; i++) { await frame(); seen.push(skips()) }\
      return seen;\
    };\
    </script>";

// https://html.spec.whatwg.org/multipage/webappapis.html#update-the-rendering
#[test]
fn contents_scrolled_into_view_show_one_rendering_update_later() {
    let mut page = Page::open("tinybrowser-content-visibility", PAGE);
    assert_eq!(
        page.evaluate("skips_after_scroll()"),
        json!([true, false, false])
    );
    assert_eq!(page.evaluate("states"), json!([true, false]));
}

#[test]
fn a_screenshot_right_after_a_scroll_shows_the_contents() {
    let mut page = Page::open("tinybrowser-content-visibility-shot", PAGE);
    page.evaluate("frame().then(frame)");
    assert_eq!(page.evaluate("skips()"), json!(true));
    page.evaluate("scrollTo(0, 20000)");
    assert_eq!(page.screenshot().pixel(10, 10), [0, 128, 0, 255]);
}
