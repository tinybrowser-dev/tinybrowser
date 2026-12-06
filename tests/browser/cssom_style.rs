use serde_json::json;

use crate::fixture::{TestServer, evaluate, ok, open_page};

const PAGE: &[u8] = br#"<!DOCTYPE html>
<style>
  #hidden-before::before { content: 'x'; display: none; }
  #vis { visibility: hidden; }
  .auto { interactivity: auto; }
</style>
<p id="p">hello</p>
<div id="hidden-before">h</div>
<div id="vis">v</div>
<div id="inert" inert><span id="inert-child">c</span></div>
<div id="inert-auto" inert class="auto"><span id="inert-fanout" class="auto">c</span></div>
<form id="form"><input id="never" name="never"></form>
<fieldset disabled>
  <div>
    <fieldset disabled>
      <legend><button id="nested" type="submit" form="form">go</button></legend>
    </fieldset>
  </div>
</fieldset>
<fieldset disabled><input id="required" required></fieldset>
<div id="outer" style="position: relative; margin-top: 10px">
  <div id="transformed" style="transform: translateX(10px); margin-top: 20px; padding-top: 5px">
    <div id="offset-target" style="height: 10px"></div>
  </div>
</div>
<div style="display: none"><div id="hidden-target"></div></div>
<div id="preserve" style="transform-style: preserve-3d"><div id="preserve-child"></div></div>
<div id="fixed-cb" style="transform: translateX(10px)"><div id="fixed-child" style="position: fixed"></div></div>
<script>
  window.__submitted = 0;
  document.getElementById('form').addEventListener('submit', (event) => {
    window.__submitted += 1;
    event.preventDefault();
  });
</script>
"#;

fn server() -> TestServer {
    TestServer::start(vec![("/", ok("text/html", PAGE))], None)
}

#[test]
fn computed_style_reports_pseudo_and_inert_state() {
    let server = server();
    let page = server.address();
    let (_fixture, mut client, session) =
        open_page("tinybrowser-cssom-style", &format!("http://{page}/"));

    let expression = r"(async () => {
  const style = (element, property, pseudo) =>
    getComputedStyle(element, pseudo).getPropertyValue(property);
  const before = (id) => getComputedStyle(document.getElementById(id), '::before');
  const p = document.getElementById('p');
  const hidden = document.getElementById('hidden-before');
  const vis = document.getElementById('vis');
  const inert = document.getElementById('inert');
  const inertChild = document.getElementById('inert-child');
  const inertAuto = document.getElementById('inert-auto');
  const inertFanout = document.getElementById('inert-fanout');
  const nested = document.getElementById('nested');
  const required = document.getElementById('required');
  const target = document.getElementById('offset-target');
  const transformed = document.getElementById('transformed');
  const hiddenTarget = document.getElementById('hidden-target');
  const preserveChild = document.getElementById('preserve-child');
  const preserve = document.getElementById('preserve');
  const fixedChild = document.getElementById('fixed-child');
  const fixedCb = document.getElementById('fixed-cb');
  nested.click();
  await new Promise((resolve) => setTimeout(resolve, 100));
  return {
    beforeContent: before('p').content,
    beforeDisplay: before('p').display,
    hiddenBeforeContent: before('hidden-before').content,
    hiddenBeforeDisplay: before('hidden-before').display,
    hiddenBeforeVisibility: before('hidden-before').visibility,
    visBeforeVisibility: before('vis').visibility,
    inert: style(inert, 'interactivity'),
    inertChild: style(inertChild, 'interactivity'),
    inertAuto: style(inertAuto, 'interactivity'),
    inertFanout: style(inertFanout, 'interactivity'),
    nestedWillValidate: nested.willValidate,
    nestedDisabledAttribute: nested.disabled,
    nestedMatchesDisabled: nested.matches(':disabled'),
    submitted: window.__submitted,
    requiredWillValidate: required.willValidate,
    requiredCheckValidity: required.checkValidity(),
    requiredValueMissing: required.validity.valueMissing,
    offsetParentIsTransformed: target.offsetParent === transformed,
    offsetTop: target.offsetTop,
    hiddenParentIsNull: hiddenTarget.offsetParent === null,
    hiddenCheckVisibility: hiddenTarget.checkVisibility(),
    hiddenClientRects: hiddenTarget.getClientRects().length,
    preserveParent: preserveChild.offsetParent === preserve,
    fixedParent: fixedChild.offsetParent === fixedCb,
  };
})()";
    let state = evaluate(&mut client, &session, expression);
    assert_eq!(
        state,
        json!({
            "beforeContent": "none",
            "beforeDisplay": "inline",
            "hiddenBeforeContent": "\"x\"",
            "hiddenBeforeDisplay": "none",
            "hiddenBeforeVisibility": "visible",
            "visBeforeVisibility": "hidden",
            "inert": "inert",
            "inertChild": "inert",
            "inertAuto": "inert",
            "inertFanout": "auto",
            "nestedWillValidate": false,
            "nestedDisabledAttribute": false,
            "nestedMatchesDisabled": true,
            "submitted": 0,
            "requiredWillValidate": false,
            "requiredCheckValidity": true,
            "requiredValueMissing": false,
            "offsetParentIsTransformed": true,
            "offsetTop": 5,
            "hiddenParentIsNull": true,
            "hiddenCheckVisibility": false,
            "hiddenClientRects": 0,
            "preserveParent": true,
            "fixedParent": true,
        })
    );
    server.release();
}
