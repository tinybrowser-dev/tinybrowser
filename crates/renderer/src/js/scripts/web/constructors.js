import { __tbDefineInterface } from '../bindings.js';
import { Object, Symbol } from '../primordials.js';

export const __tbEventConstructor = globalThis.Event;
export const __tbEventTargetConstructor = globalThis.EventTarget;
export const { Document, Element, Node, ShadowRoot } = globalThis;
export const __tbDOMException = globalThis.DOMException;
// https://storage.spec.whatwg.org/#quotaexceedederror
export class QuotaExceededError extends __tbDOMException {
  constructor(message = '') {
    super(message, 'QuotaExceededError');
  }
  get requested() { return null; }
  get quota() { return null; }
}
Object.defineProperty(QuotaExceededError.prototype, Symbol.toStringTag, {
  value: 'QuotaExceededError', writable: false, enumerable: false, configurable: true,
});
__tbDefineInterface('QuotaExceededError', QuotaExceededError);
