// https://drafts.csswg.org/cssom-view/#scrolling

use serde_json::json;

use crate::fixture::Page;

const PAGE: &[u8] = b"<!doctype html><style>\
    body { margin: 0; height: 9000px }\
    #box { width: 100px; height: 100px; overflow: scroll }\
    #inner { height: 5000px }\
    </style>\
    <div id=box><div id=inner></div></div>\
    <script>\
    const smooth = top => ({ top, behavior: 'smooth' });\
    const top_and_result = async (target, scroll) => {\
      const result = await scroll;\
      return [target.scrollTop, result.interrupted];\
    };\
    </script>";

#[test]
fn a_scroll_promise_resolves_when_the_scroll_ends() {
    let mut page = Page::open("tinybrowser-scroll-promises", PAGE);
    assert_eq!(
        page.evaluate("top_and_result(box, box.scrollTo(0, 100))"),
        json!([100, false])
    );
    assert_eq!(
        page.evaluate("top_and_result(box, box.scrollTo(smooth(2000)))"),
        json!([2000, false])
    );
    assert_eq!(
        page.evaluate("top_and_result(document.scrollingElement, scrollTo(smooth(3000)))"),
        json!([3000, false])
    );
}

#[test]
fn another_scroll_or_a_removal_interrupts_a_smooth_scroll() {
    let mut page = Page::open("tinybrowser-scroll-interrupts", PAGE);
    assert_eq!(
        page.evaluate(
            "(() => { const first = box.scrollTo(smooth(2000)); box.scrollTop = 50; \
             return top_and_result(box, first) })()"
        ),
        json!([50, true])
    );
    assert_eq!(
        page.evaluate(
            "(() => { const target = box; const first = target.scrollTo(smooth(2000)); \
             target.remove(); return top_and_result(target, first) })()"
        ),
        json!([0, true])
    );
}
