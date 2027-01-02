// https://drafts.csswg.org/css2/#floats

use serde_json::json;

use crate::fixture::Page;

const PAGE: &[u8] = b"<!doctype html><style>div { width: 400px; font: 16px/20px monospace }\
    #float { float: right; width: 200px; height: 20px } p { margin: 0 }</style>\
    <div><section id=wrapper><div id=float></div></section><p id=text></p></div>\
    <script>text.textContent = 'word '.repeat(32)</script>";

#[test]
fn lines_follow_a_float_that_changes_beside_them() {
    let mut page = Page::open("tinybrowser-float-changes", PAGE);
    assert_eq!(
        page.evaluate(
            "(() => { const wide = text.offsetHeight; const heights = []; \
             const measure = change => { change(); heights.push(text.offsetHeight > wide); }; \
             measure(() => float.style.height = '400px'); \
             measure(() => float.style.height = '20px'); \
             measure(() => float.style.height = '400px'); \
             measure(() => text.append('!')); \
             measure(() => text.style.color = 'red'); \
             measure(() => float.remove()); \
             return heights; })()"
        ),
        json!([true, false, true, true, true, false])
    );
}
