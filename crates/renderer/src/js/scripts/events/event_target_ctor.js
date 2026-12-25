import { Object, TypeError, __tbConstruct } from '../primordials.js';

(function() {
  // https://dom.spec.whatwg.org/#concept-event-relatedtarget — a realm without pointer or focus events has no relatedTarget slots; `ui_events.js` replaces these with the slot-aware versions.
  host.__tbRelatedTargetGet = () => null;
  host.__tbRelatedTargetSet = () => {};

  const Native = globalThis.EventTarget;
  function EventTarget() {
    if (new.target === undefined) {
      throw new TypeError('Class constructor EventTarget cannot be invoked without new');
    }
    return __tbConstruct(Native, arguments, new.target);
  }
  Object.defineProperty(EventTarget, 'prototype', { value: Native.prototype, writable: false, configurable: false });
  Object.defineProperty(Native.prototype, 'constructor', { value: EventTarget, writable: true, configurable: true });
  Object.defineProperty(globalThis, 'EventTarget', { value: EventTarget, writable: true, configurable: true });
})();
