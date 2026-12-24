// https://drafts.csswg.org/selectors-4/#the-hover-pseudo

use serde_json::{Value, json};

use crate::fixture::Page;

const SHADOW_REMOVAL: &[u8] = b"<!doctype html><style>\
    body { margin: 0 }\
    .host { width: 100px; height: 40px }\
    button { display: block; width: 100px; height: 40px }\
    #away { width: 100px; height: 40px }\
    </style>\
    <div class=host id=slotted><button id=child>x</button></div>\
    <div class=host id=nested></div>\
    <div class=host id=unwrapped><button>x</button></div>\
    <div id=away></div>\
    <script>\
    const shadow = (host, html) => {\
      const root = host.attachShadow({mode: 'open'});\
      root.innerHTML = html;\
      return root;\
    };\
    const slotted = shadow(document.getElementById('slotted'), '<div><slot></slot></div>');\
    const nested = shadow(document.getElementById('nested'),\
      '<div><button style=\"display:block;width:100px;height:40px\">x</button></div>');\
    const inner = shadow(nested.querySelector('div'), '<div><slot></slot></div>');\
    const unwrapped = shadow(document.getElementById('unwrapped'), '<div><slot></slot></div>');\
    globalThis.cases = {\
      slotted: {marked: [slotted.querySelector('div'), slotted.querySelector('slot')],\
        remove: () => document.getElementById('child').remove()},\
      nested: {marked: [inner.querySelector('div'), inner.querySelector('slot')],\
        remove: () => nested.querySelector('button').remove()},\
      unwrapped: {marked: [unwrapped.querySelector('div'), unwrapped.querySelector('slot')],\
        remove: () => unwrapped.querySelector('div').remove()},\
    };\
    </script>";

#[test]
fn removal_around_a_shadow_tree_leaves_no_stale_hover() {
    let mut page = Page::open("tinybrowser-hover-removal", SHADOW_REMOVAL);
    for case in ["slotted", "nested", "unwrapped"] {
        let marked = format!("cases.{case}.marked.map(element => element.matches(':hover'))");
        page.move_to(&format!("#{case}"));
        assert_eq!(page.evaluate(&marked), json!([true, true]), "{case}");
        page.evaluate(&format!("cases.{case}.remove()"));
        page.move_to("#away");
        assert_eq!(page.evaluate(&marked), json!([false, false]), "{case}");
    }
}

const SLOT_CHANGE: &[u8] = b"<!doctype html><style>\
    body { margin: 0 }\
    span { display: block; width: 100px; height: 40px }\
    </style>\
    <div id=host><span id=target slot=first>x</span></div>\
    <script>\
    const root = document.getElementById('host').attachShadow({mode: 'open'});\
    root.innerHTML = '<style>div { position: absolute; top: 0; left: 0 }</style>\
      <div id=first><slot name=first></slot></div><div id=second><slot name=second></slot></div>';\
    globalThis.hovered = () => [root.getElementById('first'), root.getElementById('second'),\
      document.getElementById('target')].map(element => element.matches(':hover'));\
    </script>";

#[test]
fn a_slot_change_moves_hover_to_the_new_ancestors() {
    let mut page = Page::open("tinybrowser-hover-slot-change", SLOT_CHANGE);
    page.move_to("#target");
    assert_eq!(page.evaluate("hovered()"), json!([true, false, true]));
    assert_eq!(
        page.evaluate(
            "document.getElementById('target').slot = 'second';\
             new Promise(done => requestAnimationFrame(() => requestAnimationFrame(() => done(hovered()))))"
        ),
        json!([false, true, true])
    );
}

const SELF_MOVING: &[u8] = b"<!doctype html><style>\
    body { margin: 0 }\
    a { display: block; width: 100px; height: 40px; margin-top: 100px }\
    #moved:hover { transform: translateY(-60px) }\
    #hidden:hover { display: none }\
    </style>\
    <a id=moved>x</a><a id=hidden>x</a>";

// https://html.spec.whatwg.org/multipage/webappapis.html#update-the-rendering
#[test]
fn hover_that_moves_its_own_target_changes_only_between_rendering_updates() {
    let mut page = Page::open("tinybrowser-hover-self-moving", SELF_MOVING);
    for (id, property, resting, hovered) in [("moved", "top", 100, 40), ("hidden", "width", 100, 0)]
    {
        page.move_to(&format!("#{id}"));
        let reads = page.evaluate(&format!(
            "(() => {{ const element = document.getElementById('{id}');\
             const read = () => {{ const value = element.getBoundingClientRect().{property};\
             return [element.matches(':hover'), value]; }};\
             return [read(), read()]; }})()"
        ));
        assert_eq!(reads[0], reads[1], "{id}");
        assert!(
            [json!([true, hovered]), json!([false, resting])].contains(&reads[0]),
            "{id}: the layout does not match the hover state: {reads}"
        );
        let frames = page.evaluate(&format!(
            "new Promise(done => {{ const seen = []; const frame = () => {{\
             seen.push(document.getElementById('{id}').matches(':hover'));\
             if (seen.length < 4) requestAnimationFrame(frame); else done(seen); }};\
             requestAnimationFrame(frame); }})"
        ));
        let first = frames[0].as_bool().expect("a hover state");
        assert_eq!(
            frames,
            Value::from(vec![first, !first, first, !first]),
            "{id}: each rendering update resolves hover once"
        );
    }
}
