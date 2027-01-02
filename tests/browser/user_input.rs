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

// https://html.spec.whatwg.org/multipage/input.html#common-input-element-events
const COMMIT: &[u8] = b"<!doctype html>\
    <form id=form><input id=a><input id=b value=old><textarea id=c></textarea>\
    <button id=submit>x</button></form>\
    <script>\
    globalThis.log = [];\
    for (const type of ['input', 'change', 'blur']) {\
      for (const id of ['a', 'b', 'c']) {\
        document.getElementById(id).addEventListener(type, () => log.push(`${type}:${id}`));\
      }\
    }\
    document.getElementById('form').addEventListener('submit', event => {\
      event.preventDefault(); log.push('submit');\
    });\
    </script>";

#[test]
fn a_text_field_fires_change_when_the_user_commits_an_edit() {
    let mut page = Page::open("tinybrowser-change-commit", COMMIT);
    let take = "log.splice(0).join(' ')";

    page.click("#a");
    page.input("Input.insertText", &json!({"text": "x"}));
    page.click("#b");
    assert_eq!(page.evaluate(take), json!("input:a change:a blur:a"));
    assert_eq!(page.press("b", "Backspace"), json!("input:b"));
    for kind in ["keyDown", "keyUp"] {
        page.input(
            "Input.dispatchKeyEvent",
            &json!({"type": kind, "key": "Tab"}),
        );
    }
    assert_eq!(page.evaluate(take), json!("input:b change:b blur:b"));

    page.input("Input.insertText", &json!({"text": "z"}));
    page.evaluate("document.getElementById('c').blur(); 0");
    assert_eq!(page.evaluate(take), json!("input:c change:c blur:c"));

    assert_eq!(page.press("a", "Enter"), json!("submit"));
    page.input("Input.insertText", &json!({"text": "q"}));
    assert_eq!(page.press("a", "Enter"), json!("change:a submit"));
    page.evaluate("log = []; 0");
    page.input("Input.insertText", &json!({"text": "r"}));
    for kind in ["keyDown", "keyUp"] {
        page.input(
            "Input.dispatchKeyEvent",
            &json!({"type": kind, "key": "Enter"}),
        );
    }
    assert_eq!(page.evaluate(take), json!("input:a change:a submit"));
    page.evaluate("document.activeElement.blur(); 0");
    assert_eq!(page.evaluate(take), json!("blur:a"));

    page.evaluate("const a = document.getElementById('a'); a.focus(); a.value = 'script'; 0");
    page.evaluate("document.activeElement.blur(); 0");
    assert_eq!(page.evaluate(take), json!("blur:a"));

    page.evaluate("const f = document.getElementById('a'); f.focus(); log = []; 0");
    page.input("Input.insertText", &json!({"text": "!"}));
    page.evaluate("document.activeElement.value = 'script'; document.activeElement.blur(); 0");
    assert_eq!(page.evaluate(take), json!("input:a blur:a"));

    page.evaluate("const g = document.getElementById('a'); g.focus(); log = []; 0");
    page.input("Input.insertText", &json!({"text": "!"}));
    page.evaluate("document.activeElement.value = 'other'; document.activeElement.blur(); 0");
    assert_eq!(page.evaluate(take), json!("input:a change:a blur:a"));
}

// https://html.spec.whatwg.org/multipage/form-elements.html#send-select-update-notifications
const SELECT: &[u8] = b"<!doctype html>\
    <form id=form><select id=menu><option>apple</option><option disabled>avocado</option>\
    <optgroup label=g disabled><option>apricot</option></optgroup>\
    <option>banana</option><option hidden>blueberry</option><option>cherry</option>\
    <option>apex</option></select></form>\
    <select id=list multiple size=3><option>a</option><option>b</option>\
    <option disabled>x</option><option>c</option><option>d</option></select>\
    <script>\
    globalThis.log = [];\
    for (const select of document.querySelectorAll('select')) {\
      for (const type of ['input', 'change']) {\
        select.addEventListener(type, () => log.push(\
          `${type}:${Array.from(select.selectedOptions, o => o.value).join(',')}`));\
      }\
    }\
    document.getElementById('form').addEventListener('submit', event => {\
      event.preventDefault(); log.push('submit');\
    });\
    </script>";

#[test]
fn a_focused_select_changes_its_selection_from_the_keyboard() {
    const CONTROL: u32 = 2;
    const SHIFT: u32 = 8;
    let mut page = Page::open("tinybrowser-select-keys", SELECT);
    let both = |value: &str| json!(format!("input:{value} change:{value}"));
    for (key, value) in [
        ("ArrowDown", "banana"),
        ("ArrowDown", "cherry"),
        ("ArrowUp", "banana"),
        ("ArrowRight", "cherry"),
        ("ArrowLeft", "banana"),
        ("End", "apex"),
        ("Home", "apple"),
        ("PageDown", "banana"),
        ("PageUp", "apple"),
        ("c", "cherry"),
    ] {
        assert_eq!(page.press("menu", key), both(value), "{key}");
    }
    assert_eq!(page.press("menu", "ArrowUp"), both("banana"));
    assert_eq!(page.press("menu", "Enter"), json!("submit"));
    page.press("menu", "Home");
    assert_eq!(
        page.press("menu", "ArrowUp"),
        json!(""),
        "at the first option"
    );

    page.evaluate("document.getElementById('list').focus(); 0");
    let mut key = |name: &str, modifiers: u32| {
        page.evaluate("globalThis.log = []; 0");
        for kind in ["keyDown", "keyUp"] {
            page.input(
                "Input.dispatchKeyEvent",
                &json!({"type": kind, "key": name, "modifiers": modifiers}),
            );
        }
        page.evaluate("log.join(' ')")
    };
    assert_eq!(key("ArrowDown", 0), both("a"));
    assert_eq!(key("ArrowDown", SHIFT), both("a,b"));
    assert_eq!(key("ArrowDown", SHIFT), both("a,b,c"));
    assert_eq!(key("ArrowUp", SHIFT), both("a,b"));
    assert_eq!(key("End", 0), both("d"));
    assert_eq!(key("ArrowUp", CONTROL), json!(""));
    assert_eq!(key(" ", CONTROL), both("c,d"));
    assert_eq!(key("Home", 0), both("a"));
}

// https://html.spec.whatwg.org/multipage/input.html#range-state-(type=range)
const STEPPING: &[u8] = b"<!doctype html><style>\
    input[type=range] { display: block; width: 200px; height: 20px; padding: 0; border: 0; margin: 0 }\
    </style>\
    <input id=number type=number min=1 max=9 step=3>\
    <input id=range type=range>\
    <input id=rtl type=range dir=rtl>\
    <input id=vertical type=range style='writing-mode: vertical-lr; width: 20px; height: 200px'>\
    <input id=fraction type=range min=0 max=1 step=0.1 value=0.2>\
    <script>\
    globalThis.log = [];\
    for (const input of document.querySelectorAll('input')) {\
      for (const type of ['input', 'change']) {\
        input.addEventListener(type, () => log.push(`${type}:${input.value}`));\
      }\
    }\
    </script>";

#[test]
fn number_and_range_inputs_step_by_keyboard_and_drag() {
    let mut page = Page::open("tinybrowser-stepping", STEPPING);
    let both = |value: &str| json!(format!("input:{value} change:{value}"));
    for (id, key, expected) in [
        ("number", "ArrowUp", both("1")),
        ("number", "ArrowUp", both("4")),
        ("number", "ArrowDown", both("1")),
        ("number", "ArrowDown", json!("")),
        ("range", "ArrowUp", both("51")),
        ("range", "ArrowDown", both("50")),
        ("range", "ArrowRight", both("51")),
        ("range", "ArrowLeft", both("50")),
        ("range", "PageUp", both("60")),
        ("range", "PageDown", both("50")),
        ("range", "End", both("100")),
        ("range", "End", json!("")),
        ("range", "Home", both("0")),
        ("rtl", "ArrowLeft", both("51")),
        ("rtl", "ArrowRight", both("50")),
        ("vertical", "ArrowDown", both("51")),
        ("vertical", "ArrowUp", both("50")),
        ("fraction", "ArrowUp", both("0.3")),
    ] {
        assert_eq!(page.press(id, key), expected, "{key} on #{id}");
    }

    for (id, start, end) in [("range", "23", "77"), ("rtl", "77", "23")] {
        page.evaluate("log = []; 0");
        let element = format!("document.getElementById('{id}')");
        let center = page.center(&element);
        let at = |offset: f64| json!([center[0].as_f64().expect("x") + offset, center[1]]);
        page.mouse_at("mousePressed", &at(-50.0), 1);
        assert_eq!(
            page.evaluate("log.splice(0).join(' ')"),
            json!(format!("input:{start}"))
        );
        page.mouse_at("mouseMoved", &at(50.0), 1);
        page.mouse_at("mouseMoved", &at(50.0), 1);
        assert_eq!(
            page.evaluate("log.splice(0).join(' ')"),
            json!(format!("input:{end}"))
        );
        page.mouse_at("mouseReleased", &at(50.0), 1);
        assert_eq!(
            page.evaluate("log.splice(0).join(' ')"),
            json!(format!("change:{end}"))
        );
    }
}

// https://html.spec.whatwg.org/multipage/form-control-infrastructure.html#attr-fe-maxlength
const MAXLENGTH: &[u8] = b"<!doctype html>\
    <input id=short maxlength=2><textarea id=area maxlength=3></textarea>\
    <input id=long maxlength=2 value=abcd><input id=number type=number maxlength=1>\
    <script>\
    globalThis.log = [];\
    for (const id of ['short', 'area', 'long']) {\
      document.getElementById(id).addEventListener('input', event => log.push(`input:${event.data}`));\
    }\
    </script>";

#[test]
fn typed_and_inserted_text_stops_at_maxlength() {
    let mut page = Page::open("tinybrowser-maxlength", MAXLENGTH);
    let mut insert = |id: &str, text: &str| {
        page.evaluate(&format!(
            "document.getElementById('{id}').focus(); globalThis.log = []; 0"
        ));
        page.input("Input.insertText", &json!({"text": text}));
        page.evaluate(&format!(
            "[document.getElementById('{id}').value, log.join(' ')]"
        ))
    };
    assert_eq!(insert("short", "a"), json!(["a", "input:a"]));
    assert_eq!(insert("short", "\u{1f600}"), json!(["a", ""]));
    assert_eq!(insert("short", "bcd"), json!(["ab", "input:b"]));
    assert_eq!(insert("short", "e"), json!(["ab", ""]));
    assert_eq!(insert("area", "a\r\nbc"), json!(["a\nb", "input:a\nb"]));
    assert_eq!(insert("long", "e"), json!(["abcd", ""]));
    assert_eq!(insert("number", "12"), json!(["12", ""]));
    page.evaluate("const s = document.getElementById('short'); s.focus(); s.select(); 0");
    page.input("Input.insertText", &json!({"text": "xyz"}));
    assert_eq!(
        page.evaluate("document.getElementById('short').value"),
        json!("xy")
    );
}

// https://unicode.org/reports/tr29/#Grapheme_Cluster_Boundaries
const GRAPHEMES: &[u8] = b"<!doctype html>\
    <input id=input><textarea id=area></textarea><div id=editable contenteditable></div>\
    <script>\
    globalThis.family = '\\u{1F468}\\u200D\\u{1F469}\\u200D\\u{1F467}';\
    globalThis.fill = (id, value, caret) => {\
      const field = document.getElementById(id);\
      field.value = value;\
      field.focus();\
      field.setSelectionRange(caret ?? value.length, caret ?? value.length);\
    };\
    </script>";

#[test]
fn deletion_and_arrows_move_by_whole_characters() {
    const SHIFT: u32 = 8;
    let mut page = Page::open("tinybrowser-graphemes", GRAPHEMES);
    let press = |page: &mut Page, key: &str, modifiers: u32| {
        for kind in ["keyDown", "keyUp"] {
            page.input(
                "Input.dispatchKeyEvent",
                &json!({"type": kind, "key": key, "modifiers": modifiers}),
            );
        }
    };
    for (value, remaining) in [
        ("a\\u{1F600}", "a"),
        ("a' + family + '", "a"),
        ("ae\\u0301", "ae"),
        ("a\\u{1F1E7}\\u{1F1F7}", "a"),
        ("a\\u{1F44D}\\u{1F3FD}", "a"),
        ("a\\u2764\\uFE0F", "a"),
        ("a1\\uFE0F\\u20E3", "a"),
        ("a\\u{1F3F4}\\u{E0067}\\u{E0062}\\u{E007F}", "a"),
        ("a\\u0915\\u094D", "a\\u0915"),
        ("a\\n", "a"),
    ] {
        page.evaluate(&format!("fill('area', '{value}'); 0"));
        press(&mut page, "Backspace", 0);
        assert_eq!(
            page.evaluate(&format!(
                "area.value === '{remaining}' || JSON.stringify(area.value)"
            )),
            json!(true),
            "Backspace after {value}"
        );
    }

    page.evaluate("fill('input', 'e\\u0301' + family + 'z', 0); 0");
    press(&mut page, "Delete", 0);
    assert_eq!(page.evaluate("input.value === family + 'z'"), json!(true));
    press(&mut page, "Delete", 0);
    assert_eq!(page.evaluate("input.value"), json!("z"));

    let selection = "[input.selectionStart, input.selectionEnd, input.selectionDirection]";
    page.evaluate("fill('input', 'a' + family + 'e\\u0301b', 0); 0");
    for (key, modifiers, start, end) in [
        ("ArrowRight", 0, 1, 1),
        ("ArrowRight", 0, 9, 9),
        ("ArrowRight", 0, 11, 11),
        ("ArrowLeft", 0, 9, 9),
        ("ArrowLeft", SHIFT, 1, 9),
        ("ArrowLeft", SHIFT, 0, 9),
        ("ArrowRight", SHIFT, 1, 9),
        ("ArrowRight", SHIFT, 9, 9),
        ("ArrowRight", SHIFT, 9, 11),
        ("ArrowLeft", 0, 9, 9),
    ] {
        press(&mut page, key, modifiers);
        let state = page.evaluate(selection);
        assert_eq!(
            json!([state[0], state[1]]),
            json!([start, end]),
            "{key} {modifiers}"
        );
    }

    page.evaluate(
        "editable.innerHTML = 'a' + family + 'e<b>\\u0301</b>\\u{1F600}'; editable.focus(); \
         getSelection().collapse(editable.firstChild, 0); 0",
    );
    let text = "editable.textContent";
    let selected = "getSelection().toString()";
    press(&mut page, "ArrowRight", 0);
    press(&mut page, "ArrowRight", SHIFT);
    assert_eq!(
        page.evaluate(&format!("{selected} === family")),
        json!(true)
    );
    press(&mut page, "ArrowRight", 0);
    press(&mut page, "ArrowRight", SHIFT);
    assert_eq!(page.evaluate(selected), json!("e\u{301}"));
    press(&mut page, "ArrowRight", 0);
    press(&mut page, "ArrowRight", 0);
    press(&mut page, "ArrowLeft", SHIFT);
    assert_eq!(page.evaluate(selected), json!("\u{1F600}"));

    page.evaluate("getSelection().collapse(editable.firstChild, 9); 0");
    press(&mut page, "Backspace", 0);
    assert_eq!(page.evaluate(text), json!("ae\u{301}\u{1F600}"));
    page.evaluate("getSelection().collapse(editable.lastChild, 0); 0");
    press(&mut page, "Delete", 0);
    assert_eq!(page.evaluate(text), json!("ae\u{301}"));
}

const SHADOW_KEYS: &[u8] = b"<!doctype html>\
    <input id=first><div id=host></div><div id=delegating></div><div id=skipped tabindex=-1></div><input id=last>\
    <script>\
    const host = document.getElementById('host');\
    host.innerHTML = '<input id=slotted slot=in><input id=unslotted slot=none>';\
    const root = host.attachShadow({mode: 'open'});\
    root.innerHTML = '<input id=a><slot name=in tabindex=0></slot><div id=nested></div><input id=b><input id=early tabindex=1>';\
    root.getElementById('nested').attachShadow({mode: 'closed'}).innerHTML = '<input id=inner>';\
    document.getElementById('delegating').attachShadow({mode: 'open', delegatesFocus: true}).innerHTML = '<input id=delegate>';\
    document.getElementById('skipped').attachShadow({mode: 'open'}).innerHTML = '<input id=negative>';\
    globalThis.log = [];\
    for (const type of ['keydown', 'keypress', 'beforeinput', 'input', 'keyup'])\
      document.addEventListener(type, event => log.push(`${type}:${event.target.id}:${event.composed}`));\
    const deepest = () => {\
      let element = document.activeElement;\
      while (element.shadowRoot?.activeElement) element = element.shadowRoot.activeElement;\
      return element.id || element.localName;\
    };\
    </script>";

// https://html.spec.whatwg.org/multipage/interaction.html#sequential-focus-navigation-order
// https://w3c.github.io/uievents/#events-keyboard-event-order
#[test]
fn keys_cross_shadow_boundaries_and_tab_walks_the_flat_tree() {
    let mut page = Page::open("tinybrowser-shadow-keys", SHADOW_KEYS);
    let tab = |page: &mut Page, modifiers: u32| {
        for kind in ["keyDown", "keyUp"] {
            page.input(
                "Input.dispatchKeyEvent",
                &json!({"type": kind, "key": "Tab", "modifiers": modifiers}),
            );
        }
        page.evaluate("deepest()")
    };
    let order = [
        "first", "early", "a", "slotted", "nested", "b", "delegate", "last",
    ];
    for expected in order {
        assert_eq!(tab(&mut page, 0), json!(expected));
    }
    for expected in order.iter().rev().skip(1) {
        assert_eq!(tab(&mut page, 8), json!(expected));
    }
    page.evaluate("skipped.shadowRoot.getElementById('negative').focus(); 0");
    assert_eq!(tab(&mut page, 0), json!("last"));
    page.evaluate("host.shadowRoot.getElementById('a').focus(); log.length = 0; 0");
    for kind in ["keyDown", "keyUp"] {
        page.input("Input.dispatchKeyEvent", &json!({"type": kind, "key": "x"}));
    }
    assert_eq!(
        page.evaluate("log.join(' ')"),
        json!(
            "keydown:host:true keypress:host:true beforeinput:host:true input:host:true keyup:host:true"
        )
    );
}

const EDITING_HOSTS: &[u8] = b"<!doctype html>\
    <input id=first><div id=plain contenteditable>abc</div>\
    <div id=nested contenteditable>\n  <p><b>def</b></p></div>\
    <div id=empty contenteditable></div>";

// https://html.spec.whatwg.org/multipage/interaction.html#dom-focus
#[test]
fn focusing_an_editing_host_without_the_pointer_puts_the_caret_at_its_start() {
    let mut page = Page::open("tinybrowser-editing-host-caret", EDITING_HOSTS);
    let press = |page: &mut Page, key: &str| {
        for kind in ["keyDown", "keyUp"] {
            page.input("Input.dispatchKeyEvent", &json!({"type": kind, "key": key}));
        }
    };
    page.evaluate("first.focus(); 0");
    for typed in ["x", "y", "z"] {
        press(&mut page, "Tab");
        press(&mut page, typed);
    }
    assert_eq!(
        page.evaluate(
            "[plain.textContent, nested.querySelector('b').textContent, empty.textContent]"
        ),
        json!(["xabc", "ydef", "z"])
    );
    page.evaluate("plain.focus(); 0");
    press(&mut page, "w");
    assert_eq!(page.evaluate("plain.textContent"), json!("wxabc"));
    page.evaluate("getSelection().collapse(plain.lastChild, 2); first.focus(); plain.focus(); 0");
    press(&mut page, "v");
    assert_eq!(page.evaluate("plain.textContent"), json!("wxabvc"));
}

// https://w3c.github.io/uievents/#event-type-focus
#[test]
fn a_focus_listener_already_sees_the_caret_in_the_editing_host() {
    let mut page = Page::open("tinybrowser-editing-host-focus-event", EDITING_HOSTS);
    assert_eq!(
        page.evaluate(
            "(() => {
              const seen = [];
              for (const type of ['focus', 'focusin']) {
                plain.addEventListener(type, () => seen.push(getSelection().anchorNode === plain.firstChild));
              }
              plain.focus();
              return seen;
            })()"
        ),
        json!([true, true])
    );
}

// https://w3c.github.io/selection-api/#user-interactions
#[test]
fn a_frame_takes_the_selection_and_capture_of_its_own_pointer_input() {
    let mut page = Page::open(
        "tinybrowser-frame-selection",
        b"<!doctype html><style>body { margin: 0 } iframe { border: 0; width: 300px; height: 100px }</style>\
          <iframe srcdoc=\"<style>body { margin: 0; font: 20px/30px monospace }</style><p style='margin:0'>framed</p>\
          <script>document.addEventListener('pointerdown', e => e.target.setPointerCapture(e.pointerId));\
          globalThis.log = []; document.addEventListener('pointermove', e => log.push(e.target.localName));</script>\"></iframe>",
    );
    let word = json!([20, 15]);
    multi_click(&mut page, &word, 2);
    assert_eq!(
        page.evaluate("String(frames[0].getSelection())"),
        json!("framed")
    );
    page.mouse_at("mousePressed", &word, 1);
    page.mouse_at("mouseMoved", &json!([20, 300]), 1);
    page.mouse_at("mouseReleased", &json!([20, 300]), 1);
    assert_eq!(page.evaluate("frames[0].log.at(-1)"), json!("p"));
}

const CHECKPOINTS: &[u8] = b"<!doctype html><button id=button>b</button><button id=other>o</button><script>\
    globalThis.log = [];\
    const note = name => { log.push(name); Promise.resolve().then(() => log.push(`${name}:job`)); };\
    for (const type of ['mousedown', 'focus', 'mouseup'])\
      button.addEventListener(type, () => note(type));\
    button.onclick = () => note('click-handler');\
    button.addEventListener('click', () => {\
      note('click-listener');\
      other.click();\
      button.dispatchEvent(new Event('custom'));\
      log.push('nested-returned');\
    });\
    button.addEventListener('custom', () => note('custom'));\
    other.addEventListener('click', () => note('other'));\
    button.addEventListener('keydown', () => note('keydown'));\
    button.addEventListener('keypress', () => note('keypress'));\
    </script>";

// https://html.spec.whatwg.org/multipage/webappapis.html#clean-up-after-running-script
#[test]
fn a_listener_of_user_input_runs_its_microtasks_before_the_next_one_is_called() {
    let mut page = Page::open("tinybrowser-input-checkpoints", CHECKPOINTS);
    page.mouse("mousePressed", "#button");
    page.mouse("mouseReleased", "#button");
    assert_eq!(
        page.evaluate("log.splice(0).join(' ')"),
        json!(
            "mousedown mousedown:job focus focus:job mouseup mouseup:job \
             click-handler click-handler:job \
             click-listener other custom nested-returned click-listener:job other:job custom:job"
        )
    );
    page.evaluate("button.focus()");
    page.evaluate("log.length = 0");
    page.input(
        "Input.dispatchKeyEvent",
        &json!({"type": "keyDown", "key": "a", "text": "a"}),
    );
    assert_eq!(
        page.evaluate("log.splice(0).join(' ')"),
        json!("keydown keydown:job keypress keypress:job")
    );
    assert_eq!(
        page.evaluate("button.click(); log.join(' ')"),
        json!("click-handler click-listener other custom nested-returned")
    );
}

const CLICK_FOCUS: &[u8] = b"<!doctype html><input id=start><button id=button>b</button>\
    <input id=box type=checkbox><div id=item tabindex=0>item</div>\
    <label id=label for=named>label</label><input id=named>";

// https://html.spec.whatwg.org/multipage/interaction.html#dom-click
#[test]
fn a_script_click_leaves_the_focus_where_it_is() {
    let mut page = Page::open("tinybrowser-script-click-focus", CLICK_FOCUS);
    page.evaluate("start.focus()");
    for id in ["button", "box", "item", "named"] {
        assert_eq!(
            page.evaluate(&format!("{id}.click(); document.activeElement.id")),
            json!("start"),
            "#{id}"
        );
    }
    assert_eq!(page.evaluate("box.checked"), json!(true));
    assert_eq!(
        page.evaluate("label.click(); document.activeElement.id"),
        json!("named")
    );
    for (selector, focused) in [("#button", "button"), ("#label", "named")] {
        page.evaluate("start.focus()");
        page.click(selector);
        assert_eq!(page.evaluate("document.activeElement.id"), json!(focused));
    }
}

// https://html.spec.whatwg.org/multipage/interaction.html#focusable-area
#[test]
fn a_display_contents_element_takes_focus_and_one_under_display_none_does_not() {
    let mut page = Page::open(
        "tinybrowser-contents-focus",
        b"<!doctype html><div id=shown tabindex=0 style='display: contents'>shown</div>\
          <div style='display: none'><div id=hidden tabindex=0 style='display: contents'></div></div>",
    );
    assert_eq!(
        page.evaluate("shown.focus(); hidden.focus(); document.activeElement.id"),
        json!("shown")
    );
}

// https://html.spec.whatwg.org/multipage/interaction.html#dom-window-focus
#[test]
fn focusing_the_window_of_a_removed_frame_leaves_focus_where_it_is() {
    let mut page = Page::open(
        "tinybrowser-removed-frame-focus",
        b"<!doctype html><input id=field>",
    );
    assert_eq!(
        page.evaluate(
            "field.focus(); const frame = document.body.appendChild(document.createElement('iframe'));\
             const removed = frame.contentWindow; frame.remove(); removed.focus(); document.activeElement.id"
        ),
        json!("field")
    );
}

// https://w3c.github.io/input-events/#interface-InputEvent-Attributes
#[test]
fn a_step_and_enter_in_a_field_fire_beforeinput() {
    const FIELDS: &[u8] = b"<!doctype html><input id=number type=number value=5 max=6>\
        <form><input id=text value=a><button>go</button></form><input id=fixed value=a readonly>\
        <script>globalThis.log = [];\
        for (const node of document.querySelectorAll('input, form')) {\
          for (const type of ['beforeinput', 'input', 'change', 'submit']) {\
            node.addEventListener(type, event => {\
              if (event.target !== node) return;\
              log.push([type, event.inputType, event.data].filter(part => part !== undefined).join(':'));\
              if (type === 'submit' || type === globalThis.cancel) event.preventDefault();\
            });\
          }\
        }</script>";
    let mut page = Page::open("tinybrowser-beforeinput", FIELDS);
    let step = |value: u32| {
        json!(format!(
            "beforeinput:insertReplacementText:{value} input:insertReplacementText:{value} change"
        ))
    };
    assert_eq!(page.press("number", "ArrowUp"), step(6));
    assert_eq!(page.press("number", "ArrowUp"), json!(""));
    page.evaluate("globalThis.cancel = 'beforeinput'");
    assert_eq!(
        page.press("number", "ArrowDown"),
        json!("beforeinput:insertReplacementText:5")
    );
    assert_eq!(
        page.evaluate("document.getElementById('number').value"),
        json!("6")
    );
    page.evaluate("globalThis.cancel = null");
    assert_eq!(
        page.press("number", "Enter"),
        json!("beforeinput:insertLineBreak:")
    );
    assert_eq!(page.press("fixed", "Enter"), json!(""));
    page.evaluate(
        "const text = document.getElementById('text'); text.focus(); text.setSelectionRange(1, 1)",
    );
    page.input("Input.insertText", &json!({"text": "b"}));
    page.evaluate("log = []; globalThis.cancel = 'beforeinput'");
    assert_eq!(
        page.press("text", "Enter"),
        json!("beforeinput:insertLineBreak: change submit")
    );
}

const WHEEL: &[u8] = b"<!doctype html><style>\
    html, #box { scroll-behavior: smooth }\
    body { margin: 0; height: 9000px }\
    div { height: 200px }\
    p { margin: 0; height: 3000px }\
    </style>\
    <div id=box style='overflow: auto'><p></p></div>\
    <div id=hidden style='overflow: hidden'><p></p></div>\
    <script>document.getElementById('box').scrollBy = () => { throw new Error('page code ran'); };</script>";

// https://drafts.csswg.org/css-overflow-3/#smooth-scrolling
// https://drafts.csswg.org/css-overflow-3/#valdef-overflow-hidden
#[test]
fn the_wheel_scrolls_at_once_and_only_what_a_user_can_scroll() {
    let mut page = Page::open("tinybrowser-wheel", WHEEL);
    let mut wheel = |y: u32| {
        for _ in 0..4 {
            page.input(
                "Input.dispatchMouseEvent",
                &json!({"type": "mouseWheel", "x": 50, "y": y, "deltaX": 0, "deltaY": 10}),
            );
        }
        page.evaluate("[document.getElementById('box').scrollTop, document.getElementById('hidden').scrollTop, scrollY]")
    };
    assert_eq!(wheel(100), json!([40, 0, 0]));
    assert_eq!(wheel(300), json!([40, 0, 40]));
}

const PEN: &[u8] = b"<!doctype html><body style='height: 500px'><script>\
    globalThis.log = [];\
    for (const type of ['pointermove', 'pointerdown', 'pointerup']) addEventListener(type, event => log.push([\
        event.pointerType, event.tiltX, event.tiltY, event.twist, event.pressure, event.tangentialPressure,\
        event.altitudeAngle.toFixed(3), event.azimuthAngle.toFixed(3),\
    ]));\
    </script>";

// https://chromedevtools.github.io/devtools-protocol/tot/Input/#method-dispatchMouseEvent
// https://w3c.github.io/pointerevents/#converting-between-tiltx-tilty-and-altitudeangle-azimuthangle
#[test]
fn a_pen_reports_its_tilt_twist_and_pressure() {
    let mut page = Page::open("tinybrowser-pen", PEN);
    for (kind, button) in [
        ("mouseMoved", "none"),
        ("mousePressed", "left"),
        ("mouseReleased", "left"),
    ] {
        page.input(
            "Input.dispatchMouseEvent",
            &json!({
                "type": kind, "x": 50, "y": 50, "button": button, "clickCount": 1, "pointerType": "pen",
                "tiltX": 30, "tiltY": -20, "twist": 45, "force": 0.75, "tangentialPressure": 0.25,
            }),
        );
    }
    let sample = |pressure: Value| json!(["pen", 30, -20, 45, pressure, 0.25, "0.972", "5.721"]);
    assert_eq!(
        page.evaluate("log"),
        json!([
            sample(Value::from(0)),
            sample(Value::from(0.75)),
            sample(Value::from(0))
        ])
    );
}

// https://chromedevtools.github.io/devtools-protocol/tot/Runtime/#method-evaluate
#[test]
fn a_script_run_as_a_user_gesture_has_user_activation() {
    let mut page = Page::open("tinybrowser-user-gesture", b"<!doctype html>");
    let active = "navigator.userActivation.isActive";
    assert_eq!(page.evaluate(active), json!(false));
    let reply = page.call(
        "Runtime.evaluate",
        &json!({"expression": active, "userGesture": true, "returnByValue": true}),
    );
    assert_eq!(reply["result"]["value"], json!(true), "{reply}");
}
