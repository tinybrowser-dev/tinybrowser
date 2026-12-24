// https://html.spec.whatwg.org/multipage/interaction.html#activation

use serde_json::{Value, json};

use crate::fixture::{Page, TestServer, ok};
use crate::webdriver;

const KEYBOARD: &[u8] = b"<!doctype html>\
    <button id=button type=button>x</button>\
    <button id=stopped type=button>x</button>\
    <button id=released type=button>x</button>\
    <button id=opener type=button>x</button><button id=item type=button>x</button>\
    <details id=details><summary id=summary>x</summary></details>\
    <a id=link href='#there'>x</a>\
    <div id=plain tabindex=0>x</div>\
    <form id=form><input id=box type=checkbox><input id=text>\
    <button id=submit>x</button><button id=disabled disabled>x</button></form>\
    <script>\
    globalThis.log = [];\
    const on = (id, type, listener) => document.getElementById(id).addEventListener(type, listener);\
    addEventListener('click', event => log.push(`click:${event.target.id}:${event.isTrusted}:${event.detail}`));\
    on('form', 'submit', event => { event.preventDefault(); log.push(`submit:${event.submitter.id}`); });\
    on('stopped', 'keydown', event => event.preventDefault());\
    on('released', 'keyup', event => event.preventDefault());\
    on('opener', 'keydown', () => document.getElementById('item').focus());\
    </script>";

#[test]
fn enter_and_space_activate_the_focused_element() {
    let mut page = Page::open("tinybrowser-keyboard-activation", KEYBOARD);
    for (id, key, expected) in [
        ("button", "Enter", "click:button:true:0"),
        ("button", " ", "click:button:true:0"),
        ("stopped", "Enter", ""),
        ("stopped", " ", ""),
        ("released", "Enter", "click:released:true:0"),
        ("released", " ", ""),
        ("opener", "Enter", "click:item:true:0"),
        ("opener", " ", ""),
        ("plain", "Enter", ""),
        ("plain", " ", ""),
        ("link", " ", ""),
        ("submit", "Enter", "click:submit:true:0 submit:submit"),
        ("submit", " ", "click:submit:true:0 submit:submit"),
        ("text", "Enter", "click:submit:true:0 submit:submit"),
        ("box", "Enter", "click:submit:true:0 submit:submit"),
    ] {
        assert_eq!(page.press(id, key), json!(expected), "{key:?} on #{id}");
        assert_eq!(
            page.evaluate("document.querySelector(':active')"),
            json!(null),
            "{key:?} on #{id}"
        );
    }
    let state = "[document.getElementById('box').checked, document.getElementById('details').open, location.hash]";
    assert_eq!(page.evaluate(state), json!([false, false, ""]));
    assert_eq!(page.press("box", " "), json!("click:box:true:0"));
    assert_eq!(
        page.press("summary", "Enter"),
        json!("click:summary:true:0")
    );
    assert_eq!(page.press("link", "Enter"), json!("click:link:true:0"));
    assert_eq!(page.evaluate(state), json!([true, true, "#there"]));
    assert_eq!(page.press("summary", " "), json!("click:summary:true:0"));
    assert_eq!(page.evaluate(state), json!([true, false, "#there"]));
}

const STACKING: &[u8] = b"<!doctype html><style>\
    section { position: relative; height: 40px }\
    p, button { margin: 0; height: 20px; width: 100px }\
    .abs { position: absolute; left: 0; top: 0 }\
    .rel { position: relative }\
    </style>\
    <section><div><p class=abs></p><button class=rel id=a>x</button></div></section>\
    <section><div><p class=rel></p><button class=abs id=b>x</button></div></section>\
    <section><div><div><p class=abs></p></div><div><button class=rel id=c>x</button></div></div></section>\
    <section><div><p class=abs style='z-index: 1'></p><button class=rel style='z-index: 1' id=d>x</button></div></section>\
    <section><div><button class=abs style='z-index: 1' id=e>x</button><p class=rel></p></div></section>\
    <section><div><button class=abs id=f>x</button><p class=rel style='z-index: -1'></p></div></section>\
    <section style='display: flex'><div style='order: 1'><p class=abs></p><button class=rel id=g>x</button></div></section>";

// https://www.w3.org/TR/CSS22/zindex.html
#[test]
fn positioned_boxes_of_a_static_parent_stack_in_tree_order() {
    let mut page = Page::open("tinybrowser-stacking-order", STACKING);
    assert_eq!(
        page.evaluate(
            "[...document.querySelectorAll('button')].filter(button => { \
             const r = button.getBoundingClientRect(); \
             return document.elementFromPoint(r.x + r.width / 2, r.y + r.height / 2) !== button; \
             }).map(button => button.id)"
        ),
        json!([])
    );
    page.evaluate("addEventListener('click', event => globalThis.clicked = event.target.id); 0");
    page.click("#a");
    assert_eq!(page.evaluate("clicked"), json!("a"));
}

const HOVER: &[u8] = b"<!doctype html><style>\
    ul { margin: 0; padding: 0; list-style: none }\
    li { position: relative; height: 40px; width: 300px }\
    .destroy { display: none; position: absolute; top: 0; right: 10px; bottom: 0; width: 40px; height: 40px }\
    li:hover .destroy { display: block }\
    ul:active { opacity: 0.5 }\
    </style>\
    <ul id=list><li class=one><label>one</label><button class=destroy>x</button></li></ul>\
    <p id=away>away</p>\
    <div id=host><b>slotted</b></div>\
    <script>\
    globalThis.log = [];\
    const shadow = document.getElementById('host').attachShadow({mode: 'open'});\
    shadow.innerHTML = '<p>shadow</p><section><slot></slot></section>';\
    const matching = (root, pseudo) => [...root.querySelectorAll(`body *${pseudo}, section${pseudo}`)].map(e => e.localName).join(' ');\
    const list = document.getElementById('list');\
    const row = () => list.firstElementChild;\
    const state = () => [row().matches(':hover'), getComputedStyle(row().lastElementChild).display];\
    for (const type of ['mouseover', 'mouseenter', 'mouseout', 'mouseleave'])\
      row().addEventListener(type, event => { if (event.target === row()) log.push(type); });\
    list.addEventListener('click', event => {\
      if (event.target.className === 'destroy') log.push('destroy');\
      else row().replaceWith(row().cloneNode(true));\
    });\
    </script>";

// https://html.spec.whatwg.org/multipage/semantics-other.html#selector-hover
#[test]
fn a_pointer_move_updates_hover_and_the_styles_that_depend_on_it() {
    let mut page = Page::open("tinybrowser-hover", HOVER);
    assert_eq!(page.evaluate("state()"), json!([false, "none"]));
    page.move_to("li");
    assert_eq!(page.evaluate("state()"), json!([true, "block"]));
    assert_eq!(
        page.evaluate("log.join(' ')"),
        json!("mouseover mouseenter")
    );
    page.move_to("label");
    assert_eq!(
        page.evaluate("log.join(' ')"),
        json!("mouseover mouseenter mouseout")
    );
    page.move_to("#away");
    assert_eq!(page.evaluate("state()"), json!([false, "none"]));
    assert_eq!(
        page.evaluate("log.join(' ')"),
        json!("mouseover mouseenter mouseout mouseleave")
    );
    page.move_to("li");
    page.click("li");
    page.move_to("li");
    assert_eq!(page.evaluate("state()"), json!([true, "block"]));
    page.evaluate("log.length = 0");
    page.move_to(".destroy");
    page.click(".destroy");
    assert_eq!(page.evaluate("log.join(' ')"), json!("destroy"));

    page.move_to("#host b");
    assert_eq!(
        page.evaluate("[matching(document, ':hover'), matching(shadow, ':hover')]"),
        json!(["div b", "section"])
    );
}

// https://html.spec.whatwg.org/multipage/semantics-other.html#selector-active
#[test]
fn a_pressed_element_and_its_ancestors_match_active() {
    let mut page = Page::open("tinybrowser-active", HOVER);
    let state = "[matching(document, ':active'), getComputedStyle(list).opacity]";
    assert_eq!(page.evaluate(state), json!(["", "1"]));
    page.mouse("mousePressed", "label");
    assert_eq!(page.evaluate(state), json!(["ul li label", "0.5"]));
    page.mouse("mouseReleased", "label");
    assert_eq!(page.evaluate(state), json!(["", "1"]));
}

const MOVES: &[u8] = b"<!doctype html><style>\
    div, p, b { display: block; margin: 0; height: 30px; width: 100px }\
    #moved { position: absolute; left: 0; top: 200px }\
    </style>\
    <div id=closed><b id=slotted>slotted</b></div>\
    <div id=from><p id=moved>moved</p></div><div id=to></div>\
    <script>\
    globalThis.log = [];\
    const listen = (element, name) => {\
      for (const type of ['pointerover', 'pointerout', 'pointerenter', 'pointerleave'])\
        element.addEventListener(type, event => { if (event.target === element) log.push(`${type}:${name}`); });\
    };\
    const root = document.getElementById('closed').attachShadow({mode: 'closed'});\
    root.innerHTML = '<section><slot></slot></section>';\
    listen(root.querySelector('section'), 'section');\
    for (const id of ['closed', 'slotted', 'from', 'to', 'moved']) listen(document.getElementById(id), id);\
    </script>";

// https://drafts.csswg.org/css-scoping-1/#flat-tree
// https://w3c.github.io/pointerevents/#mapping-for-devices-that-support-hover
#[test]
fn boundary_events_follow_closed_slots_and_a_moved_target() {
    let mut page = Page::open("tinybrowser-boundaries", MOVES);
    page.move_to("#slotted");
    assert_eq!(
        page.evaluate("log.join(' ')"),
        json!("pointerover:slotted pointerenter:closed pointerenter:section pointerenter:slotted")
    );
    page.move_to("#moved");
    page.evaluate("log.length = 0; to.append(moved); 0");
    page.move_to("#moved");
    assert_eq!(
        page.evaluate("log.join(' ')"),
        json!("pointerleave:from pointerover:moved pointerenter:to")
    );
}

const CLICKS: &[u8] = b"<!doctype html><style>\
    button { display: block; margin: 0; height: 30px; width: 100px }\
    </style>\
    <div id=pair><button id=first>1</button><button id=second>2</button></div>\
    <div id=holder><button id=removed>3</button></div>\
    <script>\
    globalThis.log = [];\
    for (const type of ['click', 'dblclick'])\
      addEventListener(type, event => log.push(`${type}:${event.target.id}`), true);\
    removed.addEventListener('mousedown', () => removed.remove());\
    </script>";

// https://w3c.github.io/uievents/#event-type-click
#[test]
fn a_click_goes_to_the_common_ancestor_of_press_and_release() {
    let mut page = Page::open("tinybrowser-click-target", CLICKS);
    page.mouse("mousePressed", "#first");
    page.mouse("mouseReleased", "#second");
    assert_eq!(page.evaluate("log.join(' ')"), json!("click:pair"));
    page.evaluate("log.length = 0");
    let second = page.center("second");
    page.mouse("mousePressed", "#first");
    page.mouse_at("mouseReleased", &second, 2);
    assert_eq!(
        page.evaluate("log.join(' ')"),
        json!("click:pair dblclick:pair")
    );
    page.evaluate("log.length = 0");
    let removed = page.center("removed");
    page.mouse_at("mousePressed", &removed, 1);
    page.mouse_at("mouseReleased", &removed, 1);
    assert_eq!(page.evaluate("log.join(' ')"), json!(""));
}

const FOCUS: &[u8] = b"<!doctype html><style>\
    div, p, span, input, button, label, iframe { display: block; margin: 0; border: 0; padding: 0; height: 30px; width: 100px }\
    </style>\
    <div id=area tabindex=0><span id=inner>x</span></div>\
    <p id=away>away</p>\
    <input id=field><button id=kept>x</button><button id=unpressed>x</button>\
    <label id=label for=field>label</label>\
    <div id=host></div><iframe id=frame></iframe>\
    <script>\
    globalThis.log = [];\
    const name = () => document.activeElement.id || document.activeElement.localName;\
    const root = host.attachShadow({mode: 'open', delegatesFocus: true});\
    root.innerHTML = '<p style=\"height: 30px; margin: 0\">pad</p><input id=first><input id=preferred autofocus>';\
    kept.addEventListener('mousedown', event => event.preventDefault());\
    unpressed.addEventListener('pointerdown', event => event.preventDefault());\
    for (const type of ['pointerdown', 'mousedown'])\
      inner.addEventListener(type, () => log.push(`${type}:${name()}`));\
    </script>";

// https://w3c.github.io/uievents/#event-type-mousedown
// https://html.spec.whatwg.org/multipage/interaction.html#focus-delegate
#[test]
fn mousedown_focuses_the_nearest_focusable_area() {
    let mut page = Page::open("tinybrowser-mouse-focus", FOCUS);
    page.click("#inner");
    assert_eq!(
        page.evaluate("[log.join(' '), name()]"),
        json!(["pointerdown:body mousedown:body", "area"])
    );
    page.click("#away");
    assert_eq!(page.evaluate("name()"), json!("body"));
    page.click("#field");
    page.click("#kept");
    assert_eq!(page.evaluate("name()"), json!("field"));
    page.click("#unpressed");
    assert_eq!(page.evaluate("name()"), json!("field"));
    page.click("#label");
    assert_eq!(page.evaluate("name()"), json!("field"));
    page.mouse_on("mousePressed", "root.querySelector('p')");
    page.mouse_on("mouseReleased", "root.querySelector('p')");
    assert_eq!(page.evaluate("root.activeElement.id"), json!("preferred"));
    page.evaluate(
        "root.getElementById('first').focus(); globalThis.moves = []; \
         for (const type of ['focus', 'blur', 'focusin', 'focusout']) \
           root.addEventListener(type, () => moves.push(type), true); 0",
    );
    page.mouse_on("mousePressed", "root.querySelector('p')");
    page.mouse_on("mouseReleased", "root.querySelector('p')");
    page.evaluate("host.focus()");
    assert_eq!(
        page.evaluate("[root.activeElement.id, name(), moves.join(' ')]"),
        json!(["first", "host", ""])
    );
    page.evaluate("host.blur()");
    assert_eq!(
        page.evaluate("[root.activeElement, name(), moves.join(' ')]"),
        json!([null, "body", "blur focusout"])
    );
    page.evaluate("host.focus()");
    assert_eq!(page.evaluate("root.activeElement.id"), json!("preferred"));
    page.click("#frame");
    assert_eq!(page.evaluate("name()"), json!("frame"));
}

const EDITABLE: &[u8] = b"<!doctype html>\
    <div contenteditable=true id=editor><button type=button id=button>x</button>\
    <input type=checkbox id=box><details><summary id=summary>s</summary></details></div>\
    <button type=button id=held>x</button><button type=button id=other>x</button>\
    <div id=host></div>\
    <script>\
    globalThis.log = [];\
    addEventListener('click', event => log.push(`click:${event.composedPath()[0].id}`));\
    addEventListener('input', () => log.push('input'));\
    const root = host.attachShadow({mode: 'open'});\
    root.innerHTML = '<form id=form><input id=text></form><button form=form id=outside>go</button>';\
    root.getElementById('form').addEventListener('submit', event => {\
      event.preventDefault();\
      log.push(`submit:${event.submitter.id}`);\
    });\
    </script>";

// https://html.spec.whatwg.org/multipage/form-control-infrastructure.html#default-button
// https://html.spec.whatwg.org/multipage/interaction.html#activation
#[test]
fn keys_activate_in_editable_content_and_shadow_forms() {
    let mut page = Page::open("tinybrowser-editable-keys", EDITABLE);
    for (id, key, expected) in [
        ("button", "Enter", "click:button"),
        ("button", " ", "click:button"),
        ("summary", "Enter", "click:summary"),
        ("summary", " ", "click:summary"),
        ("box", " ", "click:box input"),
        ("box", "Enter", ""),
    ] {
        assert_eq!(page.press(id, key), json!(expected), "{key:?} on #{id}");
    }
    assert_eq!(page.evaluate("editor.textContent.trim()"), json!("xs"));

    page.evaluate("root.getElementById('text').focus(); log.length = 0");
    for kind in ["keyDown", "keyUp"] {
        page.input(
            "Input.dispatchKeyEvent",
            &json!({"type": kind, "key": "Enter"}),
        );
    }
    assert_eq!(
        page.evaluate("log.join(' ')"),
        json!("click:outside submit:outside")
    );

    page.evaluate("held.focus(); log.length = 0");
    page.input(
        "Input.dispatchKeyEvent",
        &json!({"type": "keyDown", "key": " "}),
    );
    assert_eq!(page.evaluate("held.matches(':active')"), json!(true));
    page.evaluate("other.focus()");
    assert_eq!(page.evaluate("held.matches(':active')"), json!(false));
    page.evaluate("held.focus()");
    page.input(
        "Input.dispatchKeyEvent",
        &json!({"type": "keyUp", "key": " "}),
    );
    assert_eq!(page.evaluate("log.join(' ')"), json!(""));

    page.input(
        "Input.dispatchKeyEvent",
        &json!({"type": "keyDown", "key": " "}),
    );
    let frames = page.call("Page.getFrameTree", &json!({}));
    let world = page.call(
        "Page.createIsolatedWorld",
        &json!({"frameId": frames["frameTree"]["frame"]["id"]}),
    );
    page.call(
        "Runtime.evaluate",
        &json!({
            "contextId": world["executionContextId"],
            "expression": "document.getElementById('other').focus(); document.getElementById('held').focus()",
        }),
    );
    page.input(
        "Input.dispatchKeyEvent",
        &json!({"type": "keyUp", "key": " "}),
    );
    assert_eq!(
        page.evaluate("[log.join(' '), held.matches(':active')]"),
        json!(["", false])
    );
}

const CANCEL: &str = "<!doctype html><style>\
    button { display: block; margin: 0; height: 30px; width: 100px }\
    </style>\
    <button id=target>x</button>\
    <script>\
    globalThis.log = [];\
    for (const type of ['pointercancel', 'pointerout', 'pointerleave', 'mouseout', 'mouseleave'])\
      target.addEventListener(type, () => log.push(type));\
    </script>";

// https://w3c.github.io/pointerevents/#the-pointercancel-event
#[test]
fn a_canceled_pointer_stops_being_active_and_a_pen_leaves() {
    let server = TestServer::start(vec![("/", ok("text/html", CANCEL.as_bytes()))], None);
    let (address, _fixture) = webdriver::start(Vec::new());
    let session = webdriver::create_session(&address);
    webdriver::navigate(&address, &session, &format!("http://{}/", server.address()));
    let post = |command: &str, body: Value| {
        webdriver::request(
            &address,
            "POST",
            &format!("/session/{session}/{command}"),
            Some(&body.to_string()),
        )["value"]
            .clone()
    };
    let run = |script: &str| post("execute/sync", json!({"script": script, "args": []}));
    let perform = |pointer: &str, actions: Value| {
        let reply = post(
            "actions",
            json!({"actions": [{
                "type": "pointer", "id": pointer,
                "parameters": {"pointerType": pointer}, "actions": actions,
            }]}),
        );
        assert_eq!(reply, Value::Null);
    };
    for (pointer, after) in [
        ("mouse", "pointercancel"),
        ("pen", "pointercancel pointerout pointerleave"),
    ] {
        perform(
            pointer,
            json!([
                {"type": "pointerMove", "x": 10, "y": 10},
                {"type": "pointerDown", "button": 0},
            ]),
        );
        assert_eq!(
            run("return target.matches(':active')"),
            json!(true),
            "{pointer}"
        );
        run("log.length = 0");
        perform(pointer, json!([{"type": "pointerCancel"}]));
        assert_eq!(
            run("return [log.join(' '), target.matches(':active')]"),
            json!([after, false]),
            "{pointer}"
        );
    }
}

const CLOSED: &[u8] = b"<!doctype html><div id=host></div><input id=light>\
    <script>\
    globalThis.log = [];\
    const root = host.attachShadow({mode: 'closed'});\
    root.innerHTML = '<input id=first><input id=second>';\
    const first = root.getElementById('first');\
    const second = root.getElementById('second');\
    const name = node => node === null ? null : node.id || node.localName;\
    for (const type of ['focus', 'blur', 'focusin', 'focusout']) {\
      for (const [where, node] of [['root', root], ['host', host]])\
        node.addEventListener(type, event => log.push(`${where}:${type}:${name(event.target)}:${name(event.relatedTarget)}`), true);\
    }\
    </script>";

// https://html.spec.whatwg.org/multipage/interaction.html#dom-documentorshadowroot-activeelement
// https://dom.spec.whatwg.org/#retarget
#[test]
fn a_closed_shadow_tree_takes_typing_and_retargets_its_focus() {
    let mut page = Page::open("tinybrowser-closed-shadow-focus", CLOSED);
    let active = "[name(document.activeElement), name(root.activeElement)]";
    assert_eq!(page.evaluate(active), json!(["body", null]));
    page.evaluate("first.focus()");
    assert_eq!(page.evaluate(active), json!(["host", "first"]));
    assert_eq!(
        page.evaluate("log.splice(0)"),
        json!([
            "host:focus:host:null",
            "root:focus:first:null",
            "host:focusin:host:null",
            "root:focusin:first:null"
        ])
    );
    for kind in ["keyDown", "keyUp"] {
        page.input("Input.dispatchKeyEvent", &json!({"type": kind, "key": "a"}));
    }
    assert_eq!(page.evaluate("first.value"), json!("a"));

    page.evaluate("second.focus()");
    assert_eq!(
        page.evaluate("log.splice(0)"),
        json!([
            "root:blur:first:second",
            "root:focusout:first:second",
            "root:focus:second:first",
            "root:focusin:second:first"
        ])
    );
    page.evaluate("light.focus()");
    assert_eq!(page.evaluate(active), json!(["light", null]));
    assert_eq!(
        page.evaluate("log.splice(0)"),
        json!([
            "host:blur:host:light",
            "root:blur:second:light",
            "host:focusout:host:light",
            "root:focusout:second:light"
        ])
    );
}

const REOPENED: &[u8] = b"<!doctype html><button id=button>x</button>";

// https://html.spec.whatwg.org/multipage/dynamic-markup-insertion.html#dom-document-open
#[test]
fn input_reaches_a_document_that_was_reopened_under_the_pointer() {
    let mut page = Page::open("tinybrowser-input-reopened", REOPENED);
    page.click("#button");
    page.mouse("mousePressed", "#button");
    page.evaluate(
        "document.open(); document.write('<!doctype html><button id=button>y</button>'); document.close(); \
         globalThis.log = []; \
         for (const type of ['pointerover', 'mousedown', 'click']) \
           button.addEventListener(type, () => log.push(type)); 0",
    );
    page.mouse("mouseReleased", "#button");
    page.click("#button");
    assert_eq!(
        page.evaluate("log.join(' ')"),
        json!("pointerover mousedown click")
    );
}

const SELECTION: &[u8] = b"<!doctype html><style>\
    body { margin: 0; font: 20px/30px monospace }\
    p, div, input, textarea { margin: 0; border: 0; padding: 0; width: 400px; height: 30px }\
    textarea { display: block; height: 90px; font: inherit } input { display: block; font: inherit }\
    .none { user-select: none }\
    </style>\
    <p id=first><span id=hello>hello</span> <b><span id=big>big</span></b> <span id=world>world</span></p>\
    <p id=second><span id=next>next</span> <span class=none>skip</span> <span id=line>line</span></p>\
    <p id=kept class=none>unselectable</p>\
    <p><span id=refused>refused</span></p>\
    <div contenteditable><span id=edit>editable</span> <span id=text>text</span></div>\
    <input id=field value='alpha beta gamma'>\
    <textarea id=area>one two\nthree four</textarea>\
    <div id=blank></div>\
    <script>\
    globalThis.log = [];\
    for (const type of ['selectstart', 'selectionchange']) document.addEventListener(type, () => log.push(type));\
    refused.addEventListener('selectstart', event => event.preventDefault());\
    globalThis.selected = () => String(getSelection());\
    globalThis.picked = element => element.value.slice(element.selectionStart, element.selectionEnd);\
    </script>";

fn point(page: &mut Page, id: &str, fraction: f64) -> Value {
    page.evaluate(&format!(
        "(() => {{ const r = document.getElementById('{id}').getBoundingClientRect(); \
         return [r.x + r.width * {fraction}, r.y + Math.min(r.height, 30) / 2]; }})()"
    ))
}

fn drag(page: &mut Page, from: &Value, to: &Value) {
    page.mouse_at("mousePressed", from, 1);
    page.mouse_at("mouseMoved", to, 1);
    page.mouse_at("mouseReleased", to, 1);
}

fn multi_click(page: &mut Page, at: &Value, count: u32) {
    for click in 1..=count {
        page.mouse_at("mousePressed", at, click);
        page.mouse_at("mouseReleased", at, click);
    }
}

// https://w3c.github.io/selection-api/#user-interactions
#[test]
fn the_mouse_selects_page_text() {
    let mut page = Page::open("tinybrowser-mouse-selection", SELECTION);
    let start = point(&mut page, "hello", 0.02);
    let end = point(&mut page, "world", 0.98);
    let next = point(&mut page, "next", 0.98);
    drag(&mut page, &start, &end);
    assert_eq!(page.evaluate("selected()"), json!("hello big world"));
    assert_eq!(
        page.evaluate("[log.includes('selectstart'), log.includes('selectionchange')]"),
        json!([true, true])
    );
    drag(&mut page, &end, &start);
    assert_eq!(
        page.evaluate("[selected(), getSelection().direction]"),
        json!(["hello big world", "backward"])
    );
    drag(&mut page, &start, &next);
    assert_eq!(page.evaluate("selected()"), json!("hello big worldnext"));
    let line = point(&mut page, "line", 0.98);
    let second = point(&mut page, "next", 0.02);
    drag(&mut page, &second, &line);
    assert_eq!(page.evaluate("selected()"), json!("next  line"));

    let big = point(&mut page, "big", 0.7);
    multi_click(&mut page, &big, 2);
    assert_eq!(page.evaluate("selected()"), json!("big"));
    multi_click(&mut page, &big, 3);
    assert_eq!(page.evaluate("selected()"), json!("hello big world"));
    page.mouse_at("mousePressed", &big, 2);
    page.mouse_at("mouseMoved", &end, 2);
    page.mouse_at("mouseReleased", &end, 2);
    assert_eq!(page.evaluate("selected()"), json!("big world"));

    multi_click(&mut page, &start, 1);
    assert_eq!(
        page.evaluate("[selected(), getSelection().type]"),
        json!(["", "Caret"])
    );
    page.input(
        "Input.dispatchMouseEvent",
        &json!({"type": "mousePressed", "x": end[0], "y": end[1], "button": "left", "clickCount": 1, "modifiers": 8}),
    );
    page.mouse_at("mouseReleased", &end, 1);
    assert_eq!(page.evaluate("selected()"), json!("hello big world"));

    page.click("#kept");
    assert_eq!(page.evaluate("selected()"), json!("hello big world"));
    page.click("#blank");
    assert_eq!(page.evaluate("selected()"), json!(""));
    let refused = point(&mut page, "refused", 0.5);
    multi_click(&mut page, &refused, 2);
    assert_eq!(page.evaluate("selected()"), json!(""));

    let edit = point(&mut page, "edit", 0.5);
    multi_click(&mut page, &edit, 2);
    assert_eq!(page.evaluate("selected()"), json!("editable"));
    let text = point(&mut page, "text", 0.98);
    drag(&mut page, &edit, &text);
    assert_eq!(
        page.evaluate("selected().endsWith('able text')"),
        json!(true)
    );
}

// https://html.spec.whatwg.org/multipage/form-control-infrastructure.html#textFieldSelection
#[test]
fn the_mouse_selects_text_in_fields() {
    let mut page = Page::open("tinybrowser-field-selection", SELECTION);
    let left = json!([1, page.center("field")[1]]);
    let right = json!([399, left[1]]);
    drag(&mut page, &left, &right);
    assert_eq!(page.evaluate("picked(field)"), json!("alpha beta gamma"));
    let beta = json!([page.evaluate("(() => { const c = document.createElement('canvas').getContext('2d'); c.font = '20px monospace'; return c.measureText('alpha be').width; })()"), left[1]]);
    multi_click(&mut page, &beta, 1);
    assert_eq!(
        page.evaluate("[field.selectionStart, field.selectionEnd]"),
        json!([8, 8])
    );
    multi_click(&mut page, &beta, 2);
    assert_eq!(page.evaluate("picked(field)"), json!("beta"));
    multi_click(&mut page, &beta, 3);
    assert_eq!(page.evaluate("picked(field)"), json!("alpha beta gamma"));
    let area = page.evaluate("[2, area.getBoundingClientRect().y + 45]");
    multi_click(&mut page, &area, 3);
    assert_eq!(page.evaluate("picked(area)"), json!("three four"));
    multi_click(&mut page, &area, 2);
    assert_eq!(page.evaluate("picked(area)"), json!("three"));
}

const CAPTURE: &[u8] = b"<!doctype html><style>\
    body { margin: 0 } div { width: 100px; height: 100px } #box:hover { color: rgb(1, 2, 3) }\
    </style><div id=box>box</div><div id=other>other</div>\
    <script>\
    globalThis.log = [];\
    for (const type of ['gotpointercapture', 'lostpointercapture', 'pointermove', 'pointerup', 'mousemove', 'mouseup', 'click'])\
      document.addEventListener(type, event => log.push(type + ':' + (event.target.id || event.target.nodeName)));\
    box.addEventListener('pointerdown', event => box.setPointerCapture(event.pointerId));\
    globalThis.thrown = run => { try { run(); return 'none'; } catch (error) { return error.name; } };\
    </script>";

// https://w3c.github.io/pointerevents/#setting-pointer-capture
#[test]
fn a_captured_pointer_sends_its_events_to_the_capture_target() {
    let mut page = Page::open("tinybrowser-pointer-capture", CAPTURE);
    assert_eq!(
        page.evaluate(
            "[thrown(() => box.setPointerCapture(99)), \
             thrown(() => box.releasePointerCapture(99)), box.hasPointerCapture(99)]"
        ),
        json!(["NotFoundError", "NotFoundError", false])
    );

    let inside = json!([50, 50]);
    let outside = json!([50, 150]);
    page.mouse_at("mousePressed", &inside, 1);
    page.mouse_at("mouseMoved", &outside, 1);
    assert_eq!(
        page.evaluate("[box.hasPointerCapture(1), getComputedStyle(box).color]"),
        json!([true, "rgb(1, 2, 3)"])
    );
    page.mouse_at("mouseReleased", &outside, 1);
    assert_eq!(
        page.evaluate("log.splice(log.indexOf('gotpointercapture:box')).join(' ')"),
        json!(
            "gotpointercapture:box pointermove:box mousemove:box pointerup:box \
             mouseup:box lostpointercapture:box click:box"
        )
    );
    assert_eq!(
        page.evaluate("[box.hasPointerCapture(1), getComputedStyle(box).color]"),
        json!([false, "rgb(0, 0, 0)"])
    );

    page.mouse_at("mousePressed", &inside, 1);
    page.mouse_at("mouseMoved", &inside, 1);
    page.evaluate("log.length = 0; box.remove()");
    page.mouse_at("mouseMoved", &inside, 1);
    assert_eq!(
        page.evaluate("log[0]"),
        json!("lostpointercapture:#document")
    );
    page.mouse_at("mouseReleased", &inside, 1);

    page.evaluate(
        "const host = document.body.appendChild(document.createElement('p')); \
         host.attachShadow({mode: 'open'}).innerHTML = '<div id=inner>x</div>'; \
         globalThis.inner = host.shadowRoot.getElementById('inner'); \
         inner.addEventListener('pointerdown', event => inner.setPointerCapture(event.pointerId)); \
         inner.addEventListener('lostpointercapture', () => log.push('lost:inner')); \
         log.length = 0; 0",
    );
    let shadowed = page.evaluate(
        "(() => { const r = inner.getBoundingClientRect(); return [r.x + 10, r.y + 10]; })()",
    );
    page.mouse_at("mousePressed", &shadowed, 1);
    page.mouse_at("mouseReleased", &shadowed, 1);
    assert_eq!(page.evaluate("log.includes('lost:inner')"), json!(true));
}

// https://w3c.github.io/pointerevents/#chorded-button-interactions
#[test]
fn a_second_button_moves_the_pointer_and_its_release_is_an_auxclick() {
    let mut page = Page::open(
        "tinybrowser-chorded-buttons",
        b"<!doctype html><div id=box style='width:100px;height:100px'></div>\
          <script>\
          globalThis.log = [];\
          for (const type of ['pointerdown', 'pointermove', 'pointerup', 'click', 'auxclick'])\
            box.addEventListener(type, event => log.push(type + ':' + event.button));\
          </script>",
    );
    for (kind, button) in [
        ("mousePressed", "left"),
        ("mousePressed", "right"),
        ("mouseReleased", "right"),
        ("mouseReleased", "left"),
    ] {
        page.input(
            "Input.dispatchMouseEvent",
            &json!({"type": kind, "x": 50, "y": 50, "button": button, "clickCount": 1}),
        );
    }
    assert_eq!(
        page.evaluate("log.filter(entry => entry !== 'pointermove:-1').join(' ')"),
        json!("pointerdown:0 pointermove:2 pointermove:2 auxclick:2 pointerup:0 click:0")
    );
}
