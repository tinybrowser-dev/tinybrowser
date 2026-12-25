import {
  __tbDefineEnumerableMembers, __tbDefineInterface, __tbIDLDictionary, __tbIDLString,
  __tbIDLUSVString,
} from '../bindings.js';
import {
  Boolean, Symbol, TypeError, __tbApply, __tbArray, __tbAsciiLower, __tbDefineProperty,
  __tbGetOwnPropertyNames, __tbGetPrototypeOf, __tbIsArray, __tbObjectCreate, __tbPrivateSet,
  __tbSetConstructor,
} from '../primordials.js';

// https://html.spec.whatwg.org/multipage/custom-elements.html#the-elementinternals-interface
{
  const customControls = host.slots('tinybrowser.custom-control');
  const controls = host.__tbFormControls;
  const FileInterface = globalThis.File;
  const creationKey = {};

  // https://html.spec.whatwg.org/multipage/custom-elements.html#custom-state-pseudo-class
  class CustomStateSet {
    #element;
    #states = new __tbPrivateSet();
    constructor() {
      if (arguments[0] !== creationKey) throw new TypeError('Illegal constructor');
      this.#element = arguments[1];
    }
    get size() { return this.#states.size; }
    add(state) {
      const value = __tbIDLString(state);
      this.#states.add(value);
      host.__tbSetCustomState(this.#element, value, true);
      return this;
    }
    delete(state) {
      const value = __tbIDLString(state);
      const removed = this.#states.delete(value);
      if (removed) host.__tbSetCustomState(this.#element, value, false);
      return removed;
    }
    clear() {
      for (const value of __tbArray.iterator([...this.#states.values()])) this.delete(value);
    }
    has(state) { return this.#states.has(__tbIDLString(state)); }
    // https://webidl.spec.whatwg.org/#js-setlike
    entries() { return stateIterator(this.#states.values(), value => [value, value]); }
    values() { return stateIterator(this.#states.values(), value => value); }
    forEach(callback, thisArg) {
      if (typeof callback !== 'function') throw new TypeError('callback is not a function');
      for (const value of this.#states.values()) __tbApply(callback, thisArg, [value, value, this]);
    }
  }
  const setIteratorPrototype = __tbGetPrototypeOf(new __tbSetConstructor().values());
  const iteratorSteps = host.slots();
  const stateIteratorPrototype = __tbObjectCreate(__tbGetPrototypeOf(setIteratorPrototype), {
    next: {
      value: function next() {
        const steps = iteratorSteps.get(this);
        if (steps === undefined) throw new TypeError('Illegal invocation');
        const { done, value } = steps.source.next();
        return { value: done ? undefined : steps.result(value), done };
      },
      writable: true, enumerable: true, configurable: true,
    },
    [Symbol.toStringTag]: { value: 'Set Iterator', configurable: true },
  });
  const stateIterator = (source, result) => {
    const iterator = __tbObjectCreate(stateIteratorPrototype);
    iteratorSteps.set(iterator, { source, result });
    return iterator;
  };

  // https://html.spec.whatwg.org/multipage/custom-elements.html#validitystateflags
  const validityFlags = [
    'badInput', 'customError', 'patternMismatch', 'rangeOverflow', 'rangeUnderflow',
    'stepMismatch', 'tooLong', 'tooShort', 'typeMismatch', 'valueMissing',
  ].map(name => [name, Boolean, false]);

  // https://html.spec.whatwg.org/multipage/custom-elements.html#dom-elementinternals-setformvalue
  const submissionValue = value => {
    if (value === null || value === undefined) return null;
    if (value instanceof FileInterface) return value;
    const entries = host.__tbFormDataEntries(value);
    return entries === undefined
      ? __tbIDLUSVString(value)
      : __tbArray.map(entries, entry => [entry[0], entry[1]]);
  };

  // https://dom.spec.whatwg.org/#concept-shadow-including-inclusive-descendant
  const contains = (element, node) => {
    for (let current = node; current !== null; current = current.parentNode ?? current.host ?? null) {
      if (current === element) return true;
    }
    return false;
  };

  class ElementInternals {
    #element;
    #states;
    #validity;
    #labels;
    constructor() {
      if (arguments[0] !== creationKey) throw new TypeError('Illegal constructor');
      this.#element = arguments[1];
    }
    static target(internals) { return internals.#element; }

    // https://html.spec.whatwg.org/multipage/custom-elements.html#form-associated-custom-element
    #control() {
      const control = customControls.get(this.#element);
      if (control === undefined) {
        throw new DOMException('the element is not a form-associated custom element', 'NotSupportedError');
      }
      return control;
    }

    get shadowRoot() { return host.__tbInternalsShadowRoot(this.#element); }

    setFormValue(value) {
      const submission = submissionValue(value);
      if (arguments.length > 1) submissionValue(arguments[1]);
      this.#control().value = submission;
    }

    get form() {
      this.#control();
      return host.__tbFormOwner(this.#element);
    }

    // https://html.spec.whatwg.org/multipage/custom-elements.html#dom-elementinternals-setvalidity
    setValidity(flags = {}, message = undefined, anchor = undefined) {
      const wanted = __tbIDLDictionary(flags, validityFlags);
      const text = message === undefined ? '' : __tbIDLString(message);
      if (anchor !== undefined && !(anchor instanceof HTMLElement)) {
        throw new TypeError('anchor is not an HTMLElement');
      }
      const control = this.#control();
      const suffering = new __tbPrivateSet();
      for (const [name] of validityFlags) if (wanted[name]) suffering.add(name);
      if (suffering.size > 0 && text === '') {
        throw new TypeError('a message is required when a validity flag is true');
      }
      control.flags = suffering;
      host.__tbSetCustomValidity(this.#element, suffering.size > 0 ? text : '');
      if (anchor !== undefined && !contains(this.#element, anchor)) {
        throw new DOMException('anchor is not a descendant of the element', 'NotFoundError');
      }
    }

    get willValidate() {
      this.#control();
      return controls.willValidate(this.#element);
    }

    get validity() {
      this.#control();
      return this.#validity ??= controls.createValidity(this.#element);
    }

    get validationMessage() {
      this.#control();
      return host.__tbCustomValidity(this.#element);
    }

    checkValidity() {
      this.#control();
      return controls.checkValidity(this.#element);
    }

    // https://html.spec.whatwg.org/multipage/form-control-infrastructure.html#report-validity-steps
    reportValidity() {
      this.#control();
      return controls.reportValidity(this.#element);
    }

    get labels() {
      this.#control();
      return this.#labels ??= controls.createLabels(this.#element);
    }

    get states() {
      return this.#states ??= new CustomStateSet(creationKey, this.#element);
    }
  }
  const targetOf = ElementInternals.target;
  delete ElementInternals.target;

  // https://w3c.github.io/aria/#ARIAMixin
  const semantics = host.slots();
  const defineSemantic = (name, attribute) => {
    if (name.endsWith('Element')) {
      return {
        get() { return host.__tbInternalsElement(targetOf(this), attribute); },
        set(value) { host.__tbSetInternalsElement(targetOf(this), attribute, value); },
      };
    }
    if (name.endsWith('Elements')) {
      return {
        get() { return host.__tbInternalsElements(targetOf(this), attribute); },
        set(value) { host.__tbSetInternalsElements(targetOf(this), attribute, value); },
      };
    }
    return {
      get() {
        targetOf(this);
        return semantics.get(this)?.[attribute] ?? null;
      },
      set(value) {
        const text = value === null || value === undefined ? null : __tbIDLString(value);
        host.__tbSetInternalsSemantic(targetOf(this), attribute, text);
        let values = semantics.get(this);
        if (values === undefined) semantics.set(this, values = __tbObjectCreate(null));
        values[attribute] = text;
      },
    };
  };
  for (const name of __tbGetOwnPropertyNames(Element.prototype)) {
    if (name !== 'role' && !name.startsWith('aria')) continue;
    const attribute = name === 'role'
      ? name
      : 'aria-' + __tbAsciiLower(name.slice(4).replace(/Elements?$/, ''));
    __tbDefineProperty(ElementInternals.prototype, name, {
      ...defineSemantic(name, attribute), enumerable: true, configurable: true,
    });
  }

  for (const constructor of [CustomStateSet, ElementInternals]) {
    __tbDefineEnumerableMembers(constructor.prototype);
    __tbDefineProperty(constructor.prototype, Symbol.toStringTag, {
      value: constructor.name, configurable: true,
    });
  }
  __tbDefineInterface('CustomStateSet', CustomStateSet);
  __tbDefineInterface('ElementInternals', ElementInternals);
  // https://webidl.spec.whatwg.org/#js-setlike
  for (const name of ['keys', Symbol.iterator]) {
    __tbDefineProperty(CustomStateSet.prototype, name, {
      value: CustomStateSet.prototype.values,
      writable: true, enumerable: name === 'keys', configurable: true,
    });
  }

  // https://html.spec.whatwg.org/multipage/custom-elements.html#dom-attachinternals
  __tbDefineProperty(HTMLElement.prototype, 'attachInternals', {
    value: { attachInternals() {
      host.__tbClaimInternals(this);
      return new ElementInternals(creationKey, this);
    } }.attachInternals,
    writable: true, enumerable: true, configurable: true,
  });

  // https://html.spec.whatwg.org/multipage/form-control-infrastructure.html#face-entry-construction
  host.__tbCustomFormEntries = (element, name) => {
    const value = customControls.get(element)?.value ?? null;
    if (value === null) return [];
    if (__tbIsArray(value)) {
      const flat = [];
      for (const [key, entry] of value) __tbArray.push(flat, key, entry);
      return flat;
    }
    return name === '' ? [] : [name, value];
  };
}
