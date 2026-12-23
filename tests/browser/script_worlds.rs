// https://developer.chrome.com/docs/extensions/develop/concepts/content-scripts#work-in-isolated-worlds

use serde_json::{Value, json};

use crate::fixture::{Fixture, evaluate, open_page};

struct Worlds {
    _fixture: Fixture,
    client: cdp::Client,
    session: String,
    isolated: Value,
}

impl Worlds {
    fn open(prefix: &str) -> Self {
        let (fixture, mut client, session) = open_page(prefix, "about:blank");
        let tree = client
            .call("Page.getFrameTree", &json!({}), Some(&session))
            .expect("frame tree");
        let world = client
            .call(
                "Page.createIsolatedWorld",
                &json!({"frameId": tree["frameTree"]["frame"]["id"], "worldName": "content"}),
                Some(&session),
            )
            .expect("isolated world");
        Self {
            _fixture: fixture,
            client,
            session,
            isolated: world["executionContextId"].clone(),
        }
    }

    fn page(&mut self, expression: &str) -> Value {
        evaluate(&mut self.client, &self.session, expression)
    }

    fn content(&mut self, expression: &str) -> Value {
        self.client
            .call(
                "Runtime.evaluate",
                &json!({
                    "contextId": self.isolated,
                    "expression": expression,
                    "returnByValue": true,
                    "awaitPromise": true,
                }),
                Some(&self.session),
            )
            .expect("evaluate in the isolated world")["result"]["value"]
            .clone()
    }
}

const RECORD: &str = r"
  document.body.innerHTML = '<button id=button>press</button><iframe></iframe>';
  globalThis.seen = [];
  const button = document.getElementById('button');
  const record = read => event => {
    seen.push([event.type, event instanceof Event, event === window.event, ...read(event)]);
  };
  button.addEventListener('click', record(event => [
    event instanceof MouseEvent, event.target === button, event.currentTarget === button,
    event.composedPath().at(-1) === window, event.view === window,
    event.relatedTarget === document.body, event.isTrusted, event.clientX,
  ]));
  button.addEventListener('click', event => event.preventDefault());
  button.addEventListener('custom', record(event => [
    event instanceof CustomEvent, event.detail instanceof Object, event.detail?.list, event.mark,
  ]));
  addEventListener('message', record(event => [
    event instanceof MessageEvent, event.data instanceof Array, event.data,
    event.source === window,
    event.source === document.querySelector('iframe').contentWindow,
  ]));
  addEventListener('popstate', record(event => [event instanceof PopStateEvent, event.state]));
  addEventListener('error', record(() => []));
  addEventListener('unhandledrejection', record(() => []));
  true
";

// https://dom.spec.whatwg.org/#concept-event-listener-inner-invoke
#[test]
fn a_page_event_reaches_a_content_script_through_the_objects_of_its_own_world() {
    let mut worlds = Worlds::open("tinybrowser-world-events");
    assert_eq!(worlds.content(RECORD), json!(true));
    let prevented = worlds.page(
        "(() => {
          const button = document.getElementById('button');
          const click = new MouseEvent('click', {
            view: window, relatedTarget: document.body, clientX: 7, cancelable: true,
          });
          const custom = new CustomEvent('custom', { detail: { list: [1, 2] } });
          custom.mark = 'page';
          button.dispatchEvent(custom);
          button.dispatchEvent(new CustomEvent('custom', { detail: () => {} }));
          return !button.dispatchEvent(click) && click.defaultPrevented;
        })()",
    );
    assert_eq!(prevented, json!(true));
    let _ = worlds.page(
        "(async () => {
          const next = type => new Promise(resolve => {
            addEventListener(type, resolve, { once: true });
          });
          let message = next('message');
          postMessage(['own'], '*');
          await message;
          message = next('message');
          document.querySelector('iframe').contentWindow.eval(\"parent.postMessage(['child'], '*')\");
          await message;
          dispatchEvent(new PopStateEvent('popstate', { state: { page: 1 } }));
          dispatchEvent(new ErrorEvent('error', { error: new Error('page') }));
          const rejection = next('unhandledrejection');
          Promise.reject(new Error('page'));
          await rejection;
        })()",
    );
    assert_eq!(
        worlds.content("seen"),
        json!([
            ["custom", true, true, true, true, [1, 2], null],
            ["custom", true, true, true, false, null, null],
            [
                "click", true, true, true, true, true, true, true, true, false, 7
            ],
            ["message", true, true, true, true, ["own"], true, false],
            ["message", true, true, true, true, ["child"], false, true],
            ["popstate", true, true, true, {"page": 1}],
        ]),
    );
}

// https://dom.spec.whatwg.org/#concept-event-listener-inner-invoke
#[test]
fn a_content_script_event_reaches_the_page_through_the_objects_of_the_page() {
    let mut worlds = Worlds::open("tinybrowser-world-content-events");
    assert_eq!(worlds.page(RECORD), json!(true));
    let prevented = worlds.content(
        "(() => {
          const button = document.getElementById('button');
          button.dispatchEvent(new CustomEvent('custom', { detail: { list: [3] } }));
          const click = new MouseEvent('click', {
            view: window, relatedTarget: document.body, cancelable: true,
          });
          return !button.dispatchEvent(click) && click.defaultPrevented;
        })()",
    );
    assert_eq!(prevented, json!(true));
    assert_eq!(
        worlds.page("seen"),
        json!([
            ["custom", true, true, true, true, [3], null],
            [
                "click", true, true, true, true, true, true, true, true, false, 0
            ],
        ]),
    );
}

// https://html.spec.whatwg.org/multipage/webappapis.html#event-handler-map
#[test]
fn an_event_handler_belongs_to_the_world_that_set_it() {
    let mut worlds = Worlds::open("tinybrowser-world-handlers");
    let _ = worlds.page(
        "document.body.innerHTML = '<button id=button onclick=\"calls.push(`attribute`)\"></button>';
         globalThis.calls = [];
         onmessage = () => calls.push('page');
         true",
    );
    let read = worlds.content(
        "globalThis.calls = [];
         const button = document.getElementById('button');
         const before = [button.onclick, onmessage];
         button.onclick = function (event) {
           calls.push(this === button, event.target === button);
           return false;
         };
         onmessage = event => calls.push(event.data);
         before",
    );
    assert_eq!(read, json!([null, null]));
    assert_eq!(
        worlds.page(
            "(async () => {
              document.getElementById('button').click();
              const message = new Promise(resolve => {
                addEventListener('message', resolve, { once: true });
              });
              postMessage('sent', '*');
              await message;
              return calls;
            })()",
        ),
        json!(["attribute", "page"]),
    );
    assert_eq!(worlds.content("calls"), json!([true, true, "sent"]));
}

// https://html.spec.whatwg.org/multipage/browsing-the-web.html#the-beforeunloadevent-interface
#[test]
fn worlds_share_the_mutable_state_of_an_event() {
    let mut worlds = Worlds::open("tinybrowser-world-state");
    let _ = worlds.content(
        "addEventListener('beforeunload', event => { event.returnValue = 'stay'; }, true); true",
    );
    assert_eq!(
        worlds.page(
            "(() => {
              const event = document.createEvent('BeforeUnloadEvent');
              event.initEvent('beforeunload', false, true);
              event.returnValue = '';
              dispatchEvent(event);
              return event.returnValue;
            })()",
        ),
        json!("stay"),
    );
}
