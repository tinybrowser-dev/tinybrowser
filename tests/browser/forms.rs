use serde_json::{Value, json};

use crate::fixture::{Page, Screenshot, TestServer, evaluate, ok, open_page, server};

const PAGE: &[u8] = b"<!doctype html><meta charset=utf-8><body></body>";

// https://html.spec.whatwg.org/multipage/input.html#the-value-attribute
// https://html.spec.whatwg.org/multipage/input.html#the-input-element
const SANITIZE_FRAGMENT: &str = r#"(() => {
  const host = document.createElement('div');
  host.innerHTML = '<input id=n type=number value=abc>' +
    '<input id=r type=range>' +
    '<input id=c type=color>' +
    '<input id=d type=date value=nope>' +
    '<input id=t type=text value="a\nb">';
  document.body.append(host);
  const template = document.createElement('template');
  template.innerHTML = '<input id=tn type=number value=abc>';
  const xml = new DOMParser().parseFromString(
    '<root><input xmlns="http://www.w3.org/1999/xhtml" type="number" value="abc"/></root>',
    'application/xml',
  );
  return [
    host.querySelector('#n').value,
    host.querySelector('#r').value,
    host.querySelector('#c').value,
    host.querySelector('#d').value,
    host.querySelector('#t').value,
    template.content.querySelector('#tn').value,
    xml.querySelector('input').value,
  ];
})()"#;

// https://html.spec.whatwg.org/multipage/form-elements.html#the-option-element
const SELECT_EARLIER_OPTION: &str = "(() => {
  const select = document.createElement('select');
  select.innerHTML = '<option id=a>A</option><option id=b selected>B</option>';
  document.body.append(select);
  const first = select.querySelector('#a');
  first.setAttribute('selected', '');
  return [select.selectedIndex, first.selected, select.querySelector('#b').selected];
})()";

// https://html.spec.whatwg.org/multipage/input.html#concept-input-checked-dirty
// https://html.spec.whatwg.org/multipage/form-control-infrastructure.html#concept-form-reset-control
const ACTIVATION_AND_RESET: &str = "(() => {
  const form = document.createElement('form');
  form.innerHTML = '<input id=c type=checkbox checked>';
  document.body.append(form);
  const checkbox = form.querySelector('#c');
  checkbox.click();
  const afterClick = checkbox.checked;
  checkbox.removeAttribute('checked');
  checkbox.setAttribute('checked', '');
  const afterAttribute = checkbox.checked;
  form.reset();
  return [afterClick, afterAttribute, checkbox.checked];
})()";

// https://html.spec.whatwg.org/multipage/input.html#concept-input-checked
const CHECKED_BEFORE_LAYOUT: &str = "(() => {
  const box = document.createElement('input');
  box.type = 'checkbox';
  box.checked = true;
  document.body.append(box);
  void box.offsetHeight;
  const afterLayout = box.checked;
  const matchesChecked = box.matches(':checked');
  box.setAttribute('checked', '');
  return [afterLayout, matchesChecked, box.checked, box.matches(':checked')];
})()";

// https://html.spec.whatwg.org/multipage/input.html#radio-button-group
const TWO_CHECKED_RADIOS: &str = "(() => {
  const form = document.createElement('form');
  form.innerHTML = '<input id=a type=radio name=r checked>' +
    '<input id=b type=radio name=r checked>';
  document.body.append(form);
  return [form.querySelector('#a').checked, form.querySelector('#b').checked];
})()";

// https://html.spec.whatwg.org/multipage/forms.html#concept-form-reset
// https://html.spec.whatwg.org/multipage/form-elements.html#the-output-element
const CANCELED_RESET: &str = "(() => {
  const form = document.createElement('form');
  form.innerHTML = '<output id=o>abc</output><output id=m><b>x</b></output>';
  document.body.append(form);
  const output = form.querySelector('#o');
  const markup = form.querySelector('#m');
  output.value = 'heya';
  const cancel = event => event.preventDefault();
  form.addEventListener('reset', cancel);
  form.reset();
  const canceled = [output.textContent, output.defaultValue];
  form.removeEventListener('reset', cancel);
  form.reset();
  return [
    canceled[0], canceled[1],
    output.textContent, output.defaultValue,
    markup.textContent, markup.childNodes.length, markup.firstChild.nodeType,
  ];
})()";

#[test]
fn control_state_follows_markup_insertion_and_activation() {
    let (listener, page) = server();
    TestServer::serve_on(listener, vec![("/", ok("text/html", PAGE))]);
    let (_fixture, mut client, session) =
        open_page("tinybrowser-forms", &format!("http://{page}/"));

    let values = evaluate(&mut client, &session, SANITIZE_FRAGMENT);
    assert_eq!(
        values,
        json!(["", "50", "#000000", "", "ab", "", ""]),
        "every parser path reflects the sanitized value"
    );

    let state = evaluate(&mut client, &session, SELECT_EARLIER_OPTION);
    assert_eq!(state, json!([0, true, false]));

    let state = evaluate(&mut client, &session, ACTIVATION_AND_RESET);
    assert_eq!(state, json!([false, false, true]));

    let state = evaluate(&mut client, &session, CANCELED_RESET);
    assert_eq!(
        state,
        json!(["heya", "abc", "abc", "abc", "x", 1, 3]),
        "a canceled reset keeps the output, and an uncanceled reset restores it"
    );

    let state = evaluate(&mut client, &session, CHECKED_BEFORE_LAYOUT);
    assert_eq!(state, json!([true, true, true, true]));

    let state = evaluate(&mut client, &session, TWO_CHECKED_RADIOS);
    assert_eq!(state, json!([false, true]));
}

// https://html.spec.whatwg.org/multipage/form-control-infrastructure.html#plan-to-navigate
#[test]
fn a_task_queued_before_a_submit_runs_before_the_navigation() {
    let server = TestServer::start(
        vec![
            ("/", ok("text/html", PAGE)),
            (
                "/posting",
                ok(
                    "text/html",
                    b"<!doctype html><script>onload = () => parent.postMessage('', '*');</script><body>",
                ),
            ),
            ("/submitted", ok("text/html", PAGE)),
            ("/after", ok("text/plain", b"after")),
        ],
        None,
    );
    let (_fixture, mut client, session) = open_page(
        "tinybrowser-form-task-order",
        &format!("http://{}/", server.address()),
    );
    assert_eq!(
        evaluate(
            &mut client,
            &session,
            "(async () => {
              for (let round = 0; round < 20; round++) {
                await new Promise(resolve => {
                  const frame = document.createElement('iframe');
                  frame.src = '/posting';
                  frame.onload = () => {
                    const page = frame.contentDocument;
                    const form = page.body.appendChild(page.createElement('form'));
                    form.action = '/submitted';
                    form.method = 'post';
                    form.submit();
                  };
                  onmessage = () => { frame.remove(); resolve(); };
                  document.body.append(frame);
                });
              }
              return (await fetch('/after')).text();
            })()",
        ),
        json!("after")
    );
    assert_eq!(server.history("/submitted"), Vec::<String>::new());
}

// https://html.spec.whatwg.org/multipage/form-control-infrastructure.html#interactively-validate-the-constraints
const REPORT: &[u8] = b"<!doctype html>\
    <form id=form><input id=hidden required style='display: none'><input id=first required>\
    <input id=second required><button id=submit>x</button></form>\
    <input id=lone required><x-field id=custom tabindex=0></x-field>\
    <script>\
    customElements.define('x-field', class extends HTMLElement {\
      static formAssociated = true;\
      constructor() {\
        super();\
        this.internals = this.attachInternals();\
        this.internals.setValidity({ customError: true }, 'bad');\
      }\
    });\
    </script>";

#[test]
fn interactive_validation_focuses_the_first_unhandled_invalid_control() {
    let mut page = Page::open("tinybrowser-report-validity", REPORT);
    let mut focused = |action: &str| {
        page.evaluate(&format!(
            "document.activeElement.blur(); {action}; document.activeElement.id"
        ))
    };
    assert_eq!(focused("form.requestSubmit()"), json!("first"));
    assert_eq!(focused("submit.focus(); submit.click()"), json!("first"));
    assert_eq!(focused("form.reportValidity()"), json!("first"));
    assert_eq!(focused("lone.reportValidity()"), json!("lone"));
    assert_eq!(
        focused("custom.internals.reportValidity()"),
        json!("custom")
    );
    assert_eq!(focused("form.checkValidity()"), json!(""));
    assert_eq!(focused("lone.checkValidity()"), json!(""));
    assert_eq!(
        focused("first.oninvalid = event => event.preventDefault(); form.requestSubmit()"),
        json!("second")
    );
    assert_eq!(
        focused("second.oninvalid = first.oninvalid; form.reportValidity()"),
        json!("")
    );
}

const PLACEHOLDERS: &[u8] = b"<!doctype html><style>\
    body { margin: 0 }\
    input, textarea { position: absolute; left: 0; width: 200px; border: 0; padding: 0;\
        font: 30px/40px sans-serif; background: #fff; caret-color: transparent; outline: 0 }\
    input { height: 40px }\
    textarea { height: 80px; resize: none }\
    #plain { top: 0 }\
    #faded { top: 100px }\
    #area { top: 200px }\
    #joined { top: 300px }\
    #split { top: 400px }\
    #grey { top: 500px }\
    ::placeholder { color: rgb(255, 0, 0) }\
    #faded::placeholder { opacity: 0.5; font-style: italic }\
    #grey::placeholder { color: revert }\
    </style>\
    <input id=plain placeholder=HHHH>\
    <input id=faded placeholder=HHHH>\
    <textarea id=area placeholder='HHHH&#13;&#10;HHHH'></textarea>\
    <input id=joined placeholder='HH&#13;&#10;HH'>\
    <input id=split placeholder=HHHH>\
    <input id=grey placeholder=HHHH>";

// https://html.spec.whatwg.org/multipage/input.html#the-placeholder-attribute
// https://drafts.csswg.org/css-pseudo-4/#placeholder-pseudo
#[test]
fn a_placeholder_paints_while_the_value_is_empty() {
    const RED: [u8; 4] = [255, 0, 0, 255];
    let has = |shot: &Screenshot, top: u32, height: u32, color: [u8; 4]| {
        shot.region(0, top, 200, height).contains(&color)
    };
    let mut page = Page::open("tinybrowser-placeholder", PLACEHOLDERS);
    let shot = page.screenshot();
    assert!(has(&shot, 0, 40, RED), "a shown placeholder");
    assert!(has(&shot, 100, 40, [255, 127, 127, 255]), "half opacity");
    assert!(!has(&shot, 100, 40, RED), "half opacity is not solid");
    assert!(has(&shot, 200, 40, RED), "the first line of a textarea");
    assert!(has(&shot, 240, 40, RED), "the second line of a textarea");
    assert_eq!(
        shot.region(0, 300, 200, 40),
        shot.region(0, 400, 200, 40),
        "an input drops newlines"
    );
    assert!(has(&shot, 500, 40, [117, 117, 117, 255]), "the UA grey");

    let color = |id: &str| {
        format!("getComputedStyle(document.getElementById('{id}'), '::placeholder').color")
    };
    assert_eq!(page.evaluate(&color("plain")), json!("rgb(255, 0, 0)"));
    assert_eq!(page.evaluate(&color("grey")), json!("rgb(117, 117, 117)"));

    let shown = "document.getElementById('plain').matches(':placeholder-shown')";
    page.evaluate("document.getElementById('plain').focus()");
    assert!(has(&page.screenshot(), 0, 40, RED), "shown while focused");
    assert_eq!(page.evaluate(shown), json!(true));

    page.input("Input.insertText", &json!({"text": "x"}));
    assert!(!has(&page.screenshot(), 0, 40, RED), "gone after typing");
    assert_eq!(page.evaluate(shown), json!(false));

    page.evaluate("document.getElementById('plain').value = ''");
    assert!(has(&page.screenshot(), 0, 40, RED), "back when cleared");
    assert_eq!(page.evaluate(shown), json!(true));

    page.evaluate("document.getElementById('plain').placeholder = ''");
    assert!(!has(&page.screenshot(), 0, 40, RED), "an empty attribute");
}

const TEXT_FIELD_SIZES: &[u8] = b"<!doctype html>\
    <input id=plain><input id=twenty size=20><input id=thirty size=30><input id=forty size=40>\
    <input id=zero size=0><input id=junk size=x><input id=unknown type=nonsense size=30>\
    <input id=number type=number size=40>\
    <textarea id=area></textarea><textarea id=twentycols cols=20 rows=2></textarea>\
    <textarea id=wide cols=40></textarea><textarea id=tall rows=6></textarea>\
    <button id=button>b</button><select id=select><option>o</option></select>";

// https://html.spec.whatwg.org/multipage/rendering.html#the-input-element-as-a-text-entry-widget
// https://html.spec.whatwg.org/multipage/rendering.html#the-textarea-element-2
#[test]
fn text_fields_are_sized_by_character_width_and_control_font() {
    let mut page = Page::open("tinybrowser-text-field-sizes", TEXT_FIELD_SIZES);
    let mut size = |id: &str, side: &str| {
        page.evaluate(&format!(
            "document.getElementById('{id}').getBoundingClientRect().{side}"
        ))
        .as_f64()
        .expect("a length")
    };

    let twenty = size("twenty", "width");
    assert!(twenty < 250.0, "20 characters of 13px text, got {twenty}");
    for id in ["plain", "junk", "number"] {
        assert!((size(id, "width") - twenty).abs() < 1.0, "{id}");
    }
    assert!((size("zero", "width") - twenty).abs() < 1.0);
    let ten = size("thirty", "width") - twenty;
    assert!(ten > 40.0, "size widens the field, got {ten}");
    assert!((size("forty", "width") - twenty - 2.0 * ten).abs() < 1.0);
    assert!((size("unknown", "width") - size("thirty", "width")).abs() < 1.0);

    let area = size("area", "width");
    assert!((size("twentycols", "width") - area).abs() < 1.0);
    assert!(size("wide", "width") - area > 100.0, "cols widens it");
    let height = size("area", "height");
    assert!((size("twentycols", "height") - height).abs() < 1.0);
    assert!(size("tall", "height") - height > 50.0, "rows heightens it");

    for id in ["plain", "area", "button", "select"] {
        let font = page.evaluate(&format!(
            "getComputedStyle(document.getElementById('{id}')).fontSize"
        ));
        assert_eq!(font, json!("13.3333px"), "{id}");
    }

    assert_eq!(
        page.evaluate("getComputedStyle(document.getElementById('area')).whiteSpace"),
        json!("pre-wrap")
    );

    page.evaluate("document.getElementById('plain').size = 30");
    let resized = page.evaluate("document.getElementById('plain').offsetWidth");
    let thirty = page.evaluate("document.getElementById('thirty').offsetWidth");
    assert_eq!(resized, thirty, "a new size relays out");
}

const CELL_PERCENTAGES: &[u8] = b"<!doctype html><style>\
    .bare { appearance: none; border: 0; margin: 0; padding: 0 }\
    .fill { width: 100%; height: 100%; vertical-align: top }\
    .table { display: table; width: 200px }\
    .cell { display: table-cell }</style>\
    <input class=bare id=alone>\
    <div class=table style='height: 0'><div class=cell><input class='bare fill' id=in-auto-row></div></div>\
    <div class=table style='height: 100px'><div class=cell><input class='bare fill' id=in-tall-table></div></div>\
    <div class=table><div class=cell style='height: 80px'><input class='bare fill' id=in-tall-cell></div></div>";

// https://drafts.csswg.org/css-tables-3/#row-layout
#[test]
fn a_percentage_height_in_a_cell_needs_a_specified_height() {
    let mut page = Page::open("tinybrowser-cell-percentages", CELL_PERCENTAGES);
    let mut height = |id: &str| {
        page.evaluate(&format!("document.getElementById('{id}').offsetHeight"))
            .as_f64()
            .expect("a length")
    };
    let alone = height("alone");
    assert_eq!(height("in-auto-row"), alone, "a row that did not grow");
    assert_eq!(height("in-tall-table"), 100.0, "a row that grew");
    assert_eq!(height("in-tall-cell"), 80.0, "a cell with a height");
}

const DROP_DOWN_WIDTHS: &[u8] =
    b"<!doctype html><div><select><option>Lorem ipsum</option></select></div>\
    <div style='padding-left: .25px'><select><option>Lorem ipsum</option></select></div>\
    <div style='padding-left: .5px'><select><option>Lorem ipsum</option></select></div>\
    <div style='padding-left: .75px'><select><option>Lorem ipsum</option></select></div>";

// https://html.spec.whatwg.org/multipage/rendering.html#the-select-element-2
#[test]
fn a_drop_down_box_is_as_wide_wherever_it_is_placed() {
    let mut page = Page::open("tinybrowser-drop-down-widths", DROP_DOWN_WIDTHS);
    let widths = page
        .evaluate("new Set([...document.querySelectorAll('select')].map(s => s.clientWidth)).size");
    assert_eq!(widths, json!(1));
}

const PERCENTAGE_CONTRIBUTIONS: &[u8] = b"<!doctype html><style>input { appearance: none; border: 0; margin: 0; padding: 0 }</style>\
    <div id=shrink style='width: min-content'><input style='width: calc(40px + 100%)'></div>\
    <div style='display: flex; flex-direction: column; height: 300px'><div style='flex: 0 0 200px'></div>\
        <input id=vertical style='writing-mode: vertical-lr; height: 100%'></div>";

// https://drafts.csswg.org/css-sizing-3/#min-content-zero
#[test]
fn a_percentage_sized_field_contributes_its_size_against_zero() {
    let mut page = Page::open(
        "tinybrowser-percentage-contributions",
        PERCENTAGE_CONTRIBUTIONS,
    );
    let shrink = page.evaluate("document.getElementById('shrink').offsetWidth");
    assert_eq!(shrink, json!(40));
    let vertical = page.evaluate("document.getElementById('vertical').offsetHeight");
    assert_eq!(vertical, json!(100));
}

const FIELD_OVERFLOW: &[u8] = b"<!doctype html><input id=field value=X style='font: 100px/1 monospace; height: 100px; padding: 10px'>";

// https://html.spec.whatwg.org/multipage/rendering.html#the-input-element-as-a-text-entry-widget
#[test]
fn a_single_line_field_does_not_scroll_in_the_block_axis() {
    let mut page = Page::open("tinybrowser-field-overflow", FIELD_OVERFLOW);
    let height = page.evaluate("document.getElementById('field').scrollHeight");
    assert_eq!(height, json!(120));
}

const RANGE_SIZES: &[u8] = b"<!doctype html><input type=range id=plain>\
    <input type=range id=none style='appearance: none'>\
    <input type=range id=authored style='width: 200px; height: 40px'>\
    <input type=range id=vertical style='writing-mode: vertical-lr'>\
    <div id=shrink style='width: min-content'><input type=range></div>\
    <div style='display: flex; flex-direction: column; width: 300px'><input type=range id=column></div>\
    <div style='display: grid; width: 300px'><input type=range id=grid></div>";

// https://html.spec.whatwg.org/multipage/rendering.html#the-input-element-as-a-range-control
#[test]
fn a_range_control_has_an_intrinsic_size() {
    let mut page = Page::open("tinybrowser-range-sizes", RANGE_SIZES);
    let sizes = page.evaluate(
        "['plain', 'none', 'authored', 'vertical', 'column', 'grid'].map(id => \
         document.getElementById(id).offsetWidth + 'x' + document.getElementById(id).offsetHeight)",
    );
    assert_eq!(
        sizes,
        json!(["129x16", "129x16", "200x40", "16x129", "296x16", "296x16"])
    );
    let shrink = page.evaluate("document.getElementById('shrink').offsetWidth");
    assert_eq!(shrink, json!(133), "the control and its margins");
}

const CONTROL_BASELINES: &[u8] = b"<!doctype html><style>body { font: 16px/20px sans-serif } div { margin-bottom: 4px }\
    .flex { display: flex; align-items: baseline } i { display: inline-block } input, textarea, select { margin: 0; font: inherit }</style>\
    <div><span id=text style='display: inline-block'>x</span><i></i></div>\
    <div><input id=empty><i></i></div>\
    <div><input id=valued value=v><i></i></div>\
    <div><input id=tall style='height: 60px'><i></i></div>\
    <div><input id=clipped style='overflow: hidden'><i></i></div>\
    <div><textarea id=area></textarea><i></i></div>\
    <div class=flex><textarea id=flexarea></textarea><i></i></div>\
    <div><select id=select style='height: 60px'><option>a</option></select><i></i></div>\
    <div><input type=checkbox id=check><i></i></div>\
    <div><input type=radio id=radio><i></i></div>\
    <div><input type=range id=range><i></i></div>\
    <div><input type=checkbox id=bare style='appearance: none; width: 30px; height: 30px; margin: 3px'><i></i></div>";

// https://drafts.csswg.org/css-inline-3/#baseline-source
#[test]
fn a_control_sits_on_the_baseline_of_its_text() {
    let mut page = Page::open("tinybrowser-control-baselines", CONTROL_BASELINES);
    let mut baseline = |id: &str| {
        page.evaluate(&format!(
            "(() => {{ const c = document.getElementById('{id}'); \
             return c.nextElementSibling.getBoundingClientRect().top - \
             c.getBoundingClientRect().top; }})()"
        ))
        .as_f64()
        .expect("a length")
    };
    let text = baseline("text");
    let field = baseline("empty");
    assert!(
        (field - text - 3.0).abs() <= 1.0,
        "got {field}, text {text}"
    );
    for id in ["valued", "clipped", "flexarea"] {
        assert_eq!(baseline(id), field, "{id}");
    }
    let tall = baseline("tall");
    assert!(
        (tall - field - 20.0).abs() <= 1.0,
        "centred text, got {tall}"
    );
    let select = baseline("select");
    assert!(
        (select - text - 20.0).abs() <= 1.0,
        "centred label, got {select}"
    );
    assert_eq!(
        baseline("area"),
        46.0,
        "an inline textarea sits on its bottom edge"
    );
    assert_eq!(baseline("check"), 13.0, "the border box of a checkbox");
    assert_eq!(baseline("radio"), 13.0, "the border box of a radio button");
    assert_eq!(baseline("range"), 16.0, "the border box of a range control");
    assert_eq!(
        baseline("bare"),
        33.0,
        "the margin box without an appearance"
    );
}

const SELECT_WIDTHS: &[u8] = b"<!doctype html><style>.plain { appearance: none }</style>\
    <select id=empty></select>\
    <select id=bare class=plain></select>\
    <select id=contained style='contain: size'><option>a much longer label than that</option></select>\
    <select id=short><option>abc</option></select>\
    <select id=long><option>abc</option><option>a much longer label than that</option></select>\
    <select id=group><optgroup label='a much longer label than that'><option>abc</option></optgroup></select>\
    <select id=padded style='padding: 10px'><option>abc</option></select>\
    <select id=authored style='width: 60px'><option>a much longer label than that</option></select>\
    <div style='width: min-content'><select id=shrink><option>abc</option></select></div>\
    <div style='display: flex'><select id=flex><option>abc</option></select></div>\
    <div style='display: grid; width: 300px'><select id=grid><option>abc</option></select></div>";

// https://html.spec.whatwg.org/multipage/rendering.html#the-select-element-2
#[test]
fn a_drop_down_box_is_as_wide_as_its_widest_label() {
    let mut page = Page::open("tinybrowser-select-widths", SELECT_WIDTHS);
    let mut read = |expression: &str| page.evaluate(expression).as_f64().expect("a length");
    let size = |id: &str, side: &str| format!("document.getElementById('{id}').offset{side}");
    let empty = read(&size("empty", "Width"));
    assert_eq!(empty, 22.0, "the border and the room for the arrow");
    assert_eq!(
        read(&size("bare", "Width")),
        2.0,
        "no arrow without an appearance"
    );
    assert_eq!(read(&size("contained", "Width")), 22.0, "size containment");
    let short = read(&size("short", "Width"));
    assert!(short > 35.0 && short < 55.0, "got {short}");
    let height = read(&size("short", "Height"));
    assert_eq!(
        read(&size("empty", "Height")),
        height,
        "an empty box is a line tall"
    );
    let long = read(&size("long", "Width"));
    assert!(
        long > short + 100.0,
        "the widest option, not the selected one: {long}"
    );
    assert!(
        read(&size("group", "Width")) >= long,
        "an optgroup label counts"
    );
    assert_eq!(read(&size("padded", "Width")), short + 20.0);
    assert_eq!(read(&size("authored", "Width")), 60.0);
    assert_eq!(read(&size("authored", "Height")), height, "one line");
    assert_eq!(read(&size("shrink", "Width")), short);
    assert_eq!(read(&size("flex", "Width")), short);
    assert_eq!(read(&size("grid", "Width")), 300.0);

    let grow = "(() => {{ const s = document.getElementById('short'); \
        s.add(new Option('a much longer label than that')); return s.offsetWidth; }})()";
    assert_eq!(read(&grow.replace("{{", "{").replace("}}", "}")), long);
    read("document.getElementById('short').options[1].text = 'x', 0");
    assert_eq!(
        read(&size("short", "Width")),
        short,
        "a changed label relays out"
    );
    read("document.getElementById('group').firstChild.label = 'x', 0");
    assert!(
        read(&size("group", "Width")) < long,
        "a changed group label relays out"
    );
    let nested = "const group = document.getElementById('group'); \
        group.firstChild.append(new Option('a much longer label than that'));";
    page.evaluate(nested);
    let grown = page.evaluate("document.getElementById('group').offsetWidth");
    assert!(
        grown.as_f64() >= Some(long),
        "an option added to a group relays out"
    );
}

const TOGGLES: &[u8] = b"<!doctype html><style>body { margin: 0 } div { height: 30px }\
    #custom { appearance: none; width: 13px; height: 13px; background: rgb(255, 0, 0) }</style>\
    <div><input type=checkbox id=check></div>\
    <div><input type=radio id=radio></div>\
    <div><input type=CHECKBOX id=ticked checked></div>\
    <div><input type=radio id=dotted checked></div>\
    <div><input type=checkbox id=custom checked></div>\
    <div><input type=checkbox id=bare style='appearance: none' checked></div>\
    <div><input type=checkbox id=zoomed style='zoom: 2'></div>";

// https://html.spec.whatwg.org/multipage/rendering.html#the-input-element-as-a-checkbox-and-radio-button-widgets
#[test]
fn checkboxes_and_radio_buttons_are_thirteen_pixel_widgets() {
    let mut page = Page::open("tinybrowser-toggles", TOGGLES);
    let boxes = page.evaluate(
        "['check', 'radio', 'ticked', 'dotted', 'custom', 'bare', 'zoomed'].map(id => { \
         const c = document.getElementById(id), r = c.getBoundingClientRect(), s = getComputedStyle(c); \
         return `${r.x} ${r.width}x${r.height} ${s.margin}`; })",
    );
    assert_eq!(
        boxes,
        json!([
            "4 13x13 3px 3px 3px 4px",
            "5 13x13 3px 3px 0px 5px",
            "4 13x13 3px 3px 3px 4px",
            "5 13x13 3px 3px 0px 5px",
            "4 13x13 3px 3px 3px 4px",
            "4 0x0 3px 3px 3px 4px",
            "8 26x26 3px 3px 3px 4px"
        ])
    );
    let shot = page.screenshot();
    let dark = |pixel: [u8; 4]| pixel[0] < 128;
    let top = |row: u32| row * 30 + 3;
    assert!(dark(shot.pixel(4, top(0) + 6)), "the outline of a checkbox");
    assert!(!dark(shot.pixel(10, top(0) + 6)), "an empty checkbox");
    assert!(!dark(shot.pixel(11, top(1) + 6)), "an empty radio button");
    assert!(
        dark(shot.pixel(6, top(2) + 2)),
        "a ticked checkbox is filled"
    );
    let ticked = shot.region(4, top(2), 13, 13);
    assert!(
        ticked.iter().filter(|pixel| !dark(**pixel)).count() > 10,
        "a tick"
    );
    assert!(
        dark(shot.pixel(11, top(3) + 6)),
        "the dot of a radio button"
    );
    assert!(!dark(shot.pixel(15, top(3) + 6)), "the gap around the dot");
    assert!(
        shot.region(4, top(4), 13, 13)
            .iter()
            .all(|pixel| *pixel == [255, 0, 0, 255]),
        "no widget is painted without an appearance"
    );
    let checked = "['check', 'radio'].map(id => document.getElementById(id).checked)";
    for point in [json!([17.5, 9]), json!([18.5, 39])] {
        page.mouse_at("mousePressed", &point, 1);
        page.mouse_at("mouseReleased", &point, 1);
    }
    assert_eq!(page.evaluate(checked), json!([false, false]), "beside");
    for point in [json!([16, 15]), json!([11.5, 39.5])] {
        page.mouse_at("mousePressed", &point, 1);
        page.mouse_at("mouseReleased", &point, 1);
    }
    assert_eq!(page.evaluate(checked), json!([true, true]), "on the widget");
}

const RANGE_PAINT: &[u8] = b"<!doctype html><style>body { margin: 0 } div { height: 30px }\
    input { width: 200px; height: 20px; margin: 0; color: rgb(255, 0, 0) }</style>\
    <div><input type=range id=low value=25></div>\
    <div><input type=range id=rtl value=25 dir=rtl></div>\
    <div><input type=range id=scaled min=-10 max=10 value=10></div>\
    <div><input type=range id=bare style='appearance: none'></div>\
    <div style='height: 210px'><input type=range id=vertical value=25 style='writing-mode: vertical-lr; width: 20px; height: 200px'></div>";

// https://html.spec.whatwg.org/multipage/rendering.html#the-input-element-as-a-range-control
#[test]
fn a_range_control_paints_a_track_and_a_thumb_at_its_value() {
    let mut page = Page::open("tinybrowser-range-paint", RANGE_PAINT);
    let red = [255, 0, 0, 255];
    let white = [255, 255, 255, 255];
    let track = [209, 209, 209, 255];
    let shot = page.screenshot();
    assert_eq!(shot.pixel(54, 4), red, "the thumb, a quarter of the way");
    assert_eq!(shot.pixel(150, 4), white, "beside the thumb");
    assert_eq!(shot.pixel(20, 10), red, "the track up to the value");
    assert_eq!(shot.pixel(150, 10), track, "the track past the value");
    assert_eq!(shot.pixel(146, 34), red, "the thumb, from the right");
    assert_eq!(shot.pixel(180, 40), red, "the filled track, from the right");
    assert_eq!(shot.pixel(50, 40), track, "the track past the value");
    assert_eq!(shot.pixel(192, 64), red, "the thumb at the maximum");
    assert!(
        shot.region(0, 90, 200, 20)
            .iter()
            .all(|pixel| *pixel == white),
        "no widget is painted without an appearance"
    );
    assert_eq!(shot.pixel(4, 174), red, "a vertical thumb");
    assert_eq!(shot.pixel(10, 300), track, "a vertical track");

    page.evaluate("document.getElementById('low').value = 75");
    let shot = page.screenshot();
    assert_eq!(shot.pixel(146, 4), red, "the thumb follows the value");
    assert_eq!(shot.pixel(54, 4), white, "and leaves its old place");
}

const SELECT_ARROW: &[u8] =
    b"<!doctype html><style>body { margin: 0; font: 16px/20px sans-serif } div { height: 40px }\
    select { width: 100px; height: 30px; color: rgb(255, 0, 0); margin: 0 }</style>\
    <div><select id=plain><option></select></div>\
    <div><select id=rtl dir=rtl><option></select></div>\
    <div><select id=none style='appearance: none'><option></select></div>\
    <div><select id=list size=2><option></select></div>";

// https://html.spec.whatwg.org/multipage/rendering.html#the-select-element-2
#[test]
fn a_drop_down_box_paints_an_arrow_at_its_inline_end() {
    let mut page = Page::open("tinybrowser-select-arrow", SELECT_ARROW);
    let shot = page.screenshot();
    let inked = |x: u32, y: u32| {
        shot.region(x, y, 14, 20)
            .iter()
            .filter(|pixel| pixel[0] > 200 && pixel[1] < 128)
            .count()
    };
    assert!(inked(84, 5) > 8, "an arrow at the right");
    assert_eq!(inked(2, 5), 0, "nothing at the left");
    assert!(inked(2, 45) > 8, "an arrow at the left when right-to-left");
    assert_eq!(inked(84, 45), 0, "nothing at the right when right-to-left");
    assert_eq!(inked(84, 85), 0, "no arrow without an appearance");
    assert_eq!(inked(84, 125), 0, "no arrow on a list box");
}

const LIST_BOXES: &[u8] = b"<!doctype html><style>body { margin: 0; font: 16px/20px sans-serif }\
    select, option { font: 16px/20px sans-serif } .tall option { padding: 5px 0 }</style>\
    <select multiple id=many><option>a<option>b<option>c<option>d<option>e<option>f</select>\
    <select multiple id=empty></select>\
    <select size=2 id=two><option>abcdefghij<option>b</select>\
    <select size=3 id=padded class=tall><option>a</select>\
    <select multiple id=authored style='height: 50px'><option>a</select>\
    <select multiple id=capped style='max-height: 30px'><option>a</select>\
    <select multiple id=bare style='appearance: none'><option>a</select>\
    <select size=2 id=grouped><optgroup label=Group><option>a</optgroup></select>\
    <div style='display: flex; flex-direction: column; align-items: flex-start'><select multiple id=column><option>a</select></div>\
    <div style='display: flex; height: 120px'><select multiple id=stretched><option>a</select></div>";

// https://html.spec.whatwg.org/multipage/rendering.html#the-select-element-2
#[test]
fn a_list_box_is_as_tall_as_its_display_size() {
    let mut page = Page::open("tinybrowser-list-box", LIST_BOXES);
    let heights = page.evaluate(
        "['many', 'empty', 'two', 'padded', 'authored', 'capped', 'bare', 'grouped', 'column', \
          'stretched'].map(id => document.getElementById(id).offsetHeight)",
    );
    assert_eq!(heights, json!([86, 86, 44, 92, 50, 30, 86, 44, 86, 120]));
    let widths =
        page.evaluate("['two', 'grouped'].map(id => document.getElementById(id).offsetWidth > 40)");
    assert_eq!(widths, json!([true, true]), "the width of the labels");
    let scroll = page.evaluate(
        "(() => { const s = document.getElementById('many'); s.scrollTop = 1000; \
         return [s.scrollHeight, s.scrollTop]; })()",
    );
    assert_eq!(scroll, json!([126, 42]), "the other rows are scrolled to");
    page.evaluate("document.getElementById('many').scrollTop = 0");
    assert_eq!(
        page.evaluate(
            "(() => { const o = document.getElementById('many').options[2], \
             r = o.getBoundingClientRect(); \
             return document.elementFromPoint(r.x + 1, r.y + r.height / 2) === o; })()"
        ),
        json!(true),
        "a row is hit"
    );
    let corner = page.evaluate(
        "(() => { const s = document.getElementById('many'); s.options[1].selected = true; \
         const r = s.options[1].getBoundingClientRect(); \
         return [Math.round(r.x), Math.round(r.y)]; })()",
    );
    let at = |axis: usize| {
        u32::try_from(corner[axis].as_u64().expect("a position")).expect("in the page")
    };
    let shot = page.screenshot();
    assert_eq!(
        shot.pixel(at(0), at(1) + 2),
        [206, 206, 206, 255],
        "a selected row"
    );
}

const LIST_BOX_MOUSE: &[u8] = b"<!doctype html><style>select, option { font: 16px/20px sans-serif }</style>\
    <select multiple id=many><option>a<option>b<option disabled>c<option>d<optgroup label=g><option>e</optgroup>\
    <optgroup label=off disabled><option>f</optgroup><option>h</select>\
    <select size=4 id=single><option>a<option>b<option>c</select>\
    <select multiple id=off disabled><option>a</select>\
    <select multiple id=stopped><option>a</select>\
    <script>\
    globalThis.log = [];\
    for (const select of document.querySelectorAll('select')) {\
      for (const type of ['input', 'change']) {\
        select.addEventListener(type, () => log.push(type));\
      }\
    }\
    document.getElementById('stopped').addEventListener('mousedown', event => event.preventDefault());\
    </script>";

const CONTROL: u32 = 2;
const META: u32 = 4;
const SHIFT: u32 = 8;

fn row(page: &mut Page, id: &str, value: &str) -> Value {
    page.evaluate(&format!(
        "(() => {{ const o = Array.from(document.getElementById('{id}').options)\
         .find(o => o.value === '{value}'); o.scrollIntoView({{ block: 'nearest' }}); \
         const r = o.getBoundingClientRect(); return [r.x + 3, r.y + r.height / 2]; }})()"
    ))
}

fn mouse(page: &mut Page, kind: &str, point: &Value, modifiers: u32) {
    page.input(
        "Input.dispatchMouseEvent",
        &json!({"type": kind, "x": point[0], "y": point[1], "button": "left",
                "clickCount": 1, "modifiers": modifiers}),
    );
}

fn key(page: &mut Page, name: &str, modifiers: u32) {
    for kind in ["keyDown", "keyUp"] {
        page.input(
            "Input.dispatchKeyEvent",
            &json!({"type": kind, "key": name, "modifiers": modifiers}),
        );
    }
}

fn selection(page: &mut Page, id: &str) -> Value {
    page.evaluate(&format!(
        "[Array.from(document.getElementById('{id}').selectedOptions, o => o.value).join(''), \
         log.splice(0).join(' ')]"
    ))
}

fn click_row(page: &mut Page, id: &str, value: &str, modifiers: u32) -> Value {
    let point = row(page, id, value);
    mouse(page, "mousePressed", &point, modifiers);
    mouse(page, "mouseReleased", &point, modifiers);
    selection(page, id)
}

// https://html.spec.whatwg.org/multipage/form-elements.html#the-select-element
#[test]
fn the_mouse_selects_the_rows_of_a_list_box() {
    let mut page = Page::open("tinybrowser-list-box-mouse", LIST_BOX_MOUSE);
    let changed = |selected: &str| json!([selected, "input change"]);
    let kept = |selected: &str| json!([selected, ""]);

    assert_eq!(click_row(&mut page, "many", "b", 0), changed("b"));
    assert_eq!(page.evaluate("document.activeElement.id"), json!("many"));
    assert_eq!(click_row(&mut page, "many", "b", 0), kept("b"));
    assert_eq!(
        click_row(&mut page, "many", "h", CONTROL),
        changed("bh"),
        "scrolled"
    );
    assert_eq!(click_row(&mut page, "many", "a", META), changed("abh"));
    assert_eq!(click_row(&mut page, "many", "a", CONTROL), changed("bh"));
    assert_eq!(click_row(&mut page, "many", "b", 0), changed("b"));
    assert_eq!(click_row(&mut page, "many", "e", SHIFT), changed("bde"));
    assert_eq!(
        click_row(&mut page, "many", "d", SHIFT),
        changed("bd"),
        "from the anchor"
    );
    assert_eq!(click_row(&mut page, "many", "c", 0), kept("bd"), "disabled");
    assert_eq!(
        click_row(&mut page, "many", "f", 0),
        kept("bd"),
        "disabled group"
    );
    let label = page.evaluate(
        "(() => { const g = document.querySelector('optgroup'); g.scrollIntoView(); \
         const r = g.getBoundingClientRect(); return [r.x + 3, r.y + 5]; })()",
    );
    mouse(&mut page, "mousePressed", &label, 0);
    mouse(&mut page, "mouseReleased", &label, 0);
    assert_eq!(selection(&mut page, "many"), kept("bd"), "a group label");

    assert_eq!(click_row(&mut page, "many", "d", 0), changed("d"));
    key(&mut page, "ArrowUp", 0);
    assert_eq!(
        selection(&mut page, "many"),
        changed("b"),
        "from the clicked row"
    );
    assert_eq!(click_row(&mut page, "many", "a", 0), changed("a"));
    key(&mut page, "ArrowDown", SHIFT);
    assert_eq!(selection(&mut page, "many"), changed("ab"));
    assert_eq!(
        click_row(&mut page, "many", "d", SHIFT),
        changed("abd"),
        "one anchor"
    );

    page.evaluate("document.getElementById('many').scrollTop = 0");
    let start = row(&mut page, "many", "a");
    let end = row(&mut page, "many", "d");
    let back = row(&mut page, "many", "b");
    mouse(&mut page, "mousePressed", &start, 0);
    mouse(&mut page, "mouseMoved", &end, 0);
    assert_eq!(
        selection(&mut page, "many"),
        kept("abd"),
        "no event before the release"
    );
    mouse(&mut page, "mouseMoved", &back, 0);
    mouse(&mut page, "mouseReleased", &back, 0);
    assert_eq!(selection(&mut page, "many"), changed("ab"));

    assert_eq!(click_row(&mut page, "single", "b", CONTROL), changed("b"));
    assert_eq!(click_row(&mut page, "single", "b", CONTROL), kept("b"));
    let start = row(&mut page, "single", "a");
    let end = row(&mut page, "single", "c");
    mouse(&mut page, "mousePressed", &start, 0);
    mouse(&mut page, "mouseMoved", &end, 0);
    mouse(&mut page, "mouseReleased", &end, 0);
    assert_eq!(selection(&mut page, "single"), changed("c"));

    assert_eq!(click_row(&mut page, "off", "a", 0), kept(""));
    assert_eq!(click_row(&mut page, "stopped", "a", 0), kept(""));
}

const FOREIGN_INPUT: &[u8] = b"<!doctype html><div id=host></div>";

// https://html.spec.whatwg.org/multipage/input.html#the-input-element
#[test]
fn only_an_html_input_is_a_control() {
    let mut page = Page::open("tinybrowser-foreign-input", FOREIGN_INPUT);
    let children = page.evaluate(
        "['file', 'submit'].map(type => { \
         const input = document.createElementNS('urn:other', 'input'); \
         input.setAttribute('value', 'v'); input.setAttribute('type', type); \
         document.getElementById('host').append(input); \
         return input.childNodes.length; })",
    );
    assert_eq!(children, json!([0, 0]));
}

const LIST_BOX_COLORS: &[u8] = b"<!doctype html><style>body { margin: 0 } option { background-color: rgb(0, 128, 0); color: rgb(0, 0, 255) }\
    select { display: block; width: 100px }</style>\
    <select multiple id=list><option selected>a</select>";

// https://html.spec.whatwg.org/multipage/rendering.html#the-select-element-2
#[test]
fn a_focused_list_box_shows_its_selection_over_author_colors() {
    let mut page = Page::open("tinybrowser-list-box-colors", LIST_BOX_COLORS);
    let style = "(() => { const s = getComputedStyle(document.getElementById('list').options[0]); \
                 return [s.backgroundColor, s.color]; })()";
    let authored = json!(["rgb(0, 128, 0)", "rgb(0, 0, 255)"]);
    assert_eq!(page.evaluate(style), authored);
    page.evaluate("document.getElementById('list').focus()");
    let focused = page.evaluate(style);
    assert_ne!(focused[0], authored[0]);
    assert_ne!(focused[1], authored[1]);
    let system = "(() => { const probe = document.createElement('div'); \
                  probe.style.cssText = 'background: SelectedItem; color: SelectedItemText'; \
                  document.body.append(probe); const s = getComputedStyle(probe); \
                  return [s.backgroundColor, s.color]; })()";
    assert_eq!(focused, page.evaluate(system));
}

const CONTROL_RESETS: &[u8] = b"<!doctype html><div style='text-align: right'><button id=button style='width: 100px; height: 40px'>b</button>\
    <input type=submit id=submit style='width: 100px; height: 40px'>\
    <input type=search id=search style='width: 100px'>\
    <textarea id=area></textarea><marquee id=marquee>m</marquee></div>";

// https://html.spec.whatwg.org/multipage/rendering.html#form-controls
#[test]
fn form_controls_take_the_user_agent_box_and_alignment_resets() {
    let mut page = Page::open("tinybrowser-control-resets", CONTROL_RESETS);
    let sizes = page.evaluate(
        "['button', 'submit', 'search'].map(id => document.getElementById(id).offsetWidth)",
    );
    assert_eq!(sizes, json!([100, 100, 100]));
    let styles = page.evaluate(
        "(() => { const style = id => getComputedStyle(document.getElementById(id)); \
         return [style('area').display, style('area').textAlign, style('search').textAlign, \
         style('marquee').overflow]; })()",
    );
    assert_eq!(styles, json!(["inline-block", "start", "start", "hidden"]));
}

// https://html.spec.whatwg.org/multipage/form-control-infrastructure.html#concept-fe-value
#[test]
fn a_value_set_before_the_first_layout_is_the_text_that_paints() {
    let mut page = Page::open("tinybrowser-early-value", EARLY_VALUES);
    let shot = page.screenshot();
    for (top, what) in [(0, "an input"), (100, "a textarea"), (200, "a kept value")] {
        let text = shot.region(0, top, 200, 40);
        assert!(text.contains(&[0, 0, 255, 255]), "{what} shows its value");
        assert!(
            !text.contains(&[255, 0, 0, 255]),
            "{what} hides its placeholder"
        );
    }
}

const EARLY_VALUES: &[u8] = b"<!doctype html><style>\
    body { margin: 0 }\
    input, textarea { position: absolute; left: 0; width: 200px; height: 40px; border: 0;\
        padding: 0; font: 30px/40px sans-serif; color: rgb(0, 0, 255); background: #fff }\
    ::placeholder { color: rgb(255, 0, 0) }\
    </style><body><script>\
    for (const [tag, top] of [['input', 0], ['textarea', 100], ['input', 200]]) {\
      const field = document.createElement(tag);\
      field.style.top = top + 'px';\
      field.placeholder = 'HHHH';\
      field.value = 'HHHH';\
      document.body.append(field);\
      if (top === 200) { field.setAttribute('value', 'x'); field.removeAttribute('value'); }\
    }\
    </script>";

const DISABLED: &[u8] = b"<!doctype html><style>\
    button, input, fieldset, x-control, label, p { display: block; margin: 0; height: 30px; width: 200px }\
    span { display: inline-block; width: 100px; height: 20px }\
    </style>\
    <div id=outer><form id=form>\
    <button id=button disabled><span id=child>child</span></button>\
    <fieldset disabled style='height: 90px'><legend><input type=checkbox id=legend></legend>\
    <input type=checkbox id=fieldset><label for=fieldset id=label>label</label></fieldset>\
    <x-control id=custom disabled>custom</x-control>\
    <input type=submit id=submit disabled>\
    </form><p id=text>text</p></div>\
    <script>\
    customElements.define('x-control', class extends HTMLElement { static formAssociated = true; });\
    globalThis.log = [];\
    const types = ['pointerdown', 'mousedown', 'pointerup', 'mouseup', 'click', 'dblclick', 'change', 'submit'];\
    const outer = document.getElementById('outer');\
    for (const element of [outer, ...outer.querySelectorAll('[id]')])\
      for (const type of types)\
        element.addEventListener(type, event => {\
          if (type === 'submit') event.preventDefault();\
          log.push(`${type}@${element.id}`);\
        });\
    </script>";

// https://html.spec.whatwg.org/multipage/form-control-infrastructure.html#enabling-and-disabling-form-controls:-the-disabled-attribute
#[test]
fn a_disabled_form_control_gets_no_mouse_events_and_passes_none_on() {
    let mut page = Page::open("tinybrowser-disabled-controls", DISABLED);
    let heard = |page: &mut Page, id: &str| {
        let point = page.evaluate(&format!(
            "(() => {{ log.length = 0; const r = document.getElementById('{id}').getBoundingClientRect(); \
             return [r.x + 3, r.y + 3]; }})()"
        ));
        for kind in ["mousePressed", "mouseReleased"] {
            page.mouse_at(kind, &point, 1);
        }
        page.evaluate("log.join(' ')")
    };
    for id in ["button", "fieldset", "custom", "submit"] {
        let expected = ["pointerdown", "pointerup"]
            .map(|kind| format!("{kind}@{id} {kind}@form {kind}@outer"))
            .join(" ");
        assert_eq!(heard(&mut page, id), json!(expected), "#{id}");
    }
    assert_eq!(
        heard(&mut page, "child"),
        json!(
            "pointerdown@child pointerdown@button pointerdown@form pointerdown@outer \
             mousedown@child pointerup@child pointerup@button pointerup@form pointerup@outer \
             mouseup@child click@child"
        )
    );
    for id in ["legend", "label", "text"] {
        let events = heard(&mut page, id);
        assert!(
            events
                .as_str()
                .is_some_and(|events| events.contains(&format!("click@{id}"))),
            "#{id}: {events}"
        );
    }
    assert_eq!(
        page.evaluate("['legend', 'fieldset'].map(id => document.getElementById(id).checked)"),
        json!([true, false])
    );
    assert_eq!(
        page.evaluate(
            "log.length = 0; for (const e of document.querySelectorAll('#button, #fieldset, #custom, #submit')) e.click(); \
             document.querySelector('fieldset').click(); log.join(' ')"
        ),
        json!("click@form click@outer")
    );
}

// https://html.spec.whatwg.org/multipage/text-level-semantics.html#the-a-element
// https://html.spec.whatwg.org/multipage/common-dom-interfaces.html#reflecting-content-attributes-in-idl-attributes
#[test]
fn anchors_and_their_neighbours_reflect_their_attributes() {
    let server = TestServer::start(vec![("/", ok("text/html", PAGE))], None);
    let (_fixture, mut client, session) = open_page(
        "tinybrowser-reflected-members",
        &format!("http://{}/", server.address()),
    );
    let script = "(() => {
      document.body.innerHTML = '<a id=a href=/x rel=\"next opener\">De<b>u</b>tsch<!--c--></a>';
      const a = document.getElementById('a');
      const before = a.text;
      a.text = '<i>x</i>';
      const after = [a.text, a.childNodes.length, a.firstChild.nodeType];
      const rel = a.relList;
      const same = rel === a.relList;
      a.relList = 'noopener';
      const link = document.createElement('link');
      link.sizes = '16x16 32x32';
      const output = document.createElement('output');
      output.htmlFor = 'one two';
      const source = document.createElement('source');
      source.width = 12;
      source.setAttribute('height', 'x');
      return [before, after, same, a.getAttribute('rel'), rel.supports('NoReferrer'),
        rel.supports('stylesheet'), link.relList.supports('stylesheet'),
        document.createElement('area').relList.value, document.createElement('form').relList.length,
        link.getAttribute('sizes'), link.sizes.length, output.htmlFor.contains('two'),
        source.getAttribute('width'), source.width, source.height];
    })()";
    assert_eq!(
        evaluate(&mut client, &session, script),
        json!([
            "Deutsch",
            ["<i>x</i>", 1, 3],
            true,
            "noopener",
            true,
            false,
            true,
            "",
            0,
            "16x16 32x32",
            2,
            true,
            "12",
            12,
            0
        ])
    );
}

// https://html.spec.whatwg.org/multipage/rendering.html#the-input-element-as-a-file-upload-control
// https://html.spec.whatwg.org/multipage/rendering.html#the-input-element-as-a-button
const CONTROL_RENDERING_PAGE: &[u8] = b"<!doctype html><meta charset=utf-8>
<style>button { width: 300px; height: 90px } span { display: none }</style>
<form id=form><input id=file type=file><input id=clear type=reset value=Clear></form>
<div id=log></div>";

#[test]
fn the_rendering_of_a_control_is_hidden_from_scripts_and_author_styles() {
    let mut page = Page::open("forms-control-shadow", CONTROL_RENDERING_PAGE);
    assert_eq!(
        page.evaluate(
            "[file, clear].flatMap(input => [input.childNodes.length, input.textContent, \
             input.innerHTML, input.shadowRoot]).concat(document.querySelectorAll('form *').length)"
        ),
        json!([0, "", "", null, 0, "", "", null, 2])
    );
    let empty = page.evaluate("[file.offsetWidth, file.offsetHeight]");
    assert!(empty[0].as_f64() > Some(100.0), "{empty}");
    assert!(empty[1].as_f64() < Some(40.0), "{empty}");
    page.evaluate(
        "const list = new DataTransfer(); \
         list.items.add(new File(['x'], 'a-name-much-longer-than-the-empty-label.txt')); \
         file.files = list.files",
    );
    let named = page.evaluate("[file.offsetWidth, file.files.length]");
    assert!(named[0].as_f64() > empty[0].as_f64(), "{named} {empty}");
    assert_eq!(named[1], 1);
    page.evaluate("form.reset()");
    assert_eq!(
        page.evaluate("[file.offsetWidth, file.files.length]"),
        json!([empty[0], 0])
    );

    page.evaluate(
        "document.addEventListener('click', event => { \
         log.textContent = [event.target.id, event.composedPath()[0].id, \
         document.activeElement.id] })",
    );
    let point = page.evaluate(
        "(() => { const box = file.getBoundingClientRect(); \
         return [box.left + 10, box.top + box.height / 2] })()",
    );
    page.mouse_at("mousePressed", &point, 1);
    page.mouse_at("mouseReleased", &point, 1);
    assert_eq!(page.evaluate("log.textContent"), "file,file,file");

    page.evaluate(
        "document.head.append(Object.assign(document.createElement('style'), \
         { textContent: 'input::file-selector-button { margin-right: 100px } \
           input:required::file-selector-button { color: rgb(1, 2, 3) }' }))",
    );
    let wide = page.evaluate("file.offsetWidth");
    assert_eq!(wide.as_f64(), empty[0].as_f64().map(|width| width + 100.0));
    page.evaluate("file.required = true");
    assert_eq!(
        page.evaluate(
            "(() => { const style = getComputedStyle(file, '::file-selector-button'); \
             return [style.marginRight, style.color] })()"
        ),
        json!(["100px", "rgb(1, 2, 3)"])
    );
    page.evaluate("document.querySelector('style:last-of-type').remove()");

    assert_eq!(
        page.evaluate(
            "(() => { const host = document.body.appendChild(document.createElement('div')); \
             const root = host.attachShadow({ mode: 'open' }); \
             host.id = 'parts'; \
             root.innerHTML = '<style>::file-selector-button { margin-left: 3px }</style>' + \
             '<input type=file part=input>'; \
             document.head.append(Object.assign(document.createElement('style'), \
             { textContent: '#parts::part(input)::file-selector-button { margin-top: 5px }' })); \
             const style = getComputedStyle(root.lastChild, '::file-selector-button'); \
             return [style.marginLeft, style.marginTop] })()"
        ),
        json!(["3px", "5px"])
    );

    let width = page.evaluate("clear.offsetWidth");
    page.evaluate("clear.value = 'A label that is a lot longer'");
    assert!(page.evaluate("clear.offsetWidth").as_f64() > width.as_f64());
    page.evaluate("file.type = 'text'");
    assert_eq!(
        page.evaluate("(() => { file.type = 'file'; return file.offsetWidth })()"),
        empty[0]
    );
}

// https://html.spec.whatwg.org/multipage/rendering.html#the-details-and-summary-elements
const DETAILS_PAGE: &[u8] = b"<!doctype html><meta charset=utf-8>
<style>* { margin: 0 } summary { height: 200px } body { font: 16px/20px sans-serif }</style>
<details id=plain><p id=content>Text</p></details>
<details id=titled><summary id=first>One</summary><summary id=second>Two</summary></details>";

#[test]
fn a_details_element_without_a_summary_shows_the_default_one() {
    let mut page = Page::open("forms-default-summary", DETAILS_PAGE);
    assert_eq!(
        page.evaluate(
            "[plain.offsetHeight, content.offsetHeight, plain.childNodes.length, \
             plain.shadowRoot, plain.innerText, titled.offsetHeight, second.offsetHeight]"
        ),
        json!([20, 0, 1, null, "", 200, 0])
    );
    page.click("#plain");
    assert_eq!(
        page.evaluate("[plain.open, plain.offsetHeight, content.offsetTop, plain.innerText]"),
        json!([true, 40, 20, "Text"])
    );
    page.evaluate("plain.open = false; plain.prepend(document.createElement('summary'))");
    assert_eq!(page.evaluate("plain.offsetHeight"), 200);
    page.evaluate("plain.firstChild.remove(); plain.focus()");
    assert_eq!(page.evaluate("plain.offsetHeight"), 20);

    page.evaluate("second.after(first)");
    assert_eq!(
        page.evaluate("[first.offsetHeight, second.offsetHeight]"),
        json!([0, 200])
    );
    let press = |page: &mut Page, key: &str, code: u32, text: &str, modifiers: u32| {
        page.input(
            "Input.dispatchKeyEvent",
            &json!({"type": "keyDown", "key": key, "code": key, "text": text,
                "modifiers": modifiers, "windowsVirtualKeyCode": code}),
        );
        page.evaluate("[document.activeElement.id, plain.open]")
    };
    assert_eq!(press(&mut page, "Tab", 9, "", 0), json!(["second", false]));
    assert_eq!(press(&mut page, "Tab", 9, "", 8), json!(["plain", false]));
    assert_eq!(
        press(&mut page, "Enter", 13, "\r", 0),
        json!(["plain", true])
    );
}
