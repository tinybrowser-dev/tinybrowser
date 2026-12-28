// https://drafts.csswg.org/web-animations-1/

use serde_json::json;

use crate::fixture::Page;

const PAGE: &[u8] = b"<!doctype html><style>\
    #box { width: 100px; height: 10px; opacity: 0.5 !important }\
    #child { width: 50%; height: 1em }\
    </style><div id=box><div id=child></div></div>\
    <script>const style = (element, name) => getComputedStyle(element)[name];</script>";

#[test]
fn an_animation_sets_the_style_of_its_target_until_it_is_cancelled() {
    let mut page = Page::open("tinybrowser-web-animations-style", PAGE);
    page.evaluate(
        "window.grow = box.animate(\
           [{ width: '100px', opacity: 0 }, { width: '300px', opacity: 1 }],\
           { duration: 1000, easing: 'steps(2, end)' });\
         grow.pause();\
         grow.currentTime = 500;",
    );
    assert_eq!(
        page.evaluate("[style(box, 'width'), style(box, 'opacity'), child.offsetWidth]"),
        json!(["200px", "0.5", 100])
    );
    assert_eq!(
        page.evaluate("document.getAnimations()[0] === grow && box.getAnimations().length"),
        json!(1)
    );
    page.evaluate(
        "window.add = box.animate({ width: ['10px', '10px'] },\
           { duration: 1000, composite: 'add' });\
         add.pause();",
    );
    assert_eq!(page.evaluate("style(box, 'width')"), json!("210px"));
    page.evaluate("grow.commitStyles(); grow.cancel(); add.cancel();");
    assert_eq!(
        page.evaluate("[box.style.width, style(box, 'width'), document.getAnimations().length]"),
        json!(["200px", "200px", 0])
    );
}

#[test]
fn an_animation_runs_to_its_end_and_reports_it() {
    let mut page = Page::open("tinybrowser-web-animations-timing", PAGE);
    let outcome = page.evaluate(
        "(async () => {\
           const log = [];\
           const animation = box.animate({ width: '400px' }, { duration: 40, fill: 'forwards' });\
           animation.onfinish = event => log.push(event.type, event.currentTime);\
           log.push(animation.playState, animation.pending);\
           await animation.ready;\
           log.push(animation.pending, animation.startTime !== null);\
           const finished = new Promise(resolve =>\
             animation.addEventListener('finish', () => resolve()));\
           log.push(await animation.finished === animation);\
           await finished;\
           log.push(animation.playState, style(box, 'width'));\
           const aborted = box.animate(null, 1000);\
           const refused = aborted.finished.catch(error => error.name);\
           aborted.cancel();\
           log.push(await refused);\
           return log;\
         })()",
    );
    assert_eq!(
        outcome,
        json!([
            "running",
            true,
            false,
            true,
            true,
            "finish",
            40,
            "finished",
            "400px",
            "AbortError"
        ])
    );
}

#[test]
fn a_finished_animation_that_another_one_covers_is_removed() {
    let mut page = Page::open("tinybrowser-web-animations-replace", PAGE);
    let outcome = page.evaluate(
        "(async () => {\
           const options = { duration: 1, fill: 'forwards' };\
           const first = box.animate({ width: '150px' }, options);\
           const removed = new Promise(resolve => { first.onremove = resolve; });\
           const second = box.animate({ width: '250px' }, options);\
           await removed;\
           return [first.replaceState, second.replaceState, style(box, 'width')];\
         })()",
    );
    assert_eq!(outcome, json!(["removed", "active", "250px"]));
}
