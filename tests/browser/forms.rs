use serde_json::json;

use crate::fixture::{Page, TestServer, evaluate, ok, open_page, server};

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
