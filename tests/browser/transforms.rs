use serde_json::{Value, json};

use crate::fixture::Page;

const BOXES: &[u8] = br#"<!doctype html>
<style>
  body { margin: 0; }
  div { position: absolute; }
  #translate { left: 10px; top: 10px; width: 100px; height: 50px; transform: translate(20px, 30px); }
  #property { left: 10px; top: 100px; width: 100px; height: 50px; translate: 20px 5px; }
  #corner { left: 200px; top: 10px; width: 50px; height: 20px; transform-origin: 0 0; transform: scale(2); }
  #center { left: 400px; top: 100px; width: 100px; height: 50px; scale: 2; }
  #rotate { left: 600px; top: 100px; width: 100px; height: 50px; rotate: 90deg; }
  #outer { left: 0; top: 200px; width: 100px; height: 100px; transform-origin: 0 0; transform: scale(2); }
  #inner { left: 10px; top: 10px; width: 20px; height: 20px; transform: translate(5px, 0); }
  #carrier { left: 300px; top: 250px; width: 100px; height: 100px; transform: translate(50px, 0); }
  #carried { left: 0; top: 0; width: 100px; height: 100px; overflow: hidden; }
  #scrolled { left: 0; top: 60px; width: 40px; height: 40px; }
  #turned { left: 500px; top: 250px; width: 100px; height: 100px; overflow: hidden; rotate: 90deg; }
  #edge { left: 0; top: 80px; width: 20px; height: 20px; }
  #holder { left: 0; top: 450px; width: 100px; height: 100px; transform: translate(30px, 0); }
  #fixed { position: fixed; left: 10px; top: 20px; width: 20px; height: 20px; }
  .tall { left: 0; top: 0; width: 1px; height: 2000px; }
</style>
<div id="translate"></div><div id="property"></div><div id="corner"></div>
<div id="center"></div><div id="rotate"></div>
<div id="outer"><div id="inner"></div></div>
<div id="carrier"><div id="carried"><div id="scrolled"></div><div class="tall"></div></div></div>
<div id="turned"><div id="edge"></div><div class="tall"></div></div>
<div id="holder"><div id="fixed"></div></div>"#;

const HELPERS: &str = "const byId = id => document.getElementById(id); \
     const list = r => [r.x, r.y, r.width, r.height].map(v => Math.round(v * 100) / 100); \
     const rect = id => list(byId(id).getBoundingClientRect()); \
     const hit = id => { const r = byId(id).getBoundingClientRect(); \
         return document.elementFromPoint(r.x + r.width / 2, r.y + r.height / 2).id; };";

fn run(page: &mut Page, body: &str) -> Value {
    page.evaluate(&format!("(() => {{ {HELPERS} {body} }})()"))
}

#[test]
fn client_rects_apply_transforms() {
    let mut page = Page::open("tinybrowser-transform-rects", BOXES);
    for (id, expected) in [
        ("translate", json!([30, 40, 100, 50])),
        ("property", json!([30, 105, 100, 50])),
        ("corner", json!([200, 10, 100, 40])),
        ("center", json!([350, 75, 200, 100])),
        ("rotate", json!([625, 75, 50, 100])),
        ("inner", json!([30, 220, 40, 40])),
    ] {
        assert_eq!(
            run(&mut page, &format!("return rect('{id}')")),
            expected,
            "{id}"
        );
        assert_eq!(run(&mut page, &format!("return hit('{id}')")), json!(id));
        assert_eq!(
            run(
                &mut page,
                &format!("return [...byId('{id}').getClientRects()].map(list)")
            ),
            json!([expected]),
            "{id}"
        );
    }
    assert_eq!(
        run(
            &mut page,
            "const e = byId('corner'); \
             return [e.offsetLeft, e.offsetTop, e.offsetWidth, e.offsetHeight, e.clientWidth, \
                     e.scrollWidth, getComputedStyle(e).width, getComputedStyle(e).left]",
        ),
        json!([200, 10, 50, 20, 50, 50, "50px", "200px"])
    );
}

#[test]
fn transforms_compose_with_scroll_offsets_and_fixed_positioning() {
    let mut page = Page::open("tinybrowser-transform-scroll", BOXES);
    run(
        &mut page,
        "byId('carried').scrollTop = 30; byId('turned').scrollTop = 30; return 0",
    );
    assert_eq!(
        run(&mut page, "return rect('scrolled')"),
        json!([350, 280, 40, 40])
    );
    assert_eq!(run(&mut page, "return hit('scrolled')"), json!("scrolled"));
    assert_eq!(
        run(&mut page, "return rect('turned')"),
        json!([500, 250, 100, 100])
    );
    assert_eq!(
        run(&mut page, "return rect('edge')"),
        json!([530, 250, 20, 20])
    );
    assert_eq!(run(&mut page, "return hit('edge')"), json!("edge"));

    assert_eq!(
        run(&mut page, "return rect('fixed')"),
        json!([40, 470, 20, 20])
    );
    assert_eq!(run(&mut page, "return hit('fixed')"), json!("fixed"));
}

#[test]
fn geometry_utils_convert_through_transforms() {
    let mut page = Page::open("tinybrowser-transform-quads", BOXES);
    assert_eq!(
        run(
            &mut page,
            "const [q] = byId('corner').getBoxQuads(); \
             return [q.p1.x, q.p1.y, q.p3.x, q.p3.y]"
        ),
        json!([200, 10, 300, 50])
    );
    assert_eq!(
        run(
            &mut page,
            "const p = document.body.convertPointFromNode({x: 5, y: 5}, byId('corner')); \
             const b = byId('corner').convertPointFromNode(p, document.body); \
             return [p.x, p.y, b.x, b.y]"
        ),
        json!([210, 20, 5, 5])
    );
}

#[test]
fn text_and_inline_quads_follow_transforms() {
    let mut page = Page::open(
        "tinybrowser-transform-text",
        br#"<!doctype html>
<div id="turned" style="position: absolute; left: 100px; top: 100px; width: 80px; font: 16px/20px monospace; rotate: 180deg">
<span id="words" style="border: 2px solid">alpha bravo charlie delta</span></div>
<div id="plain" style="position: absolute; left: 300px; top: 100px; font: 16px/20px monospace">echo</div>"#,
    );
    let measure = "const text = byId('plain').firstChild; \
         const range = document.createRange(); range.selectNodeContents(text); \
         const q = text.getBoxQuads()[0].getBounds(); \
         return [list(range.getBoundingClientRect()), list(q)]";
    let flat: [[f64; 4]; 2] = serde_json::from_value(run(&mut page, measure)).expect("flat");
    run(
        &mut page,
        "byId('plain').style.transformOrigin = '0 0'; \
         byId('plain').style.transform = 'scale(2)'; return 0",
    );
    let [x, y, width, height] = flat[0];
    let scaled = [
        300.0 + 2.0 * (x - 300.0),
        100.0 + 2.0 * (y - 100.0),
        2.0 * width,
        2.0 * height,
    ];
    let moved: [[f64; 4]; 2] = serde_json::from_value(run(&mut page, measure)).expect("scaled");
    for rect in moved {
        assert!(
            rect.iter().zip(scaled).all(|(a, b)| (a - b).abs() < 0.05),
            "{rect:?} {scaled:?}"
        );
    }
    assert_eq!(
        run(
            &mut page,
            "const text = byId('plain').firstChild; \
             const p = document.body.convertPointFromNode({x: 1, y: 1}, text); \
             const q = text.getBoxQuads()[0]; \
             return [p.x + 8 - q.p1.x, p.y + 8 - q.p1.y].map(Math.round)"
        ),
        json!([2, 2])
    );

    let document = page.call("DOM.getDocument", &json!({}));
    let words = page.call(
        "DOM.querySelector",
        &json!({"nodeId": document["root"]["nodeId"], "selector": "#words"}),
    );
    let model = page.call("DOM.getBoxModel", &json!({"nodeId": words["nodeId"]}));
    let [left, top, width, height]: [f64; 4] =
        serde_json::from_value(run(&mut page, "return rect('words')")).expect("union");
    let (right, bottom) = (left + width, top + height);
    assert_eq!(
        rounded(&model["model"]["border"]),
        [left, top, right, top, right, bottom, left, bottom].map(f64::round)
    );
}

#[test]
fn inline_fragments_apply_the_transforms_of_their_ancestors() {
    let mut page = Page::open(
        "tinybrowser-transform-inline",
        br#"<!doctype html>
<div id="box" style="position: absolute; left: 100px; top: 100px; width: 80px; font: 16px/20px monospace">
<span id="words">alpha bravo charlie delta</span></div>"#,
    );
    let measure = "return [...byId('words').getClientRects()].map(list)";
    let flat = run(&mut page, measure);
    let flat: Vec<[f64; 4]> = serde_json::from_value(flat).expect("rects");
    assert!(flat.len() > 1, "{flat:?}");
    run(
        &mut page,
        "byId('box').style.transformOrigin = '0 0'; \
         byId('box').style.transform = 'translate(10px, 5px) scale(2)'; return 0",
    );
    let moved: Vec<[f64; 4]> =
        serde_json::from_value(run(&mut page, measure)).expect("transformed rects");
    assert_eq!(moved.len(), flat.len());
    for (moved, [x, y, width, height]) in moved.iter().zip(&flat) {
        let expected = [
            110.0 + 2.0 * (x - 100.0),
            105.0 + 2.0 * (y - 100.0),
            2.0 * width,
            2.0 * height,
        ];
        assert!(
            moved
                .iter()
                .zip(expected)
                .all(|(a, b)| (a - b).abs() < 0.05),
            "{moved:?} {expected:?}"
        );
    }
}

const CONTROLS: &[u8] = br#"<!doctype html>
<style>
  body { margin: 0; }
  button, iframe, div { position: absolute; border: 0; padding: 0; margin: 0; }
  #button { left: 0; top: 0; width: 100px; height: 40px; transform-origin: 0 0; transform: translate(300px, 100px) scale(2); }
  #quad { left: 100px; top: 300px; width: 100px; height: 40px; rotate: 90deg; }
  #frame { left: 0; top: 0; width: 200px; height: 100px; transform: translate(400px, 300px) scale(2); }
</style>
<button id="button">go</button><div id="quad"></div>
<iframe id="frame" srcdoc="<body style='margin:0'><button style='position:absolute;left:100px;top:50px;width:60px;height:30px;border:0;padding:0' onclick='parent.framed = [event.offsetX, event.offsetY]'>in</button>"></iframe>
<script>
  globalThis.clicks = [];
  document.getElementById('button').onclick = e => clicks.push([e.offsetX, e.offsetY]);
</script>"#;

fn click_at(page: &mut Page, x: f64, y: f64) {
    let point = json!([x, y]);
    page.mouse_at("mousePressed", &point, 1);
    page.mouse_at("mouseReleased", &point, 1);
}

#[test]
fn protocol_clicks_and_quads_follow_transforms() {
    let mut page = Page::open("tinybrowser-transform-input", CONTROLS);

    click_at(&mut page, 320.0, 110.0);
    assert_eq!(page.evaluate("clicks"), json!([[10, 5]]));

    click_at(&mut page, 520.0, 360.0);
    assert_eq!(page.evaluate("globalThis.framed ?? null"), json!([10, 5]));

    let document = page.call("DOM.getDocument", &json!({}));
    let quad = page.call(
        "DOM.querySelector",
        &json!({"nodeId": document["root"]["nodeId"], "selector": "#quad"}),
    );
    let node = json!({"nodeId": quad["nodeId"]});
    let rotated = [170.0, 270.0, 170.0, 370.0, 130.0, 370.0, 130.0, 270.0];
    assert_eq!(
        rounded(&page.call("DOM.getContentQuads", &node)["quads"][0]),
        rotated
    );
    let model = page.call("DOM.getBoxModel", &node)["model"].clone();
    assert_eq!(rounded(&model["border"]), rotated);
    assert_eq!(
        (&model["width"], &model["height"]),
        (&json!(100), &json!(40))
    );
}

// https://chromedevtools.github.io/devtools-protocol/tot/DOM/#method-getBoxModel
#[test]
fn a_box_model_quad_equals_the_client_rect_exactly() {
    let mut page = Page::open(
        "tinybrowser-quad-precision",
        br#"<!doctype html><style>i { position: absolute; top: -1000px; } body { margin: 0; font-size: 12px; }</style>
<span id="inline"><i>woof</i><b>doggo</b></span>
<div id="block" style="width: 33.337px; height: 10.013px; margin: 1.111px">x</div>"#,
    );
    let document = page.call("DOM.getDocument", &json!({}));
    for id in ["inline", "block"] {
        let node = page.call(
            "DOM.querySelector",
            &json!({"nodeId": document["root"]["nodeId"], "selector": format!("#{id}")}),
        );
        let model = page.call("DOM.getBoxModel", &json!({"nodeId": node["nodeId"]}));
        let rect = run(
            &mut page,
            &format!(
                "const r = byId('{id}').getBoundingClientRect(); \
                 return [r.left, r.top, r.right, r.top, r.right, r.bottom, r.left, r.bottom]"
            ),
        );
        let numbers =
            |value: &Value| serde_json::from_value::<[f64; 8]>(value.clone()).expect("a quad");
        assert_eq!(numbers(&model["model"]["border"]), numbers(&rect), "{id}");
    }
}

fn rounded(numbers: &Value) -> Vec<f64> {
    let numbers: Vec<f64> = serde_json::from_value(numbers.clone()).expect("numbers");
    numbers.into_iter().map(f64::round).collect()
}

#[test]
fn observers_and_scrolling_see_transformed_boxes() {
    let mut page = Page::open(
        "tinybrowser-transform-observers",
        br#"<!doctype html>
<style>
  body { margin: 0; height: 3000px; }
  div { position: absolute; width: 50px; height: 50px; }
  #pulled { left: 0; top: 2000px; transform: translateY(-1900px); }
  #pushed { left: 100px; top: 0; transform: translateY(2000px); }
  #grown { left: 200px; top: 0; scale: 3; }
</style>
<div id="pulled"></div><div id="pushed"></div><div id="grown"></div>"#,
    );
    assert_eq!(
        run(
            &mut page,
            "return new Promise(done => { \
               const seen = {}; \
               new IntersectionObserver(entries => { \
                 for (const e of entries) seen[e.target.id] = e.isIntersecting; \
                 done(seen); \
               }).observe(byId('pulled')); \
             });",
        ),
        json!({"pulled": true})
    );
    assert_eq!(
        run(
            &mut page,
            "return new Promise(done => new ResizeObserver(([e]) => \
               done([e.contentRect.width, e.borderBoxSize[0].inlineSize])).observe(byId('grown')));",
        ),
        json!([50, 50])
    );
    assert_eq!(
        run(
            &mut page,
            "byId('pushed').scrollIntoView(); return [scrollY, rect('pushed')[1]]"
        ),
        json!([2000, 0])
    );
}
