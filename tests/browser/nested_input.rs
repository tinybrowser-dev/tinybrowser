// https://infra.spec.whatwg.org/#algorithm-limits

use serde_json::json;

use crate::fixture::{Page, ok};

const CASES: &str = include_str!("nested_input.js");

fn survives(group: &str, levels: u32) {
    let mut page = Page::serve(
        &format!("tinybrowser-nested-{group}"),
        vec![
            (
                "/",
                ok(
                    "text/html",
                    b"<!doctype html><body><script src=/cases.js></script>",
                ),
            ),
            ("/cases.js", ok("text/javascript", CASES.as_bytes())),
        ],
    );
    let names = page.evaluate(&format!("nestedInputs('{group}')"));
    let names = names.as_array().expect("the group has cases");
    assert!(!names.is_empty(), "{group}");
    for name in names {
        let outcome = page.evaluate(&format!("feedNestedInput('{group}', {name}, {levels})"));
        assert!(
            outcome == json!("accepted") || outcome == json!("rejected"),
            "{name} at {levels} levels ended the renderer: {outcome}"
        );
        if matches!(group, "boxes" | "drawings") {
            page.screenshot();
        }
    }
}

#[test]
fn nested_scripts_cannot_overflow_the_stack() {
    survives("scripts", 50_000);
}

#[test]
fn nested_styles_cannot_overflow_the_stack() {
    survives("styles", 20_000);
}

#[test]
fn quadratic_nesting_cannot_overflow_the_stack() {
    survives("quadratic", 2000);
}

#[test]
fn nested_markup_cannot_overflow_the_stack() {
    survives("markup", 1500);
}

#[test]
fn nested_boxes_cannot_overflow_the_stack() {
    survives("boxes", 600);
}

#[test]
fn nested_drawings_cannot_overflow_the_stack() {
    survives("drawings", 300);
}
