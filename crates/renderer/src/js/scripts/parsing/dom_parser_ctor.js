import { __tbBrand } from '../bindings.js';
import { Object } from '../primordials.js';

// https://html.spec.whatwg.org/multipage/dynamic-markup-insertion.html#dom-domparser-parsefromstring
(function() {
  const Native = globalThis.DOMParser;
  const parsers = host.slots('DOMParser');
  class DOMParser {
    constructor() {
      parsers.set(this, new Native());
    }
    parseFromString(source, type) {
      const parser = __tbBrand(this, parsers);
      return parser.parseFromString(source, type);
    }
  }
  Object.defineProperty(globalThis, 'DOMParser', {
    value: DOMParser, writable: true, configurable: true,
  });
})();
