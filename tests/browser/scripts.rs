use serde_json::json;

use crate::fixture::{
    PIXEL, Page, Response, TestServer, attach, create_target, evaluate, ok, open_page, poll_until,
    request_target, server, start_daemon,
};

// https://html.spec.whatwg.org/multipage/scripting.html#prepare-the-script-element
// https://url.spec.whatwg.org/#concept-url-blob-entry
const BLOB_SCRIPTS: &str = r#"<!doctype html><body>
<script>
window.log = [];
window.events = {};
window.url = (source, type = 'text/javascript') =>
  URL.createObjectURL(new Blob([source], { type }));
window.note = (name, event) => (events[name] ??= []).push(event.type);
window.tag = (name, attributes) =>
  `<script ${attributes} src="${url(`log.push('${name}')`)}" onload="note('${name}', event)" onerror="note('${name}', event)"><\/script>`;
window.insert = (name, settings = {}, source = `log.push('${name}')`, type = undefined) => {
  const script = document.createElement('script');
  script.onload = script.onerror = event => note(name, event);
  Object.assign(script, settings);
  script.src = url(source, type);
  document.body.append(script);
  return script;
};
document.write(tag('parser deferred', 'defer'));
document.write(tag('parser module', 'type="module"'));
document.write(tag('parser async', 'async'));
document.write(tag('parser blocking', ''));
document.write("<script>log.push('after parser blocking')<\/script>");
</script>
<script>
for (const name of ['ordered first', 'ordered second']) insert(name, { async: false });
insert('async');
insert('module', { type: 'module' });
const imported = url("export default 'imported'");
insert('importing module', { type: 'module' },
  `import value from '${imported}'; log.push(value)`);

for (const [name, settings] of [['revoked after', {}], ['module revoked after', { type: 'module' }]]) {
  URL.revokeObjectURL(insert(name, settings).src);
}
const changed = insert('changed after');
changed.src = url("log.push('the second source')");

for (const [name, type] of [['revoked before', 'text/javascript'], ['module revoked before', 'module']]) {
  const script = document.createElement('script');
  script.type = type;
  script.onload = script.onerror = event => note(name, event);
  script.src = url("log.push('revoked')");
  URL.revokeObjectURL(script.src);
  document.body.append(script);
}
const revoked = url("log.push('revoked')");
URL.revokeObjectURL(revoked);
document.write(`<script src="${revoked}" onerror="note('parser revoked', event)"><\/script>`);
document.write("<script>log.push('after parser revoked')<\/script>");
insert('module without a script type', { type: 'module' }, "log.push('untyped')", 'text/plain');
</script>
"#;

#[test]
fn a_script_runs_from_a_blob_url() {
    let (listener, origin) = server();
    let _server = TestServer::serve_on(
        listener,
        vec![("/", ok("text/html", BLOB_SCRIPTS.as_bytes()))],
    );
    let (_fixture, mut client, session) =
        open_page("tinybrowser-blob-script", &format!("http://{origin}/"));

    let loaded = [
        "async",
        "changed after",
        "importing module",
        "module",
        "module revoked after",
        "ordered first",
        "ordered second",
        "parser async",
        "parser blocking",
        "parser deferred",
        "parser module",
        "revoked after",
    ];
    let failed = [
        "module revoked before",
        "module without a script type",
        "parser revoked",
        "revoked before",
    ];
    let mut expected: serde_json::Map<String, serde_json::Value> = loaded
        .iter()
        .map(|name| ((*name).to_owned(), json!(["load"])))
        .collect();
    expected.extend(
        failed
            .iter()
            .map(|name| ((*name).to_owned(), json!(["error"]))),
    );
    let expected = serde_json::Value::Object(expected);
    poll_until("every load and error event", || {
        (evaluate(&mut client, &session, "events") == expected).then_some(())
    });

    let log: Vec<String> =
        serde_json::from_value(evaluate(&mut client, &session, "log")).expect("the log");
    let position = |entry: &str| {
        log.iter()
            .position(|logged| logged == entry)
            .unwrap_or_else(|| panic!("{entry} ran: {log:?}"))
    };
    assert!(
        position("parser blocking") < position("after parser blocking"),
        "{log:?}"
    );
    assert!(
        position("parser deferred") < position("parser module"),
        "{log:?}"
    );
    assert!(
        position("ordered first") < position("ordered second"),
        "{log:?}"
    );
    assert!(
        position("after parser revoked") < position("parser deferred"),
        "{log:?}"
    );
    for ran in [
        "async",
        "changed after",
        "imported",
        "module",
        "module revoked after",
        "parser async",
        "revoked after",
    ] {
        position(ran);
    }
    assert!(
        !log.iter()
            .any(|entry| ["the second source", "revoked", "untyped"].contains(&entry.as_str())),
        "{log:?}"
    );
}

// https://html.spec.whatwg.org/multipage/webappapis.html#fetch-a-classic-worker-imported-script
#[test]
fn a_worker_imports_a_script_from_a_blob_url() {
    let page = r#"<!doctype html><body>
<script>
const url = (source, type = 'text/javascript') =>
  URL.createObjectURL(new Blob([source], { type }));
const revoked = url('self.ran = "revoked"');
URL.revokeObjectURL(revoked);
const worker = new Worker(url(`
  const outcome = [];
  for (const source of ${JSON.stringify([
    url('self.ran = "imported"'), revoked, url('self.ran = "plain"', 'text/plain')])}) {
    try {
      importScripts(source);
      outcome.push(self.ran);
    } catch (error) {
      outcome.push(error.name);
    }
  }
  postMessage(outcome);
`));
worker.onmessage = event => { window.outcome = event.data; };
</script>
"#;
    let (listener, origin) = server();
    let _server = TestServer::serve_on(listener, vec![("/", ok("text/html", page.as_bytes()))]);
    let (_fixture, mut client, session) =
        open_page("tinybrowser-blob-import", &format!("http://{origin}/"));
    let expected = json!(["imported", "NetworkError", "NetworkError"]);
    poll_until("the worker's imports", || {
        (evaluate(&mut client, &session, "window.outcome") == expected).then_some(())
    });
}

// https://html.spec.whatwg.org/multipage/structured-data.html#structuredserializeinternal
#[test]
fn a_structured_clone_keeps_the_type_of_every_value_whatever_the_page_replaced() {
    let mut page = Page::open("tinybrowser-structured-clone", b"<!doctype html>");
    let copied = page.evaluate(
        "(() => {\
           const source = {\
             date: new Date(5), pattern: /a/gi, map: new Map([['k', new Set([1])]]),\
             bytes: new Uint8Array([1, 2]), error: new RangeError('no'), boxed: Object(3),\
             big: 10n, tagged: { [Symbol.toStringTag]: 'Promise', kept: true } };\
           source.self = source;\
           const copy = structuredClone(source);\
           return [copy.date.getTime(), String(copy.pattern), copy.map.get('k').has(1),\
             copy.bytes[1], copy.error instanceof RangeError, copy.boxed instanceof Number,\
             copy.big === 10n, copy.tagged.kept, copy.self === copy && copy !== source];\
         })()",
    );
    assert_eq!(
        copied,
        json!([5, "/a/gi", true, 2, true, true, true, true, true])
    );
    let refused = page.evaluate(
        "[() => 1, Symbol(), document.body, new Proxy({}, {}), new WeakMap(), Promise.resolve()]\
           .map(value => { try { structuredClone(value); } catch (error) { return error.name; } })",
    );
    assert_eq!(refused, json!(vec!["DataCloneError"; 6]));
}

// https://tc39.es/ecma402/#sec-intl.numberformat.prototype.formattoparts
#[test]
fn a_formatted_number_splits_into_its_parts() {
    let mut page = Page::open("tinybrowser-number-parts", b"<!doctype html>");
    let parts = page.evaluate(
        "const parts = (locale, options, value) => new Intl.NumberFormat(locale, options)\
           .formatToParts(value).map(({ type, value }) => [type, value]);\
         [parts('en-US', { style: 'currency', currency: 'USD' }, -1234.5),\
          parts('en-US', { style: 'currency', currency: 'JPY' }, 5000.4),\
          parts('en-US', { style: 'percent' }, 0.25)]",
    );
    assert_eq!(
        parts,
        json!([
            [
                ["minusSign", "-"],
                ["currency", "$"],
                ["integer", "1"],
                ["group", ","],
                ["integer", "234"],
                ["decimal", "."],
                ["fraction", "50"]
            ],
            [
                ["currency", "¥"],
                ["integer", "5"],
                ["group", ","],
                ["integer", "000"]
            ],
            [["integer", "25"], ["percentSign", "%"]]
        ])
    );
}

const NESTED_WRITES: &str = r#"<!doctype html><body><script>
document.write("<script>document.write('<i>1</i>')<\/script><i>2</i>");
document.write("<i>3</i>");
</script><i>4</i><script>
document.write("<script src=/blocking.js><\/script>");
const added = document.createElement('script');
added.textContent = "document.write('<i>7</i>')";
document.body.append(added);
document.write("<i>8</i>");
</script><i>9</i>"#;

// https://html.spec.whatwg.org/multipage/parsing.html#insertion-point — a script the parser runs writes ahead of what an outer script left unread, and a script added through the DOM writes at the insertion point of the script that added it.
#[test]
fn a_nested_document_write_goes_before_the_rest_of_the_outer_one() {
    let (listener, origin) = server();
    let _server = TestServer::serve_on(
        listener,
        vec![
            ("/", ok("text/html", NESTED_WRITES.as_bytes())),
            (
                "/blocking.js",
                ok(
                    "text/javascript",
                    b"document.write('<i>5</i>'); document.write('<i>6</i>');",
                ),
            ),
        ],
    );
    let (_fixture, mut client, session) =
        open_page("tinybrowser-nested-write", &format!("http://{origin}/"));
    let order = evaluate(
        &mut client,
        &session,
        "new Promise(resolve => {
            const read = () => resolve(Array.from(document.querySelectorAll('i'), i => i.textContent).join(''));
            if (document.readyState === 'complete') read();
            else addEventListener('load', read);
        })",
    );
    assert_eq!(order, "123456789");
}

// https://html.spec.whatwg.org/multipage/scripting.html#prepare-the-script-element
#[test]
fn module_fallbacks_and_template_scripts_never_run() {
    let run = |name: &str| format!("globalThis.ran = (globalThis.ran ?? []).concat('{name}')");
    let server = TestServer::start_with(move |head| {
        match request_target(head) {
        Some("/") => ok(
            "text/html",
            b"<!doctype html><script nomodule src=/fallback.js></script>\
              <script nomodule>globalThis.ran = ['inline fallback']</script>\
              <template><script src=/template.js></script></template>\
              <script nomodule type=module src=/module.js></script>\
              <body><script>const added = document.createElement('script'); added.src = '/added.js'; \
              added.setAttribute('nomodule', ''); document.body.append(added)</script>",
        ),
        Some(path) => ok("text/javascript", run(path).as_bytes()),
        None => Response::not_found(),
    }
    });
    let (_fixture, mut client, session) = open_page(
        "tinybrowser-module-fallback",
        &format!("http://{}/", server.address()),
    );
    assert_eq!(
        evaluate(&mut client, &session, "globalThis.ran"),
        json!(["/module.js"])
    );
    for path in ["/fallback.js", "/template.js", "/added.js"] {
        assert!(!server.requested(path), "{path}");
    }
}

// https://html.spec.whatwg.org/multipage/urls-and-fetching.html#document-base-url
#[test]
fn a_base_element_moves_every_relative_url() {
    let server = TestServer::start_with(|head| match request_target(head) {
        Some("/") => ok(
            "text/html",
            b"<!doctype html><head><base href=/one/><link rel=stylesheet href=sheet.css>\
              <style>p { background-image: url(styled.png) }</style></head>\
              <body><p>x</p><img src=parsed.png>",
        ),
        Some("/one/sheet.css") => ok("text/css", b"body { color: rgb(1, 2, 3) }"),
        Some(_) => ok("image/png", PIXEL),
        _ => Response::not_found(),
    });
    let (_fixture, mut client, session) = open_page(
        "tinybrowser-base-url",
        &format!("http://{}/", server.address()),
    );
    assert_eq!(
        evaluate(
            &mut client,
            &session,
            "(async () => {
                const load = name => new Promise((resolve, reject) => {
                    const image = new Image();
                    image.onload = resolve;
                    image.onerror = reject;
                    image.src = name;
                });
                const base = document.querySelector('base');
                await load('scripted.png');
                base.href = '/two/';
                await load('changed.png');
                base.remove();
                await load('removed.png');
                history.pushState(null, '', '/three/page');
                await load('pushed.png');
                const traversed = new Promise(resolve => addEventListener('popstate', resolve));
                history.back();
                await traversed;
                await load('back.png');
                document.head.prepend(base);
                await load('again.png');
                return [getComputedStyle(document.body).color, document.images[0].naturalWidth];
            })()",
        ),
        json!(["rgb(1, 2, 3)", 1])
    );
    for path in [
        "/one/sheet.css",
        "/one/styled.png",
        "/one/parsed.png",
        "/one/scripted.png",
        "/two/changed.png",
        "/removed.png",
        "/three/pushed.png",
        "/back.png",
        "/two/again.png",
    ] {
        server.wait(path);
    }
}

// https://html.spec.whatwg.org/multipage/scripting.html#prepare-the-script-element
#[test]
fn a_module_script_is_fetched_before_the_style_sheet_arrives() {
    let server = TestServer::start(
        vec![
            (
                "/",
                ok(
                    "text/html",
                    b"<!doctype html><link rel=stylesheet href=/slow.css>\
                      <script defer src=/deferred.js></script>\
                      <script type=module src=/module.js></script><p>x",
                ),
            ),
            ("/slow.css", ok("text/css", b"")),
            (
                "/deferred.js",
                ok("text/javascript", b"globalThis.ran = ['deferred']"),
            ),
            ("/module.js", ok("text/javascript", b"ran.push('module')")),
        ],
        Some("/slow.css"),
    );
    let (_fixture, mut client) = start_daemon("tinybrowser-module-fetch", &[]);
    let target = create_target(&mut client, &format!("http://{}/", server.address()));
    let session = attach(&mut client, &target);
    server.wait("/module.js");
    server.release();
    poll_until("both scripts to run", || {
        (evaluate(&mut client, &session, "globalThis.ran") == json!(["deferred", "module"]))
            .then_some(())
    });
}
