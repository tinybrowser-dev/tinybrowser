// https://webidl.spec.whatwg.org/#define-the-global-property-references

use serde_json::{Value, json};

use crate::fixture::{Fixture, TestServer, evaluate, ok, open_page, server};

const INSPECT: &str = r"
function inspect() {
  const { getOwnPropertyDescriptor, getOwnPropertyNames, keys } = Object;
  const shape = () => [getOwnPropertyNames(globalThis).sort(), keys(globalThis).sort()];
  const before = shape();
  const replaced = [];
  const poison = () => { throw new Error('deferred code called a replaced built-in'); };
  const replace = (object, names) => {
    for (const name of names) {
      replaced.push([object, name, getOwnPropertyDescriptor(object, name)]);
      object[name] = poison;
    }
  };
  replace(Object, ['create', 'defineProperty', 'defineProperties', 'freeze', 'assign', 'entries',
    'fromEntries', 'getOwnPropertyDescriptor', 'getPrototypeOf', 'setPrototypeOf']);
  replace(Reflect, ['apply', 'construct', 'defineProperty', 'ownKeys']);
  replace(globalThis, ['DOMException', 'Error', 'Event', 'EventTarget', 'Map', 'Promise', 'Set',
    'TypeError', 'WeakMap', 'WeakSet', 'queueMicrotask', 'setTimeout']);
  const failures = [];
  for (const name of before[0]) {
    try {
      const descriptor = getOwnPropertyDescriptor(globalThis, name);
      const enumerable = before[1].includes(name);
      if (descriptor === undefined || descriptor.enumerable !== enumerable) failures.push(name);
      else if (descriptor.get !== undefined) descriptor.get.call(globalThis);
      else if (descriptor.value === undefined && name !== 'undefined') failures.push(name);
    } catch (error) {
      failures.push(`${name}: ${error}`);
    }
  }
  const define = replaced[1][2].value;
  for (const [object, name, descriptor] of replaced) define(object, name, descriptor);
  const after = shape();
  const changes = [0, 1].flatMap(index => [
    ...before[index].filter(name => !after[index].includes(name)).map(name => `-${name}`),
    ...after[index].filter(name => !before[index].includes(name)).map(name => `+${name}`),
  ]);
  return { failures, changes };
}
";

const USE: &str = r"
async function use() {
  const text = stream => new Response(stream).text();
  const packed = new Blob(['packed']).stream().pipeThrough(new CompressionStream('gzip'));
  const digest = await crypto.subtle.digest('SHA-256', new Uint8Array(3));
  const opened = indexedDB.open('deferred');
  const database = await new Promise((resolve, reject) => {
    opened.onsuccess = () => resolve(opened.result);
    opened.onerror = () => reject(opened.error);
  });
  const url = new URLPattern({ pathname: '/:name' }).exec('https://example.test/value');
  const request = new XMLHttpRequest();
  return [
    await text(packed.pipeThrough(new DecompressionStream('gzip'))),
    digest.byteLength,
    database.name,
    url.pathname.groups.name,
    request instanceof EventTarget && request.readyState,
    new WebAssembly.Memory({ initial: 1 }).buffer.byteLength,
    WebSocket.CONNECTING,
  ];
}
";

fn blank_page() -> (Fixture, cdp::Client, String) {
    let (listener, address) = server();
    TestServer::serve_on(
        listener,
        vec![("/", ok("text/html", b"<!doctype html><body>page"))],
    );
    open_page(
        "tinybrowser-deferred-globals",
        &format!("http://localhost:{}/", address.port()),
    )
}

fn evaluate_in_new_world(
    client: &mut cdp::Client,
    session: &str,
    name: &str,
    script: &str,
) -> Value {
    let tree = client
        .call("Page.getFrameTree", &json!({}), Some(session))
        .expect("frame tree");
    let world = client
        .call(
            "Page.createIsolatedWorld",
            &json!({"frameId": tree["frameTree"]["frame"]["id"], "worldName": name}),
            Some(session),
        )
        .expect("isolated world");
    let answer = client
        .call(
            "Runtime.evaluate",
            &json!({
                "contextId": world["executionContextId"],
                "expression": script,
                "returnByValue": true,
            }),
            Some(session),
        )
        .expect("evaluate in the isolated world");
    assert!(answer["exceptionDetails"].is_null(), "{script}: {answer}");
    answer["result"]["value"].clone()
}

fn used() -> Value {
    json!(["packed", 32, "deferred", "value", 0, 65536, 0])
}

#[test]
fn a_window_defines_the_same_globals_after_their_first_use() {
    let (_fixture, mut client, session) = blank_page();
    let script = format!("{INSPECT}{USE}(async () => [inspect(), await use()])()");
    assert_eq!(
        evaluate(&mut client, &session, &script),
        json!([{"failures": [], "changes": []}, used()])
    );
}

#[test]
fn a_worker_defines_the_same_globals_after_their_first_use() {
    let (_fixture, mut client, session) = blank_page();
    let worker = format!(
        "{INSPECT}{USE}(async () => postMessage([inspect(), await use()]))().catch(error => postMessage(String(error)));"
    );
    let script = format!(
        "new Promise(resolve => {{
          const worker = new Worker(URL.createObjectURL(new Blob([{worker:?}])));
          worker.onmessage = event => resolve(event.data);
          worker.onerror = event => resolve(event.message);
        }})"
    );
    assert_eq!(
        evaluate(&mut client, &session, &script),
        json!([{"failures": [], "changes": []}, used()])
    );
}

// https://html.spec.whatwg.org/multipage/webappapis.html#event-handler-idl-attributes
#[test]
fn event_handler_attributes_work_before_anything_else_touches_them() {
    let (_fixture, mut client, session) = blank_page();
    let script = r"(() => {
      const listed = Object.keys(HTMLElement.prototype).includes('onclick') && 'onclick' in window;
      const calls = [];
      document.body.onclick = () => calls.push('body');
      window.onclick = () => calls.push('window');
      document.onclick = () => calls.push('document');
      document.body.click();
      const { get, set, enumerable } =
        Object.getOwnPropertyDescriptor(HTMLElement.prototype, 'onclick');
      return [listed, calls, typeof get, typeof set, enumerable, document.body.onfocus];
    })()";
    let expected = json!([
        true,
        ["body", "document", "window"],
        "function",
        "function",
        true,
        null
    ]);
    assert_eq!(evaluate(&mut client, &session, script), expected);

    assert_eq!(
        evaluate_in_new_world(&mut client, &session, "utility", script),
        expected
    );
}

// https://chromedevtools.github.io/devtools-protocol/tot/Page/#method-createIsolatedWorld
#[test]
fn an_isolated_world_defines_every_global_before_its_first_use() {
    let (_fixture, mut client, session) = blank_page();
    let names = r"(() => {
      const names = () => Object.getOwnPropertyNames(globalThis);
      const before = names();
      globalThis.fetch;
      const after = names();
      return [
        after.filter(name => !before.includes(name)),
        before.filter(name => !after.includes(name)),
      ];
    })()";
    assert_eq!(
        evaluate_in_new_world(&mut client, &session, "names", names),
        json!([[], []])
    );
    let first_uses = [
        ("performance.now() >= 0", json!(true)),
        ("typeof crypto.subtle", json!("object")),
        ("typeof indexedDB.open", json!("function")),
        ("typeof cookieStore.get", json!("function")),
        ("new WebSocket('ws://localhost:1/').readyState", json!(0)),
        ("new XMLHttpRequest().readyState", json!(0)),
        ("typeof new ReadableStream().getReader", json!("function")),
        ("typeof navigator.geolocation", json!("object")),
        ("window.top === window && parent === self", json!(true)),
        (
            "localStorage.setItem('entry', 'value'); localStorage.entry",
            json!("value"),
        ),
        ("name = 'renamed'; window.name", json!("renamed")),
        (
            "window.length === 0 && window[0] === undefined",
            json!(true),
        ),
        (
            "delete window.performance; 'performance' in window",
            json!(false),
        ),
    ];
    for (index, (script, expected)) in first_uses.into_iter().enumerate() {
        assert_eq!(
            evaluate_in_new_world(&mut client, &session, &format!("world {index}"), script),
            expected,
            "{script}"
        );
    }
}

// https://html.spec.whatwg.org/multipage/workers.html#the-workerglobalscope-common-interface
#[test]
fn a_worker_exposes_no_window_members() {
    let (_fixture, mut client, session) = blank_page();
    let script = r"new Promise(resolve => {
      const names = ['0', 'length', 'parent', 'top', 'open', 'opener', 'window', 'frameElement',
        'localStorage', 'sessionStorage', 'Storage', 'StorageEvent'];
      const source = `postMessage(${JSON.stringify(names)}.filter(name => name in globalThis))`;
      const worker = new Worker(URL.createObjectURL(new Blob([source])));
      worker.onmessage = event => resolve(event.data);
      worker.onerror = event => resolve(event.message);
    })";
    assert_eq!(evaluate(&mut client, &session, script), json!([]));
}

// https://w3c.github.io/performance-timeline/#performance-entry-buffer-map
#[test]
fn the_timeline_holds_what_ended_before_script_first_reads_it() {
    let (listener, address) = server();
    TestServer::serve_on(
        listener,
        vec![
            (
                "/",
                ok(
                    "text/html",
                    b"<!doctype html><script src='/first.js'></script><iframe src='/frame'></iframe>",
                ),
            ),
            ("/first.js", ok("text/javascript", b"")),
            (
                "/frame",
                ok("text/html", b"<!doctype html><link rel=stylesheet href='/frame.css'>"),
            ),
            ("/frame.css", ok("text/css", b"p { color: red }")),
        ],
    );
    let (_fixture, mut client, session) = open_page(
        "tinybrowser-deferred-timeline",
        &format!("http://localhost:{}/", address.port()),
    );
    let script = r"new Promise(resolve => {
      const read = ({ performance, document }) => {
        const [navigation] = performance.getEntriesByType('navigation');
        return [
          performance.getEntriesByType('resource').map(entry =>
            [new URL(entry.name).pathname, entry.initiatorType, entry.duration > 0]),
          new URL(navigation.name).pathname,
          navigation.loadEventEnd > 0 && navigation.loadEventEnd <= performance.now(),
          Math.abs(performance.timeOrigin + performance.now() - Date.now()) < 1000,
        ];
      };
      const report = () => setTimeout(() => resolve([read(window), read(frames[0])]));
      if (document.readyState === 'complete') report();
      else addEventListener('load', report);
    })";
    assert_eq!(
        evaluate(&mut client, &session, script),
        json!([
            [
                [["/first.js", "script", true], ["/frame", "iframe", true]],
                "/",
                true,
                true
            ],
            [[["/frame.css", "link", true]], "/frame", true, true],
        ])
    );
}
