import { __tbCheckWindowReceiver, __tbWindowData } from '../bindings.js';
import {
  Array, Number, Object, Proxy, Reflect, String, Symbol, TypeError, __tbApply, __tbArray,
  __tbDefineProperty, __tbGetPrototypeOf, __tbObjectCreate, __tbObjectPrototype, __tbOwnKeys,
  __tbPrivateMap, __tbPrivateSet, __tbStringCtor,
} from '../primordials.js';
import {
  __tbMessageEventConstructor, __tbPayloadVersion, __tbMaterializePorts, __tbFirePortCloses,
  __tbDiscardPorts, __tbEncode, __tbDecode,
} from './messaging.js';

const __tbFrameId = host.__tb_frameId;
const __tbDeleteProperty = Reflect.deleteProperty;
// https://html.spec.whatwg.org/multipage/nav-history-apis.html#window
const __tbFrameProxies = Object.create(null);
let __tbWindowReplaced = false;
// https://html.spec.whatwg.org/multipage/window-object.html#the-windowproxy-exotic-object
// https://html.spec.whatwg.org/multipage/window-object.html#windowproxy-getownproperty
const __tbFrameNamedChild = (frame, name) => {
  const count = host.__tbFrameChildCount(frame);
  for (let index = 0; index < count; index += 1) {
    const child = host.__tbFrameChild(frame, index);
    if (child != null && host.__tbFrameName(child) === name) return child;
  }
  return null;
};
// https://html.spec.whatwg.org/multipage/window-object.html#windowproxy-getownproperty — an array index property name
const __tbFrameIndex = property => {
  if (typeof property !== 'string') return null;
  const index = Number(property) >>> 0;
  return __tbStringCtor(index) === property && index !== 4294967295 ? index : null;
};
const __tbCrossOriginLocations = host.slots('tinybrowser.location.cross-origin');
const __tbFrameProxy = frame => {
  if (frame == null) return undefined;
  if (frame === __tbFrameId && !__tbWindowReplaced) return globalThis;
  if (__tbFrameProxies[frame] !== undefined) return __tbFrameProxies[frame];
  let proxy;
  const crossOrigin = () => {
    throw new globalThis.DOMException('Blocked a frame from accessing a cross-origin frame.', 'SecurityError');
  };
  const crossOriginNoop = function() {};
  // https://html.spec.whatwg.org/multipage/browsers.html#crossoriginproperties-(-o-) — only `replace` and the `href` setter of a cross-origin Location can be reached
  const crossOriginLocation = () => cachedMember('crossOriginLocation', 'frame', () => {
    const replace = function replace(url) {
      if (arguments.length === 0) {
        throw new TypeError("Failed to execute 'replace' on 'Location': 1 argument required, but only 0 present.");
      }
      host.__tbFrameSetLocation(frame, url);
    };
    const setHref = value => { host.__tbFrameSetLocation(frame, value); };
    const symbols = [Symbol.toStringTag, Symbol.hasInstance, Symbol.isConcatSpreadable];
    // https://html.spec.whatwg.org/multipage/browsers.html#crossorigingetownpropertyhelper-(-o,-p-)
    // https://html.spec.whatwg.org/multipage/browsers.html#crossoriginpropertyfallback-(-p-)
    const describe = property => {
      switch (property) {
        case 'href':
          return { get: undefined, set: setHref, enumerable: false, configurable: true };
        case 'replace':
          return { value: replace, writable: false, enumerable: false, configurable: true };
        case 'then': case Symbol.toStringTag: case Symbol.hasInstance: case Symbol.isConcatSpreadable:
          return { value: undefined, writable: false, enumerable: false, configurable: true };
      }
      return crossOrigin();
    };
    const location = new Proxy(__tbObjectCreate(null), {
      get(target, property) {
        if (property === 'href') crossOrigin();
        return describe(property).value;
      },
      set(target, property, value) {
        if (property !== 'href') crossOrigin();
        setHref(value);
        return true;
      },
      has(target, property) {
        describe(property);
        return true;
      },
      getOwnPropertyDescriptor(target, property) { return describe(property); },
      defineProperty: crossOrigin,
      deleteProperty: crossOrigin,
      getPrototypeOf() { return null; },
      setPrototypeOf(target, prototype) { return prototype === null; },
      preventExtensions() { return false; },
      ownKeys() { return ['href', 'replace', 'then', ...symbols]; },
    });
    __tbCrossOriginLocations.set(location, true);
    return location;
  });
  const postMessage = function(message, targetOrigin, transfer) {
    try {
      return __tbPostMessage(frame, arguments.length, message, targetOrigin, transfer);
    } catch (error) {
      if (error instanceof globalThis.DOMException) {
        const global = host.__tbFrameGlobal(frame);
        const constructor = global == null ? undefined : global.DOMException;
        if (typeof constructor === 'function' && error.constructor !== constructor) {
          throw new constructor(error.message, error.name);
        }
      }
      throw error;
    }
  };
  const proxyCache = __tbObjectCreate(null);
  const cachedMember = (key, targetGlobal, make) => {
    const entry = proxyCache[key];
    if (entry !== undefined && entry.global === targetGlobal) return entry.fn;
    const fn = make();
    proxyCache[key] = { global: targetGlobal, fn };
    return fn;
  };
  // https://dom.spec.whatwg.org/#interface-eventtarget
  // https://html.spec.whatwg.org/multipage/window-object.html#the-windowproxy-exotic-object
  const eventTargetMethod = (key, hostName) => cachedMember(key, 'frame', () =>
    function() {
      return __tbApply(host[hostName], undefined, [frame, ...arguments]);
    });
  const handler = {
    get(target, property) {
      // https://html.spec.whatwg.org/multipage/browsers.html#crossoriginproperties-(-o-
      switch (property) {
        case 'postMessage':
          return postMessage;
        case 'parent': {
          const parent = host.__tbFrameParent(frame);
          return parent == null ? proxy : __tbFrameProxy(parent);
        }
        case 'top': {
          const top = host.__tbFrameTop(frame);
          return top == null || top === frame ? proxy : __tbFrameProxy(top);
        }
        case 'window': case 'self': case 'frames': return proxy;
        case 'length': return host.__tbFrameChildCount(frame);
        // https://html.spec.whatwg.org/multipage/nav-history-apis.html#dom-window-close
        case 'close': return () => {};
        case 'closed': return !host.__tbFrameRegistered(frame);
      }
      const sameOrigin = host.__tbFrameGlobal(frame);
      if (sameOrigin == null) {
        // https://html.spec.whatwg.org/multipage/browsers.html#crossoriginproperties-(-o-
        // https://html.spec.whatwg.org/multipage/window-object.html#dom-window-focus
        // https://html.spec.whatwg.org/multipage/window-object.html#dom-opener
        switch (property) {
          case 'location': return crossOriginLocation();
          case 'focus': case 'blur': return crossOriginNoop;
          case 'opener': return null;
        }
        // https://html.spec.whatwg.org/multipage/window-object.html#windowproxy-getownproperty
        if (typeof property === 'string') {
          const index = __tbFrameIndex(property);
          const child = index === null
            ? __tbFrameNamedChild(frame, property)
            : host.__tbFrameChild(frame, index);
          if (child != null) return __tbFrameProxy(child);
        }
        // https://html.spec.whatwg.org/multipage/nav-history-apis.html#crossoriginpropertyfallback-(-p-)
        switch (property) {
          case 'then': case Symbol.toStringTag: case Symbol.hasInstance: case Symbol.isConcatSpreadable:
            return undefined;
        }
        // https://html.spec.whatwg.org/multipage/document-sequences.html#destroy-a-child-navigable
        if (!host.__tbFrameRegistered(frame)) return undefined;
        crossOrigin();
      }
      switch (property) {
        case 'name': return host.__tbFrameName(frame);
        case 'document': return host.__tbFrameDocument(frame);
        // https://dom.spec.whatwg.org/#dom-comment-comment
        case 'Comment': case 'Text': return cachedMember(property, sameOrigin, () => {
          const ctor = function() {
            return __tbApply(host.__tb_construct_in_frame, globalThis, [frame, property, ...arguments]);
          };
          const original = sameOrigin[property];
          const proto = original && original.prototype;
          if (proto) ctor.prototype = proto;
          __tbDefineProperty(ctor, 'name', { value: property, configurable: true });
          return ctor;
        });
        // https://dom.spec.whatwg.org/#interface-eventtarget
        // https://html.spec.whatwg.org/multipage/window-object.html#the-windowproxy-exotic-object
        case 'addEventListener': return eventTargetMethod(property, '__tbFrameAddEventListener');
        case 'removeEventListener': return eventTargetMethod(property, '__tbFrameRemoveEventListener');
        case 'dispatchEvent': return eventTargetMethod(property, '__tbFrameDispatchEvent');
      }
      return sameOrigin[property];
    },
    set(target, property, value) {
      const sameOrigin = host.__tbFrameGlobal(frame);
      if (sameOrigin == null) {
        // https://html.spec.whatwg.org/multipage/browsers.html#crossoriginset-(-o,-p,-v,-receiver-)
        if (property !== 'location') crossOrigin();
        host.__tbFrameSetLocation(frame, value);
        return true;
      }
      if (property === 'name') {
        host.__tbSetFrameName(frame, __tbStringCtor(value));
        return true;
      }
      if (property === '__proto__') {
        __tbDefineProperty(sameOrigin, property, {
          __proto__: null, value, writable: true, enumerable: true, configurable: true,
        });
        return true;
      }
      sameOrigin[property] = value;
      return true;
    },
    has(target, property) {
      switch (property) {
        case 'postMessage': case 'parent': case 'top': case 'window': case 'self':
        case 'frames': case 'length': case 'close': case 'closed':
          return true;
      }
      const sameOrigin = host.__tbFrameGlobal(frame);
      if (sameOrigin != null) {
        switch (property) {
          case 'name': case 'document': case 'Comment': case 'Text':
          case 'addEventListener': case 'removeEventListener': case 'dispatchEvent':
            return true;
          default:
            return property in sameOrigin;
        }
      }
      switch (property) {
        case 'location': case 'opener': case 'focus': case 'blur':
          return true;
      }
      const index = __tbFrameIndex(property);
      if (index !== null) return host.__tbFrameChild(frame, index) != null;
      return typeof property === 'string' && __tbFrameNamedChild(frame, property) != null;
    },
    getPrototypeOf() {
      // https://html.spec.whatwg.org/multipage/window-object.html#windowproxy-getprototypeof
      const sameOrigin = host.__tbFrameGlobal(frame);
      return sameOrigin == null
        ? __tbObjectPrototype
        : __tbApply(__tbGetPrototypeOf, null, [sameOrigin]);
    },
    ownKeys() {
      const sameOrigin = host.__tbFrameGlobal(frame);
      return sameOrigin == null ? [] : __tbApply(__tbOwnKeys, null, [sameOrigin]);
    },
    getOwnPropertyDescriptor() { return undefined; },
    // https://html.spec.whatwg.org/multipage/window-object.html#windowproxy-delete
    deleteProperty(target, property) {
      const sameOrigin = host.__tbFrameGlobal(frame);
      if (sameOrigin == null) crossOrigin();
      const index = __tbFrameIndex(property);
      if (index !== null) {
        return host.__tbFrameChild(frame, index) == null;
      }
      return __tbDeleteProperty(sameOrigin, property);
    },
  };
  proxy = new Proxy({}, handler);
  __tbWindowData.set(proxy, { frame });
  __tbFrameProxies[frame] = proxy;
  return proxy;
};
host.__tbFrameProxy = __tbFrameProxy;
// https://html.spec.whatwg.org/multipage/window-object.html#concept-windowproxy-window — `window` in a script of the old window is the proxy, which leads to the window that replaced it
host.__tbReplaceWindow = () => {
  if (!host.__tbFrameRegistered(__tbFrameId)) return;
  __tbWindowReplaced = true;
  const proxy = __tbFrameProxy(__tbFrameId);
  for (const name of ['window', 'self', 'frames']) {
    __tbDefineProperty(globalThis, name, {
      __proto__: null, value: proxy, writable: true, enumerable: true, configurable: true,
    });
  }
};
// https://w3c.github.io/webdriver-bidi/#get-the-navigable
host.__tbWindowFrame = value => {
  if (value === null || (typeof value !== 'object' && typeof value !== 'function')) return undefined;
  const data = __tbWindowData.get(value);
  return data === undefined ? undefined : data.frame;
};

// https://html.spec.whatwg.org/multipage/web-messaging.html#dom-window-postmessage
function __tbNormalizeTargetOrigin(targetOrigin) {
  return targetOrigin === undefined ? '/' : String(targetOrigin);
}
function __tbPostMessage(targetFrame, argumentCount, message, targetOrigin, transfer) {
  if (argumentCount === 0) {
    throw new TypeError(`Failed to execute 'postMessage' on 'Window': 1 argument required, but only 0 present.`);
  }
  if (targetFrame == null) {
    throw new TypeError(`Failed to execute 'postMessage' on 'Window': the target window is missing.`);
  }
  // https://html.spec.whatwg.org/multipage/web-messaging.html#dom-window-postmessage
  if (targetOrigin !== null && typeof targetOrigin === 'object') {
    transfer = targetOrigin.transfer;
    targetOrigin = targetOrigin.targetOrigin;
  }
  // https://html.spec.whatwg.org/multipage/web-messaging.html#window-post-message-steps
  const checkedOrigin = __tbNormalizeTargetOrigin(targetOrigin);
  host.__tbValidateTargetOrigin(checkedOrigin);
  const encoded = __tbEncode(message, transfer, null);
  host.__tbPostWindowMessage(targetFrame, checkedOrigin, encoded.payload, encoded.ports);
}
globalThis.postMessage = function(message, targetOrigin, transfer) {
  return __tbPostMessage(__tbFrameId, arguments.length, message, targetOrigin, transfer);
};
// https://html.spec.whatwg.org/multipage/web-messaging.html#window-post-message-steps
host.__tbDeliverMessage = function(payload, sourceFrame, origin, portIds) {
  if (String(payload).indexOf(__tbPayloadVersion) !== 0) return false;
  const materialized = __tbMaterializePorts(portIds);
  let data;
  try {
    data = __tbDecode(payload, materialized.ports, false);
  } catch (error) {
    __tbDiscardPorts(portIds);
    return false;
  }
  const portArray = __tbArray.map(portIds, id => materialized.ports[id]);
  const event = new __tbMessageEventConstructor('message', {
    data: data, origin: origin, source: __tbFrameProxy(sourceFrame), ports: Object.freeze(portArray),
  });
  host.__tbSetEventMessage(event, payload, materialized.ports);
  host.__tbDispatchTrusted(event);
  __tbFirePortCloses(materialized.closes);
  return true;
};
host.__tbDeliverMessageError = function(sourceFrame, origin) {
  host.__tbDispatchTrusted(new __tbMessageEventConstructor('messageerror', {
    data: null, origin: origin, source: __tbFrameProxy(sourceFrame),
  }));
};

// https://html.spec.whatwg.org/multipage/nav-history-apis.html#dom-length
Object.defineProperty(globalThis, 'length', {
  get() { return host.__tbFrameChildCount(__tbFrameId); },
  configurable: true, enumerable: false,
});
// https://html.spec.whatwg.org/multipage/window-object.html#dom-origin
Object.defineProperty(globalThis, 'origin', {
  get() {
    const value = host.__tbStorageOrigin();
    return value === null || value === undefined ? 'null' : value;
  },
  configurable: true, enumerable: true,
});
// https://html.spec.whatwg.org/multipage/nav-history-apis.html#dom-window-item
host.defer(
  globalThis,
  Array.from({ length: host.__tb_maxFrames }, (_, index) => String(index)),
  false,
  (target, name) => {
    const index = Number(name);
    __tbDefineProperty(target, name, {
      __proto__: null,
      get() {
        const child = host.__tbFrameChild(__tbFrameId, index);
        return child == null ? undefined : __tbFrameProxy(child);
      },
      configurable: true, enumerable: false,
    });
  },
);
// https://html.spec.whatwg.org/multipage/nav-history-apis.html#dom-parent
Object.defineProperty(globalThis, 'parent', {
  get() {
    const parent = host.__tbFrameParent(__tbFrameId);
    return parent == null ? globalThis : __tbFrameProxy(parent);
  },
  configurable: true, enumerable: true,
});
// https://html.spec.whatwg.org/multipage/nav-history-apis.html#dom-top
Object.defineProperty(globalThis, 'top', {
  get() {
    const top = host.__tbFrameTop(__tbFrameId);
    return top === __tbFrameId ? globalThis : __tbFrameProxy(top);
  },
  configurable: true, enumerable: true,
});
// https://html.spec.whatwg.org/multipage/nav-history-apis.html#dom-name
Object.defineProperty(globalThis, 'name', {
  get() { return host.__tbFrameName(__tbFrameId); },
  set(value) { host.__tbSetFrameName(__tbFrameId, __tbStringCtor(value)); },
  configurable: true, enumerable: true,
});

// https://html.spec.whatwg.org/multipage/window-object.html#dom-open
(function() {
  const remoteWindows = new __tbPrivateMap();
  const remoteSessions = new __tbPrivateMap();
  const closedTabs = new __tbPrivateSet();
  const __tbReflectGetOwnPropertyDescriptor = Reflect.getOwnPropertyDescriptor;
  const __tbReflectOwnKeys = Reflect.ownKeys;
  const __tbReflectDefineProperty = Reflect.defineProperty;
  const __tbReflectDeleteProperty = Reflect.deleteProperty;

  function remoteWindow(tab) {
    const existing = remoteWindows.get(tab);
    if (existing !== undefined) return existing;
    const postMessage = function(message, targetOrigin, transfer) {
      // https://html.spec.whatwg.org/multipage/web-messaging.html#dom-window-postmessage
      if (arguments.length === 0) {
        throw new TypeError(`Failed to execute 'postMessage' on 'Window': 1 argument required, but only 0 present.`);
      }
      if (targetOrigin !== null && typeof targetOrigin === 'object') {
        transfer = targetOrigin.transfer;
        targetOrigin = targetOrigin.targetOrigin;
      }
      const checkedOrigin = __tbNormalizeTargetOrigin(targetOrigin);
      host.__tbValidateTargetOrigin(checkedOrigin);
      const encoded = __tbEncode(message, transfer, null);
      host.__tbWindowPostMessage(tab, checkedOrigin, encoded.payload);
    };
    const close = () => {
      host.__tbWindowClose(tab);
      closedTabs.add(tab);
    };
    const handler = {
      get(target, property) {
        switch (property) {
          case 'close': return close;
          case 'closed': return closedTabs.has(tab) || host.__tbWindowClosed(tab);
          case 'postMessage': return postMessage;
          case 'opener': {
            const sameOrigin = host.__tbWindowGlobal(tab);
            const own = sameOrigin == null
              ? undefined
              : __tbReflectGetOwnPropertyDescriptor(sameOrigin, 'opener');
            if (own !== undefined && own.set === undefined) return own.value;
            const opener = host.__tbWindowOpenerId(tab);
            if (opener === null || opener === undefined) return null;
            return opener === host.__tbOwnWindow() ? globalThis : remoteWindow(opener);
          }
          case 'window': case 'self': case 'frames': case 'top': case 'parent': return proxy;
          case Symbol.toStringTag: return 'Window';
        }
        // https://html.spec.whatwg.org/multipage/window-object.html#windowproxy-get
        const sameOrigin = host.__tbWindowGlobal(tab);
        if (sameOrigin != null) {
          if (property === 'document') return host.__tbWindowDocument(tab);
          if (property === 'name') return host.__tbWindowName(tab);
          return sameOrigin[property];
        }
        switch (property) {
          case 'localStorage': return host.__tbStorageArea('local');
          case 'sessionStorage': return remoteSession(tab);
          default: return undefined;
        }
      },
      set(target, property, value) {
        const sameOrigin = host.__tbWindowGlobal(tab);
        if (sameOrigin == null) return false;
        if (property === 'name') {
          host.__tbSetWindowName(tab, __tbStringCtor(value));
          return true;
        }
        sameOrigin[property] = value;
        return true;
      },
      has(target, property) {
        switch (property) {
          case 'close': case 'closed': case 'postMessage':
          case 'window': case 'self': case 'frames': case 'top': case 'parent':
            return true;
        }
        const sameOrigin = host.__tbWindowGlobal(tab);
        if (sameOrigin != null) {
          if (property === 'document' || property === 'name') return true;
          return property in sameOrigin;
        }
        return property === 'localStorage' || property === 'sessionStorage';
      },
      getOwnPropertyDescriptor(target, property) {
        const sameOrigin = host.__tbWindowGlobal(tab);
        if (sameOrigin == null) return undefined;
        return __tbReflectGetOwnPropertyDescriptor(sameOrigin, property);
      },
      ownKeys() {
        const sameOrigin = host.__tbWindowGlobal(tab);
        if (sameOrigin == null) return [];
        return __tbReflectOwnKeys(sameOrigin);
      },
      defineProperty(target, property, descriptor) {
        const sameOrigin = host.__tbWindowGlobal(tab);
        if (sameOrigin == null) return false;
        return __tbReflectDefineProperty(sameOrigin, property, descriptor);
      },
      deleteProperty(target, property) {
        const sameOrigin = host.__tbWindowGlobal(tab);
        if (sameOrigin == null) return false;
        return __tbReflectDeleteProperty(sameOrigin, property);
      },
    };
    const proxy = new Proxy({}, handler);
    remoteWindows.set(tab, proxy);
    __tbWindowData.set(proxy, { tab });
    return proxy;
  }

  // https://w3c.github.io/webdriver-bidi/#get-the-navigable
  host.__tbRemoteWindowTab = value => {
    if (value === null || (typeof value !== 'object' && typeof value !== 'function')) return undefined;
    const data = __tbWindowData.get(value);
    return data === undefined ? undefined : data.tab;
  };

  // https://html.spec.whatwg.org/multipage/web-messaging.html#window-post-message-steps
  host.__tbDeliverRemoteMessage = function(origin, payload, sourceTab) {
    if (String(payload).indexOf(__tbPayloadVersion) !== 0) return;
    const source = sourceTab === undefined ? null : remoteWindow(sourceTab);
    let data;
    try {
      data = __tbDecode(payload, [], false);
    } catch {
      host.__tbDispatchTrusted(new __tbMessageEventConstructor('messageerror', {
        data: null, origin, source,
      }));
      return;
    }
    host.__tbDispatchTrusted(new __tbMessageEventConstructor('message', {
      data, origin, source, ports: Object.freeze([]),
    }));
  };

  function remoteSession(tab) {
    const existing = remoteSessions.get(tab);
    if (existing !== undefined) return existing;
    const session = {
      getItem(key) {
        if (arguments.length < 1) {
          throw new TypeError("Failed to execute 'getItem' on 'Storage': 1 argument required, but only 0 present.");
        }
        const value = host.__tbRemoteSessionGet(tab, host.__tbStorageEncode(String(key)));
        return value === undefined ? null : host.__tbStorageDecode(value);
      },
    };
    remoteSessions.set(tab, session);
    return session;
  }

  globalThis.open = function(url, target, features) {
    if (arguments.length < 1 || url === undefined || url === null) url = '';
    // https://html.spec.whatwg.org/multipage/nav-history-apis.html#window-open-steps
    const href = host.__tbUSVString(url);
    if (href !== '' && host.__tbResolveUrl(href, undefined) == null) {
      throw new globalThis.DOMException('Invalid URL', 'SyntaxError');
    }
    // https://html.spec.whatwg.org/multipage/nav-history-apis.html#window-open-steps
    const name = target === undefined || target === null ? '' : String(target);
    const featureString = features === undefined || features === null ? '' : String(features);
    const answer = host.__tbOpen(href, name, featureString);
    if (answer === null || answer === undefined) return null;
    let proxy;
    switch (answer.kind) {
      case 'frame': proxy = __tbFrameProxy(answer.id); break;
      case 'tab': proxy = remoteWindow(answer.id); break;
      default: throw new TypeError(`unknown window open answer: ${answer.kind}`);
    }
    // https://html.spec.whatwg.org/multipage/nav-history-apis.html#window-open-steps
    return answer.withholds ? null : proxy;
  };

  // https://html.spec.whatwg.org/multipage/window-object.html#dom-window-close
  // https://webidl.spec.whatwg.org/#es-operations
  globalThis.close = function close() {
    __tbCheckWindowReceiver(this, 'close');
    host.__tbCloseWindow();
  };

  // https://html.spec.whatwg.org/multipage/window-object.html#dom-opener
  Object.defineProperty(globalThis, 'opener', {
    get() {
      const tab = host.__tbWindowOpener();
      return tab === null || tab === undefined ? null : remoteWindow(tab);
    },
    set(value) {
      if (value === null) {
        host.__tbDisownOpener();
        return;
      }
      __tbDefineProperty(this === undefined ? globalThis : this, 'opener', {
        value, writable: true, enumerable: true, configurable: true,
      });
    },
    enumerable: true,
    configurable: true,
  });
})();
