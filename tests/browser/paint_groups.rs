// https://drafts.csswg.org/css-color-4/#transparency

use crate::fixture::Page;

const PAGE: &[u8] = b"<!doctype html><style>\
    body { margin: 0; font: 20px/40px monospace }\
    div { height: 40px; margin-bottom: 60px }\
    #block { width: 40px; opacity: 0.5; background: lime; outline: 10px solid lime }\
    #block i { display: block; width: 100px; height: 20px; background: lime }\
    span { opacity: 0.5; position: relative }\
    b { position: absolute; top: 0; width: 50px; height: 40px; background: lime; z-index: 1 }\
    </style>\
    <div id=block><i></i></div>\
    <div><span>text<b></b></span></div>";

const HALF: [u8; 4] = [127, 255, 127, 255];

fn near(actual: [u8; 4], expected: [u8; 4]) -> bool {
    actual
        .iter()
        .zip(expected)
        .all(|(&a, b)| a.abs_diff(b) <= 1)
}

#[test]
fn opacity_applies_once_to_the_outline_the_overflow_and_positioned_children() {
    let mut page = Page::open("tinybrowser-paint-groups", PAGE);
    let shot = page.screenshot();
    for (what, x, y) in [
        ("the box", 20, 30),
        ("the outline", 20, 45),
        ("a child over the box", 20, 10),
        ("a child outside the box", 80, 10),
        ("a positioned child of an inline element", 70, 120),
    ] {
        let pixel = shot.pixel(x, y);
        assert!(near(pixel, HALF), "{what}: {pixel:?}");
    }
}
