import {
  Boolean, Object, String, Symbol, __tbDefineProperty, __tbEventEntry,
} from '../primordials.js';
import { __tbIDLLong } from '../bindings.js';
import { __tbDecode, __tbEncode } from './messaging.js';

// https://html.spec.whatwg.org/multipage/nav-history-apis.html#the-history-interface
(function() {
  const initialState = host.__tbHistoryState;
  let currentState = initialState == null ? null : __tbDecode(initialState, Object.create(null));
  // https://html.spec.whatwg.org/multipage/nav-history-apis.html#the-popstateevent-interface
  const popStateData = host.slots.event('tinybrowser.popstateevent.data', 'state');
  const freshPopState = () => ({ state: null, hasUAVisualTransition: false });
  globalThis.PopStateEvent = class PopStateEvent extends Event {
    constructor(type, init) {
      super(type, init);
      popStateData.set(this, {
        state: init == null || init.state === undefined ? null : init.state,
        hasUAVisualTransition: init == null ? false : Boolean(init.hasUAVisualTransition),
      });
    }
    get state() { return __tbEventEntry(this, popStateData, freshPopState).state; }
    get hasUAVisualTransition() {
      return __tbEventEntry(this, popStateData, freshPopState).hasUAVisualTransition;
    }
  };
  for (const name of ['state', 'hasUAVisualTransition']) {
    __tbDefineProperty(globalThis.PopStateEvent.prototype, name, { __proto__: null, enumerable: true });
  }
  __tbDefineProperty(globalThis.PopStateEvent.prototype, Symbol.toStringTag, {
    __proto__: null, value: 'PopStateEvent', writable: false, enumerable: false, configurable: true,
  });
  host.__tbHistoryRestore = function(payload) {
    currentState = payload == null ? null : __tbDecode(payload, Object.create(null));
    return currentState;
  };
  globalThis.history = {
    get length() { return host.__tbHistoryLength(); },
    get state() { return currentState; },
    get scrollRestoration() {
      requireFullyActive();
      return host.__tbHistoryScrollRestoration();
    },
    set scrollRestoration(value) {
      requireFullyActive();
      host.__tbHistorySetScrollRestoration(String(value));
    },
    pushState(data, unused, url) { update(data, url, false); },
    replaceState(data, unused, url) { update(data, url, true); },
    // https://html.spec.whatwg.org/multipage/nav-history-apis.html#delta-traverse
    go(delta = 0) {
      const steps = __tbIDLLong(delta);
      requireFullyActive();
      host.__tbHistoryTraverse(steps);
    },
    back() { this.go(-1); },
    forward() { this.go(1); },
  };
  function requireFullyActive() {
    if (!host.__tbFullyActive()) {
      throw new DOMException('May not use a History object associated with a Document that is not fully active', 'SecurityError');
    }
  }
  function update(data, url, replace) {
    // https://html.spec.whatwg.org/multipage/nav-history-apis.html#shared-history-push/replace-state-steps
    requireFullyActive();
    const serialized = __tbEncode(data, undefined, null).payload;
    let next = String(globalThis.location.href);
    if (url !== undefined && url !== null && String(url) !== '') {
      try {
        next = new URL(String(url), globalThis.document.baseURI).href;
      } catch {
        throw new DOMException('Invalid history URL', 'SecurityError');
      }
    }
    if (replace) host.__tbHistoryReplace(next, serialized);
    else host.__tbHistoryPush(next, serialized);
    currentState = __tbDecode(serialized, Object.create(null));
  }
  Object.defineProperty(globalThis.history, Symbol.toStringTag, { value: 'History' });
})();
