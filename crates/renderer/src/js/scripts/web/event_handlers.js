import {
  Boolean, Object, String, Symbol, TypeError, __tbDefineProperty, __tbSetPrototypeOf,
} from '../primordials.js';

// https://html.spec.whatwg.org/multipage/webappapis.html#event-handlers
const names = host.__tb_handlerNames;
// https://html.spec.whatwg.org/multipage/dom.html#documents
// https://html.spec.whatwg.org/multipage/webappapis.html#event-handlers
// https://w3c.github.io/mathml-core/#dom-mathmlelement
const elementProtos = [
  globalThis.Document.prototype,
  globalThis.HTMLElement.prototype,
  globalThis.SVGElement.prototype,
];
if (globalThis.MathMLElement) elementProtos.push(globalThis.MathMLElement.prototype);
// https://w3c.github.io/pointerevents/#extensions-to-the-globaleventhandlers-mixin
const globalHandlers = globalThis.isSecureContext
  ? names
  : names.filter(name => name !== 'onpointerrawupdate');
// https://webidl.spec.whatwg.org/#LegacyLenientThis
const isLenient = name => name === 'onmouseenter' || name === 'onmouseleave';
host.defer(globalThis, globalHandlers, true, (target, name) => {
  const lenient = isLenient(name);
  __tbDefineProperty(target, name, {
    __proto__: null,
    get() { return lenient && this !== globalThis ? undefined : host.__tbGetWindowHandler(name); },
    set(value) {
      if (lenient && this !== globalThis) return;
      host.__tbSetWindowHandler(name, value);
    },
    enumerable: true, configurable: true,
  });
});
const defineElementHandler = (target, name) => {
  const lenient = isLenient(name);
  __tbDefineProperty(target, name, {
    __proto__: null,
    get() {
      if (lenient && !(this instanceof Node)) return undefined;
      return host.__tbGetNodeHandler(this, name);
    },
    set(value) {
      if (lenient && !(this instanceof Node)) return;
      host.__tbSetNodeHandler(this, name, value);
    },
    enumerable: true, configurable: true,
  });
};
for (const proto of elementProtos) host.defer(proto, globalHandlers, true, defineElementHandler);
// https://html.spec.whatwg.org/multipage/nav-history-apis.html#the-window-object
if (typeof globalThis.Window !== 'function') {
  function Window() {
    throw new TypeError('Illegal constructor');
  }
  // https://html.spec.whatwg.org/multipage/nav-history-apis.html#named-access-on-the-window-object — the named properties object sits between Window.prototype and EventTarget.prototype
  __tbSetPrototypeOf(Window.prototype, Object.getPrototypeOf(globalThis));
  Object.defineProperty(Window, 'prototype', { writable: false });
  __tbSetPrototypeOf(Window, globalThis.EventTarget);
  __tbSetPrototypeOf(globalThis, Window.prototype);
  Object.defineProperty(globalThis, 'Window', {
    value: Window,
    writable: true,
    enumerable: false,
    configurable: true,
  });
  if (typeof Symbol !== 'undefined' && Symbol.toStringTag) {
    delete globalThis[Symbol.toStringTag];
    Object.defineProperty(Window.prototype, Symbol.toStringTag, {
      value: 'Window',
      configurable: true,
    });
  }
}
// https://html.spec.whatwg.org/multipage/interaction.html#contenteditable
Object.defineProperties(globalThis.HTMLElement.prototype, {
  contentEditable: {
    get() {
      const attr = this.getAttribute('contenteditable');
      if (attr === null) return 'inherit';
      const lower = attr.toLowerCase();
      if (lower === '' || lower === 'true') return 'true';
      if (lower === 'false') return 'false';
      if (lower === 'plaintext-only') return 'plaintext-only';
      return 'inherit';
    },
    set(value) {
      const lower = String(value).toLowerCase();
      if (lower === 'inherit') {
        this.removeAttribute('contenteditable');
      } else if (lower === 'true' || lower === 'false' || lower === 'plaintext-only') {
        this.setAttribute('contenteditable', lower);
      } else {
        throw new DOMException(
          `The value provided ('${value}') is not one of 'true', 'false', 'plaintext-only', or 'inherit'.`,
          'SyntaxError',
        );
      }
    },
    enumerable: true,
    configurable: true,
  },
  isContentEditable: {
    get() {
      for (let node = this; node && node.nodeType === 1; node = node.parentElement) {
        const attr = node.getAttribute('contenteditable');
        if (attr === null) continue;
        const lower = attr.toLowerCase();
        if (lower === '' || lower === 'true' || lower === 'plaintext-only') return true;
        if (lower === 'false') return false;
      }
      return false;
    },
    enumerable: true,
    configurable: true,
  },
  // https://html.spec.whatwg.org/multipage/popover.html#the-popover-attribute
  popover: {
    get() {
      const attr = this.getAttribute('popover');
      if (attr === null) return null;
      const lower = attr.toLowerCase();
      if (lower === '' || lower === 'auto') return 'auto';
      if (lower === 'manual') return 'manual';
      return 'manual';
    },
    set(value) {
      if (value === null) this.removeAttribute('popover');
      else this.setAttribute('popover', String(value));
    },
    enumerable: true,
    configurable: true,
  },
  showPopover: {
    value() {},
    writable: true,
    enumerable: true,
    configurable: true,
  },
  hidePopover: {
    value() {},
    writable: true,
    enumerable: true,
    configurable: true,
  },
  togglePopover: {
    value(force) { return Boolean(force); },
    writable: true,
    enumerable: true,
    configurable: true,
  },
});
// https://html.spec.whatwg.org/multipage/webappapis.html#windoweventhandlers
host.defer(globalThis, host.__tb_windowHandlerNames, true, (target, name) => {
  __tbDefineProperty(target, name, {
    __proto__: null,
    get() { return host.__tbGetWindowHandler(name); },
    set(value) { host.__tbSetWindowHandler(name, value); },
    enumerable: true, configurable: true,
  });
});
// https://html.spec.whatwg.org/multipage/dom.html#the-document-object
host.defer(globalThis.Document.prototype, host.__tb_documentHandlerNames, true, (target, name) => {
  // https://html.spec.whatwg.org/multipage/dom.html#the-document-object
  const lenient = name === 'onreadystatechange';
  __tbDefineProperty(target, name, {
    __proto__: null,
    get() {
      if (lenient && !(this instanceof Document)) return undefined;
      return host.__tbGetNodeHandler(this, name);
    },
    set(value) {
      if (lenient && !(this instanceof Document)) return;
      host.__tbSetNodeHandler(this, name, value);
    },
    enumerable: true, configurable: true,
  });
});
// https://dom.spec.whatwg.org/#handler-shadowroot-onslotchange
Object.defineProperty(globalThis.ShadowRoot.prototype, 'onslotchange', {
  get() { return host.__tbGetNodeHandler(this, 'onslotchange'); },
  set(value) { host.__tbSetNodeHandler(this, 'onslotchange', value); },
  enumerable: true, configurable: true,
});
// https://html.spec.whatwg.org/multipage/webappapis.html#window-reflecting-body-element-event-handler-set
// https://html.spec.whatwg.org/multipage/dom.html#body-element-event-handlers
const windowReflecting = [...host.__tb_windowHandlerNames, ...host.__tb_bodyWindowHandlers];
const defineReflectingHandler = (target, name) => {
  __tbDefineProperty(target, name, {
    __proto__: null,
    get() { return host.__tbGetWindowReflectingHandler(this, name); },
    set(value) { host.__tbSetWindowReflectingHandler(this, name, value); },
    enumerable: true, configurable: true,
  });
};
for (const proto of [globalThis.HTMLBodyElement.prototype, globalThis.HTMLFrameSetElement.prototype]) {
  host.defer(proto, windowReflecting, true, defineReflectingHandler);
}
