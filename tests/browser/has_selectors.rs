// https://drafts.csswg.org/selectors-4/#relational

use serde_json::json;

use crate::fixture::Page;

const PAGE: &[u8] = b"<!doctype html><style>\
    #list, #form, #lead { color: rgb(0, 0, 0) }\
    #list:has(> .on) { color: rgb(1, 0, 0) }\
    #list:has(li + .last) { color: rgb(2, 0, 0) }\
    #form:has(input:disabled) b { color: rgb(3, 0, 0) }\
    #lead:has(+ #list li[data-open]) { color: rgb(4, 0, 0) }\
    </style>\
    <p id=lead>Lead</p><ul id=list><li id=first>One</ul>\
    <form id=form><input id=field><b id=label>Label</b></form>\
    <script>const red = id => \
    Number(getComputedStyle(document.getElementById(id)).color.match(/[0-9]+/)[0]);</script>";

#[test]
fn has_follows_every_change_below_and_after_its_anchor() {
    let mut page = Page::open("tinybrowser-has", PAGE);
    assert_eq!(
        page.evaluate("[red('list'), red('label'), red('lead')]"),
        json!([0, 0, 0])
    );
    assert_eq!(
        page.evaluate("first.className = 'on'; red('list')"),
        json!(1)
    );
    assert_eq!(page.evaluate("first.className = ''; red('list')"), json!(0));
    assert_eq!(
        page.evaluate("first.insertAdjacentHTML('afterend', '<li class=last>Two'); red('list')"),
        json!(2)
    );
    assert_eq!(
        page.evaluate("list.lastChild.remove(); red('list')"),
        json!(0)
    );
    assert_eq!(
        page.evaluate("field.disabled = true; red('label')"),
        json!(3)
    );
    assert_eq!(page.evaluate("field.remove(); red('label')"), json!(0));
    assert_eq!(
        page.evaluate("first.dataset.open = ''; red('lead')"),
        json!(4)
    );
}
