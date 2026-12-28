// https://html.spec.whatwg.org/multipage/custom-elements.html#custom-elements

use serde_json::{Value, json};

use crate::fixture::{Fixture, Page, TestServer, evaluate, ok, open_page, server};

fn open(name: &str, page: &'static [u8]) -> (Fixture, cdp::Client, String) {
    let (listener, address) = server();
    TestServer::serve_on(listener, vec![("/", ok("text/html", page))]);
    open_page(name, &format!("http://localhost:{}/", address.port()))
}

fn evaluate_page(name: &str, page: &'static [u8], script: &str) -> Value {
    let (_fixture, mut client, session) = open(name, page);
    evaluate(&mut client, &session, script)
}

// https://html.spec.whatwg.org/multipage/custom-elements.html#scoped-custom-element-registries
#[test]
fn scoped_registries_give_one_name_a_class_per_shadow_root() {
    assert_eq!(
        evaluate_page(
            "tinybrowser-scoped-registry",
            b"<!doctype html><body><a-a></a-a>",
            "(() => {
                class Global extends HTMLElement {}
                class Scoped extends HTMLElement {}
                customElements.define('a-a', Global);
                const registry = new CustomElementRegistry();
                registry.define('a-a', Scoped);
                const host = document.body.appendChild(document.createElement('div'));
                const root = host.attachShadow({ mode: 'open', customElementRegistry: registry });
                root.innerHTML = '<a-a><a-a></a-a></a-a>';
                const [outer, inner] = root.querySelectorAll('a-a');
                document.body.append(outer);
                return [
                    document.querySelector('a-a').constructor === Global,
                    outer instanceof Scoped && inner instanceof Scoped,
                    root.customElementRegistry === registry,
                    outer.customElementRegistry === registry,
                    document.customElementRegistry === customElements,
                    document.createElement('a-a', { customElementRegistry: registry })
                        instanceof Scoped,
                ];
            })()",
        ),
        json!([true, true, true, true, true, true])
    );
}

// https://html.spec.whatwg.org/multipage/custom-elements.html#dom-customelementregistry-initialize
#[test]
fn an_element_without_a_registry_waits_until_one_adopts_it() {
    assert_eq!(
        evaluate_page(
            "tinybrowser-null-registry",
            b"<!doctype html><div id=host><template shadowrootmode=open shadowrootcustomelementregistry><a-a></a-a></template></div>",
            "(() => {
                class Global extends HTMLElement {}
                class Scoped extends HTMLElement {}
                customElements.define('a-a', Global);
                const element = document.getElementById('host').shadowRoot.firstElementChild;
                const before = [element.customElementRegistry, element.matches(':defined')];
                const registry = new CustomElementRegistry();
                registry.define('a-a', Scoped);
                registry.initialize(element.getRootNode());
                return [...before, element instanceof Scoped, element.matches(':defined')];
            })()",
        ),
        json!([null, false, true, true])
    );
}

// https://html.spec.whatwg.org/multipage/custom-elements.html#customized-built-in-element
#[test]
fn a_built_in_element_with_an_is_value_becomes_the_custom_class() {
    assert_eq!(
        evaluate_page(
            "tinybrowser-customized-built-in",
            b"<!doctype html><button is=x-btn id=parsed>go</button>\
              <script>class XBtn extends HTMLButtonElement {\
              static observedAttributes = ['title'];\
              attributeChangedCallback(name, before, value) { this.seen = value; }\
              }\
              customElements.define('x-btn', XBtn, { extends: 'button' })</script>\
              <button is=x-btn id=late></button>",
            "(() => {
                const created = document.createElement('button', { is: 'x-btn' });
                const made = new XBtn();
                made.title = 'hi';
                const { parsed, late } = window;
                return [
                    [parsed, late, created, made, parsed.cloneNode()]
                        .every(e => e instanceof XBtn && e.localName === 'button'),
                    made.seen,
                    created.outerHTML,
                    document.createElement('x-btn') instanceof XBtn,
                    parsed.matches(':defined'),
                ];
            })()",
        ),
        json!([true, "hi", "<button is=\"x-btn\"></button>", false, true])
    );
}

// https://html.spec.whatwg.org/multipage/parsing.html#create-an-element-for-the-token
#[test]
fn the_parser_runs_microtasks_before_it_constructs_an_element() {
    assert_eq!(
        evaluate_page(
            "tinybrowser-parser-constructor",
            b"<!doctype html><body><script>
                window.log = [];
                customElements.define('a-a', class extends HTMLElement {
                    constructor() {
                        super();
                        log.push(`constructor ${this.attributes.length} ${this.parentNode}`);
                    }
                    static observedAttributes = ['x'];
                    attributeChangedCallback(name, old, value) {
                        log.push(`${name}=${value} ${this.parentNode}`);
                    }
                    connectedCallback() { log.push(`connected ${this.parentNode.localName}`); }
                });
                new MutationObserver(records => {
                    for (const record of records) {
                        for (const node of record.addedNodes) log.push(`added ${node.nodeName}`);
                    }
                }).observe(document.body, { childList: true, subtree: true });
            </script><b><a-a x=1></a-a></b>",
            "log",
        ),
        json!([
            "added B",
            "constructor 0 null",
            "x=1 null",
            "connected b",
            "added A-A"
        ])
    );
}

// https://html.spec.whatwg.org/multipage/parsing.html#insert-an-element-at-the-adjusted-insertion-location
#[test]
fn the_parser_drops_an_insertion_that_would_make_a_cycle() {
    assert_eq!(
        evaluate_page(
            "tinybrowser-parser-cycle",
            b"<!doctype html><body><div id=ca><b><p id=fb><script>
                window.fb = document.getElementById('fb');
                window.ca = document.getElementById('ca');
                document.body.append(fb);
                fb.append(ca);
            </script></b></div>",
            "[document.body.childElementCount, fb.isConnected, ca.isConnected, fb.contains(ca),
                document.readyState]",
        ),
        json!([0, false, false, true, "complete"])
    );
}

// https://html.spec.whatwg.org/multipage/parsing.html#insert-an-element-at-the-adjusted-insertion-location
#[test]
fn the_parser_leaves_an_element_where_its_own_reaction_put_it() {
    assert_eq!(
        evaluate_page(
            "tinybrowser-parser-parent",
            b"<!doctype html><script>
                customElements.define('a-a', class extends HTMLElement {
                    static observedAttributes = ['x'];
                    attributeChangedCallback() { document.head.append(this); }
                });
            </script><body><a-a x=1><p>y</p></a-a>",
            "[document.head.lastChild.outerHTML, document.body.childElementCount]",
        ),
        json!(["<a-a x=\"1\"><p>y</p></a-a>", 0])
    );
}

// https://html.spec.whatwg.org/multipage/semantics-other.html#selector-defined
#[test]
fn a_state_set_by_script_restyles_its_element() {
    assert_eq!(
        evaluate_page(
            "tinybrowser-state-restyle",
            b"<!doctype html><style>
                * { color: rgb(1, 1, 1) }
                :checked, :indeterminate, :not(:defined) { color: rgb(2, 2, 2) }
            </style><input id=a type=checkbox><input id=b type=checkbox><a-a id=c></a-a>",
            "(() => {
                const colors = () => ['a', 'b', 'c'].map(
                    id => getComputedStyle(document.getElementById(id)).color);
                const before = colors();
                document.getElementById('a').checked = true;
                document.getElementById('b').indeterminate = true;
                customElements.define('a-a', class extends HTMLElement {});
                return [before, colors()];
            })()",
        ),
        json!([
            ["rgb(1, 1, 1)", "rgb(1, 1, 1)", "rgb(2, 2, 2)"],
            ["rgb(2, 2, 2)", "rgb(2, 2, 2)", "rgb(1, 1, 1)"]
        ])
    );
}

// https://html.spec.whatwg.org/multipage/custom-elements.html#cereactions
#[test]
fn unsafe_markup_methods_run_reactions_before_they_return() {
    assert_eq!(
        evaluate_page(
            "tinybrowser-unsafe-reactions",
            b"<!doctype html><body><div id=box></div>",
            "(() => {
                const log = [];
                customElements.define('a-a', class extends HTMLElement {
                    connectedCallback() { log.push('connected'); }
                    disconnectedCallback() { log.push('disconnected'); }
                });
                const box = document.getElementById('box');
                box.setHTMLUnsafe('<a-a></a-a>');
                log.push('set');
                box.setHTMLUnsafe('');
                log.push('cleared');
                return log;
            })()",
        ),
        json!(["connected", "set", "disconnected", "cleared"])
    );
}

// https://dom.spec.whatwg.org/#concept-node-replace-all
#[test]
fn replacing_markup_disconnects_the_old_elements_before_it_builds_the_new_ones() {
    assert_eq!(
        evaluate_page(
            "tinybrowser-replace-reactions",
            b"<!doctype html><body><div id=box></div>",
            "(() => {
                let log = [];
                customElements.define('a-a', class extends HTMLElement {
                    constructor() { super(); log.push('constructed'); }
                    connectedCallback() { log.push('connected'); }
                    disconnectedCallback() { log.push('disconnected'); }
                });
                const box = document.getElementById('box');
                return [
                    () => box.setHTMLUnsafe('<a-a></a-a>'),
                    () => { box.innerHTML = '<a-a></a-a>'; },
                    () => { box.firstChild.outerHTML = '<a-a></a-a>'; },
                    () => box.firstChild.replaceWithHTMLUnsafe('<a-a></a-a>'),
                ].map(replace => {
                    box.replaceChildren(document.createElement('a-a'));
                    log = [];
                    replace();
                    return log.join();
                });
            })()",
        ),
        json!(vec!["disconnected,constructed,connected"; 4])
    );
}

// https://html.spec.whatwg.org/multipage/parsing.html#create-an-element-for-the-token — an element whose definition the parser already knows fills its shadow tree before it is inserted
// https://html.spec.whatwg.org/multipage/semantics.html#the-style-element
#[test]
fn a_style_applies_in_the_shadow_tree_of_a_parsed_custom_element() {
    let mut page = Page::open(
        "tinybrowser-parsed-shadow-style",
        b"<!doctype html><script>\
        customElements.define('x-box', class extends HTMLElement {\
            constructor() {\
                super();\
                const template = document.getElementById('template');\
                this.attachShadow({ mode: 'open' }).append(template.content.cloneNode(true));\
            }\
        });\
        </script><body>\
        <template id=template><style>div { height: 50px }</style><div></div></template>\
        <x-box></x-box>\
        <table><x-box></x-box></table>",
    );
    assert_eq!(
        page.evaluate(
            "Array.from(document.querySelectorAll('x-box'), box => \
             getComputedStyle(box.shadowRoot.querySelector('div')).height).join()"
        ),
        json!("50px,50px")
    );
}
