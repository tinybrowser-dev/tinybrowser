import { Object, Symbol, TypeError, __tbApply, __tbSetPrototypeOf } from '../primordials.js';

(function() {
  const customEventData = host.slots.event('tinybrowser.customevent.data', 'detail');
  function CustomEvent(_type) {
    if (new.target === undefined) {
      throw new TypeError('Class constructor CustomEvent cannot be invoked without new');
    }
    const event = __tbApply(host.__tb_new_custom_event, globalThis, arguments);
    // https://webidl.spec.whatwg.org/#interface-object
    if (new.target !== CustomEvent) {
      __tbSetPrototypeOf(event, new.target.prototype);
    }
    // https://dom.spec.whatwg.org/#dictdef-customeventinit
    const init = arguments[1];
    const detail = (init === undefined || init === null) ? null : init.detail;
    customEventData.set(event, { detail: detail === undefined ? null : detail });
    return event;
  }
  const proto = Object.create(globalThis.Event.prototype);
  Object.defineProperty(proto, 'constructor', { value: CustomEvent, writable: true, configurable: true });
  Object.defineProperty(proto, 'detail', {
    get: function() {
      const entry = customEventData.get(this);
      return entry === undefined ? null : entry.detail;
    },
    enumerable: true,
    configurable: true,
  });
  Object.defineProperty(proto, 'initCustomEvent', {
    value: function(type, bubbles, cancelable, detail) {
      if (arguments.length < 1) {
        throw new TypeError('initCustomEvent: at least 1 argument required');
      }
      if (host.__tb_init_custom_event(this, type, bubbles, cancelable)) {
        customEventData.set(this, {
          detail: (arguments.length < 4 || arguments[3] === undefined) ? null : detail,
        });
      }
    },
    writable: true,
    configurable: true,
  });
  // https://webidl.spec.whatwg.org/#dfn-class-string
  Object.defineProperty(proto, Symbol.toStringTag, {
    value: 'CustomEvent', writable: false, enumerable: false, configurable: true,
  });
  Object.defineProperty(CustomEvent, 'prototype', { value: proto, writable: false });
  Object.defineProperty(globalThis, 'CustomEvent', { value: CustomEvent, writable: true, configurable: true });
})();
