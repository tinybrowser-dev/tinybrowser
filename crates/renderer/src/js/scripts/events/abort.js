import {
  __tbBrand, __tbDefineEnumerableMembers, __tbDefineInterface, __tbHasBrand, __tbIDLSequence,
  __tbIDLUnsignedLongLong,
} from '../bindings.js';
import {
  Object, Symbol, TypeError, __tbArray, __tbConstruct, __tbDefineProperty, __tbPrivateSet,
} from '../primordials.js';

{
  const EventTargetConstructor = globalThis.EventTarget;
  const EventConstructor = globalThis.Event;
  const DOMExceptionConstructor = globalThis.DOMException;
  const LONGEST_TIMEOUT = 2 ** 31 - 1;
  const signalStates = host.slots('abort-state');
  const controllerSignals = host.slots('abort-controller-signal');

  const include = (state, set, value) => {
    if (state[set] === null) state[set] = new __tbPrivateSet();
    state[set].add(value);
  };

  // https://dom.spec.whatwg.org/#interface-AbortSignal
  const create = constructor => {
    const signal = __tbConstruct(EventTargetConstructor, [], constructor);
    signalStates.set(signal, {
      aborted: false,
      reason: undefined,
      algorithms: null,
      dependent: false,
      sources: null,
      dependents: null,
      onabort: null,
    });
    return signal;
  };
  const setReason = (state, reason) => {
    state.aborted = true;
    state.reason = reason;
  };
  // https://dom.spec.whatwg.org/#run-the-abort-steps
  const runAbortSteps = (signal, state) => {
    const algorithms = state.algorithms;
    state.algorithms = null;
    if (algorithms !== null) for (const algorithm of algorithms) algorithm();
    host.__tbDispatchTargetTrusted(signal, new EventConstructor('abort'));
  };
  // https://dom.spec.whatwg.org/#abortsignal-signal-abort
  const abort = (signal, reason) => {
    const state = signalStates.get(signal);
    if (state.aborted) return;
    setReason(state, reason === undefined
      ? new DOMExceptionConstructor('signal is aborted without reason', 'AbortError')
      : reason);
    const aborting = [];
    if (state.dependents !== null) {
      for (const dependent of state.dependents) {
        const dependentState = signalStates.get(dependent);
        if (dependentState.aborted) continue;
        setReason(dependentState, state.reason);
        __tbArray.push(aborting, dependent);
      }
    }
    runAbortSteps(signal, state);
    for (let index = 0; index < aborting.length; index++) {
      runAbortSteps(aborting[index], signalStates.get(aborting[index]));
    }
  };
  // https://dom.spec.whatwg.org/#create-a-dependent-abort-signal
  const createDependent = (constructor, signals) => {
    const result = create(constructor);
    const state = signalStates.get(result);
    for (let index = 0; index < signals.length; index++) {
      const source = signalStates.get(signals[index]);
      if (source.aborted) {
        setReason(state, source.reason);
        return result;
      }
    }
    state.dependent = true;
    const follow = source => {
      include(state, 'sources', source);
      include(signalStates.get(source), 'dependents', result);
    };
    for (let index = 0; index < signals.length; index++) {
      const source = signalStates.get(signals[index]);
      if (!source.dependent) follow(signals[index]);
      else if (source.sources !== null) for (const signal of source.sources) follow(signal);
    }
    return result;
  };
  const toSignal = value => {
    if (!__tbHasBrand(value, signalStates)) throw new TypeError('value is not an AbortSignal');
    return value;
  };

  class AbortSignal extends EventTargetConstructor {
    constructor() {
      throw new TypeError('Illegal constructor');
    }
    // https://dom.spec.whatwg.org/#dom-abortsignal-abort
    static abort(reason) {
      const signal = create(AbortSignal);
      abort(signal, reason);
      return signal;
    }
    // https://dom.spec.whatwg.org/#dom-abortsignal-timeout
    static timeout(milliseconds) {
      if (arguments.length === 0) throw new TypeError('AbortSignal.timeout: insufficient arguments');
      const delay = __tbIDLUnsignedLongLong(milliseconds);
      const signal = create(AbortSignal);
      host.setTimeout(
        () => abort(signal, new DOMExceptionConstructor('The operation timed out.', 'TimeoutError')),
        delay < LONGEST_TIMEOUT ? delay : LONGEST_TIMEOUT,
      );
      return signal;
    }
    // https://dom.spec.whatwg.org/#dom-abortsignal-any
    static any(signals) {
      return createDependent(AbortSignal, __tbIDLSequence(signals, toSignal));
    }
    get aborted() { return __tbBrand(this, signalStates).aborted; }
    get reason() { return __tbBrand(this, signalStates).reason; }
    throwIfAborted() {
      const state = __tbBrand(this, signalStates);
      if (state.aborted) throw state.reason;
    }
    // https://dom.spec.whatwg.org/#dom-abortsignal-onabort
    get onabort() { return __tbBrand(this, signalStates).onabort; }
    set onabort(value) {
      __tbBrand(this, signalStates).onabort =
        typeof value === 'object' || typeof value === 'function' ? value : null;
    }
  }

  // https://dom.spec.whatwg.org/#interface-abortcontroller
  class AbortController {
    constructor() {
      controllerSignals.set(this, create(AbortSignal));
    }
    get signal() { return __tbBrand(this, controllerSignals); }
    abort(reason) { abort(__tbBrand(this, controllerSignals), reason); }
  }

  for (const [name, constructor] of [['AbortSignal', AbortSignal], ['AbortController', AbortController]]) {
    __tbDefineEnumerableMembers(constructor.prototype);
    __tbDefineProperty(constructor.prototype, Symbol.toStringTag, {
      __proto__: null, value: name, configurable: true,
    });
  }
  __tbDefineInterface('AbortSignal', AbortSignal);
  __tbDefineInterface('AbortController', AbortController);
  for (const name of ['abort', 'timeout', 'any']) {
    __tbDefineProperty(AbortSignal, name, { __proto__: null, enumerable: true });
  }

  host.__tbAbort = Object.freeze({
    __proto__: null,
    AbortController,
    AbortSignal,
    create,
    createDependent,
    toSignal,
    stateOf: signal => signalStates.get(signal),
    // https://dom.spec.whatwg.org/#abortsignal-add
    addAlgorithm: (signal, algorithm) => {
      const state = signalStates.get(signal);
      if (!state.aborted) include(state, 'algorithms', algorithm);
    },
    // https://dom.spec.whatwg.org/#abortsignal-remove
    removeAlgorithm: (signal, algorithm) => {
      const { algorithms } = signalStates.get(signal);
      if (algorithms !== null) algorithms.delete(algorithm);
    },
    signalOf: controller => controllerSignals.get(controller),
    setSignal: (controller, signal) => controllerSignals.set(controller, signal),
  });
}
