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

// https://drafts.fxtf.org/filter-effects-2/#BackdropFilterProperty
#[test]
fn backdrop_filter_blurs_behind_and_clips_to_border_box() {
    const HTML: &[u8] = b"<!doctype html><style>\
        body { margin: 0; background: #fff }\
        .bg { position: absolute; left: 0; top: 0; width: 100px; height: 200px; background: #000 }\
        .glass { position: absolute; left: 50px; top: 40px; width: 100px; height: 100px;\
                 backdrop-filter: blur(8px); background: rgba(255, 255, 255, 0.01) }\
        </style><div class=bg></div><div class=glass></div>";
    let mut page = Page::open("tinybrowser-backdrop-filter", HTML);
    let shot = page.screenshot();
    let blurred_edge = shot.pixel(100, 90);
    assert!(
        blurred_edge[0] > 40 && blurred_edge[0] < 220,
        "backdrop-filter must blur the black/white boundary behind the box, got {blurred_edge:?}"
    );
    let outside_white = shot.pixel(160, 90);
    assert!(
        outside_white[0] > 250 && outside_white[1] > 250 && outside_white[2] > 250,
        "backdrop-filter must stay clipped to its border box, got {outside_white:?}"
    );
}

// https://drafts.fxtf.org/filter-effects-1/#FilterProperty
#[test]
fn css_color_filters_invert_and_grayscale_render() {
    const HTML: &[u8] = b"<!doctype html><style>\
        body { margin: 0; background: #fff }\
        #inv { width: 80px; height: 80px; background: rgb(255, 0, 0); filter: invert(1) }\
        #gray { width: 80px; height: 80px; background: rgb(255, 0, 0); filter: grayscale(1) }\
        </style><div id=inv></div><div id=gray></div>";
    let mut page = Page::open("tinybrowser-color-filters", HTML);
    let shot = page.screenshot();
    let inv = shot.pixel(40, 40);
    assert!(
        inv[0] < 10 && inv[1] > 245 && inv[2] > 245,
        "invert(1) on red must produce cyan, got {inv:?}"
    );
    let gray = shot.pixel(40, 120);
    assert!(
        gray[0].abs_diff(gray[1]) <= 2
            && gray[1].abs_diff(gray[2]) <= 2
            && gray[0] > 30
            && gray[0] < 100,
        "grayscale(1) on red must produce neutral gray, got {gray:?}"
    );
}
