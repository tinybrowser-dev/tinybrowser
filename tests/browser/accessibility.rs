// https://w3c.github.io/accname/#mapping_additional_nd_te

use serde_json::{Value, json};

use crate::fixture::Page;

const PAGE: &[u8] = b"<!doctype html>\
    <style>#generated::before { content: 'Pre' }</style>\
    <button id=generated> save  file </button>\
    <span id=hidden hidden>Hidden <b>label</b></span>\
    <a href=/ aria-labelledby=hidden>link</a>\
    <label>Amount <input value=5></label>\
    <img alt='A cat' src=missing.png>\
    <nav title=Main></nav>";

#[test]
fn the_accessibility_tree_has_computed_roles_and_names() {
    let mut page = Page::open("tinybrowser-accessibility", PAGE);
    let tree = page.call("Accessibility.getFullAXTree", &json!({}));
    let named: Vec<[&str; 2]> = tree["nodes"]
        .as_array()
        .expect("nodes")
        .iter()
        .filter(|node| node["ignored"] == Value::Bool(false))
        .map(|node| {
            [&node["role"]["value"], &node["name"]["value"]]
                .map(|value| value.as_str().unwrap_or_default())
        })
        .collect();
    for expected in [
        ["button", "Pre save file"],
        ["link", "Hidden label"],
        ["textbox", "Amount"],
        ["image", "A cat"],
        ["navigation", "Main"],
    ] {
        assert!(named.contains(&expected), "{expected:?} in {named:?}");
    }
}
