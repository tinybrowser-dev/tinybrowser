import { __tbIDLLong } from '../bindings.js';
import {
  Map, Number, Object, String, __tbApply, __tbArray, __tbPrivateArray, __tbSetPrototypeOf,
} from '../primordials.js';

host.array = __tbPrivateArray;
host.push = __tbArray.push;
// https://html.spec.whatwg.org/multipage/timers-and-user-prompts.html#dom-settimeout — slot 0 stays unused so the first setTimeout handle is 1, matching Chromium and WPT
host.__tb_timeouts = [null];
__tbSetPrototypeOf(host.__tb_timeouts, null);
host.__tb_intervals = Object.create(null);
host.__tb_fetchCbs = Object.create(null);
host.__tb_fetchSeq = 0;
let __tbTimerNesting = 0;
// https://html.spec.whatwg.org/multipage/canvas.html#dom-canvas-toblob
host.__tbCanvasBlobTask = (callback, blob) => () => {
  __tbApply(callback, undefined, [blob]);
};
// https://html.spec.whatwg.org/multipage/timers-and-user-prompts.html#dom-cleartimeout
globalThis.clearTimeout = function(id = 0) {
  const handle = __tbIDLLong(id);
  if (handle <= 0 || handle >= host.__tb_timeouts.length) return;
  host.__tb_timeouts[handle] = function() {};
  delete host.__tb_intervals[handle];
  host.__cancelTimeout(handle);
};
// https://html.spec.whatwg.org/multipage/timers-and-user-prompts.html#timer-initialisation-steps
const __tbTimer = (handler, ms, args, repeat) => {
  var delay = Math.max(0, Number(ms) | 0);
  var callback;
  var stringOptions = null;
  if (typeof handler === 'function') {
    callback = handler;
  } else {
    callback = String(handler);
    // https://html.spec.whatwg.org/multipage/timers-and-user-prompts.html#timer-initialisation-steps
    stringOptions = host.__tbCurrentScriptFetchOptions();
    // https://html.spec.whatwg.org/multipage/timers-and-user-prompts.html#timer-initialisation-steps
    if (!host.__tbCspAllowsEval(callback)) {
      return 0;
    }
  }
  var id = host.__tb_timeouts.length;
  var nesting;
  function schedule() {
    // https://crbug.com/1108877 — HTML clamps nesting level before incrementing; Chromium increments first
    var timeout = __tbTimerNesting > 5 ? Math.max(4, delay) : delay;
    nesting = __tbTimerNesting + 1;
    host.__scheduleTimeout(id, timeout);
  }
  function tick() {
    var previous = __tbTimerNesting;
    __tbTimerNesting = nesting;
    try {
      if (typeof callback === 'function') {
        __tbApply(callback, globalThis, args);
      } else {
        // https://html.spec.whatwg.org/multipage/timers-and-user-prompts.html#timer-initialisation-steps
        host.__tbTimerEval(
          callback, stringOptions[0], stringOptions[1],
          stringOptions[2], stringOptions[3],
        );
      }
    } finally {
      try {
        if (repeat && host.__tb_intervals[id]) {
          host.__tb_timeouts[id] = tick;
          schedule();
        }
      } finally {
        __tbTimerNesting = previous;
      }
    }
  }
  if (repeat) host.__tb_intervals[id] = true;
  host.__tb_timeouts[id] = tick;
  schedule();
  return id;
};
globalThis.setTimeout = function(handler, ms, ...args) {
  return __tbTimer(handler, ms, args, false);
};
host.setTimeout = globalThis.setTimeout;
globalThis.setInterval = function(handler, ms, ...args) {
  return __tbTimer(handler, ms, args, true);
};
globalThis.clearInterval = globalThis.clearTimeout;
if (typeof globalThis.console === 'undefined') {
  // https://console.spec.whatwg.org/#console-namespace
  // https://chromedevtools.github.io/devtools-protocol/tot/Runtime/#event-consoleAPICalled
  const now = () => host.__tbPerformanceNow();
  // https://console.spec.whatwg.org/#logger
  const emit = (type, parts) => {
    const args = [];
    for (let index = 0; index < parts.length; index++)
      args[index] = host.remoteObject(parts[index]);
    host.__tbConsoleCall(type, host.apply(host.stringify, null, [args]));
  };
  const call = (type) => (...parts) => emit(type, parts);
  // https://console.spec.whatwg.org/#counting
  const counts = new Map();
  // https://console.spec.whatwg.org/#timing
  const timers = new Map();
  const elapsed = (label) => {
    const duration = now() - timers.get(label);
    return `${label}: ${Number(duration.toFixed(3))} ms`;
  };
  const console = {
    log: call('log'), info: call('info'), warn: call('warning'),
    error: call('error'), debug: call('debug'), trace: call('trace'),
    dir: call('dir'), dirxml: call('dirxml'), table: call('table'),
    group: call('startGroup'), groupCollapsed: call('startGroupCollapsed'),
    groupEnd: call('endGroup'),
    // https://console.spec.whatwg.org/#assert
    assert: (condition = false, ...parts) => {
      if (condition) return;
      emit('assert', parts.length === 0 ? ['Assertion failed'] : parts);
    },
    // https://console.spec.whatwg.org/#clear
    clear: () => emit('clear', []),
    // https://console.spec.whatwg.org/#count
    count: (label = 'default') => {
      label = `${label}`;
      const count = (counts.get(label) || 0) + 1;
      counts.set(label, count);
      emit('count', [`${label}: ${count}`]);
    },
    // https://console.spec.whatwg.org/#countreset
    countReset: (label = 'default') => {
      label = `${label}`;
      if (counts.has(label)) counts.set(label, 0);
      else emit('warning', [`Count for '${label}' does not exist`]);
    },
    // https://console.spec.whatwg.org/#time
    time: (label = 'default') => {
      label = `${label}`;
      if (timers.has(label)) emit('warning', [`Timer '${label}' already exists`]);
      else timers.set(label, now());
    },
    // https://console.spec.whatwg.org/#timelog
    timeLog: (label = 'default', ...data) => {
      label = `${label}`;
      if (!timers.has(label)) emit('warning', [`Timer '${label}' does not exist`]);
      else emit('timeLog', [elapsed(label), ...data]);
    },
    // https://console.spec.whatwg.org/#timeend
    timeEnd: (label = 'default') => {
      label = `${label}`;
      if (!timers.has(label)) {
        emit('warning', [`Timer '${label}' does not exist`]);
        return;
      }
      const text = elapsed(label);
      timers.delete(label);
      emit('timeEnd', [text]);
    },
  };
  // https://webidl.spec.whatwg.org/#es-namespaces
  Object.defineProperty(globalThis, 'console', {
    value: console, writable: true, enumerable: false, configurable: true,
  });
}
// https://html.spec.whatwg.org/multipage/dom.html#dom-document-cookie
if (globalThis.document && globalThis.Document) {
  Object.defineProperty(globalThis.Document.prototype, 'cookie', {
    get() {
      if (host.__tbCookieAverse(this)) return '';
      if (host.__tbOpaqueOrigin === true) {
        throw new DOMException(
            'Access to cookie is denied for opaque origin.', 'SecurityError');
      }
      return host.__cookieGet();
    },
    set(v) {
      if (host.__tbCookieAverse(this)) return;
      if (host.__tbOpaqueOrigin === true) {
        throw new DOMException(
            'Access to cookie is denied for opaque origin.', 'SecurityError');
      }
      // https://cookiestore.spec.whatwg.org/#process-cookie-changes
      host.__cookieSet(String(v));
    },
    enumerable: true,
    configurable: true,
  });
}
export const __tbSetTimeout = globalThis.setTimeout;
