import {
  Boolean, JSON, Number, Object, Proxy, Reflect, String, Symbol, TypeError, __tbConstruct,
  __tbEventEntry, __tbPrivateMap,
} from '../primordials.js';
import { __tbEventConstructor } from './constructors.js';
import { __tbPlatform } from './messaging.js';

// https://html.spec.whatwg.org/multipage/webstorage.html#the-storage-interface
// https://webidl.spec.whatwg.org/#legacy-platform-object
(function() {
  const kindSlot = host.slots('storageKind');
  const holders = new __tbPrivateMap();

  function kindOf(storage) {
    const kind = storage == null ? undefined : kindSlot.get(storage);
    if (kind !== 'local' && kind !== 'session') {
      throw new TypeError('Illegal invocation');
    }
    return kind;
  }

  const quotaError = key => new globalThis.QuotaExceededError(
    "Failed to execute 'setItem' on 'Storage': Setting the value of '" + key +
    "' exceeded the quota.");

  // https://webidl.spec.whatwg.org/#idl-DOMString
  const encode = value => JSON.stringify(value);
  const decode = value => (value === null || value === undefined ? null : JSON.parse(value));

  class Storage {
    constructor(kind) {
      kindSlot.set(this, kind);
    }
    get length() {
      return host.__tbStorageKeys(kindOf(this)).length;
    }
    key(index) {
      if (arguments.length < 1) {
        throw new TypeError("Failed to execute 'key' on 'Storage': 1 argument required, but only 0 present.");
      }
      const keys = host.__tbStorageKeys(kindOf(this));
      const n = Number(index) >>> 0;
      return n < keys.length ? decode(keys[n]) : null;
    }
    getItem(key) {
      if (arguments.length < 1) {
        throw new TypeError("Failed to execute 'getItem' on 'Storage': 1 argument required, but only 0 present.");
      }
      const item = host.__tbStorageGet(kindOf(this), encode(String(key)));
      return item === undefined ? null : decode(item);
    }
    setItem(key, value) {
      if (arguments.length < 2) {
        throw new TypeError("Failed to execute 'setItem' on 'Storage': 2 arguments required.");
      }
      key = String(key);
      if (!host.__tbStorageSet(kindOf(this), encode(key), encode(String(value)))) {
        throw quotaError(key);
      }
    }
    removeItem(key) {
      if (arguments.length < 1) {
        throw new TypeError("Failed to execute 'removeItem' on 'Storage': 1 argument required, but only 0 present.");
      }
      host.__tbStorageRemove(kindOf(this), encode(String(key)));
    }
    clear() {
      host.__tbStorageClear(kindOf(this));
    }
  }
  globalThis.Storage = Storage;
  // https://html.spec.whatwg.org/multipage/structured-data.html#serializable-objects
  __tbPlatform.set(Storage.prototype, true);
  Object.defineProperty(Storage.prototype, Symbol.toStringTag, {
    value: 'Storage', writable: false, enumerable: false, configurable: true,
  });

  function area(kind) {
    const existing = holders.get(kind);
    if (existing !== undefined) return existing;
    const origin = host.__tbStorageOrigin();
    if (origin === null || origin === undefined) {
      throw new globalThis.DOMException(
        "Failed to read the '" + (kind === 'session' ? 'sessionStorage' : 'localStorage') +
        "' property from 'Window': Storage is unavailable for opaque origins.", 'SecurityError');
    }
    const target = new Storage(kind);
    const handler = {
      get(t, property, receiver) {
        if (typeof property === 'symbol' || property in t) {
          return Reflect.get(t, property, receiver);
        }
        const item = host.__tbStorageGet(kind, encode(property));
        return item === null || item === undefined ? undefined : decode(item);
      },
      set(t, property, value) {
        if (typeof property === 'symbol') return Reflect.set(t, property, value);
        if (!host.__tbStorageSet(kind, encode(property), encode(String(value)))) {
          throw quotaError(property);
        }
        return true;
      },
      has(t, property) {
        if (typeof property === 'symbol' || property in t) return true;
        const item = host.__tbStorageGet(kind, encode(property));
        return item !== null && item !== undefined;
      },
      deleteProperty(t, property) {
        if (typeof property === 'symbol') return Reflect.deleteProperty(t, property);
        host.__tbStorageRemove(kind, encode(property));
        return true;
      },
      defineProperty(t, property, descriptor) {
        if (typeof property === 'symbol') return Reflect.defineProperty(t, property, descriptor);
        const value = 'value' in descriptor ? String(descriptor.value) : 'undefined';
        if (!host.__tbStorageSet(kind, encode(property), encode(value))) throw quotaError(property);
        return true;
      },
      getOwnPropertyDescriptor(t, property) {
        if (typeof property === 'symbol') return Reflect.getOwnPropertyDescriptor(t, property);
        if (property in t) return undefined;
        const item = host.__tbStorageGet(kind, encode(property));
        if (item === null || item === undefined) return undefined;
        return { value: decode(item), writable: true, enumerable: true, configurable: true };
      },
      ownKeys(t) {
        const names = host.__tbStorageKeys(kind).map(decode).filter(key => !(key in t));
        return Reflect.ownKeys(t).concat(names);
      },
    };
    const proxy = new Proxy(target, handler);
    kindSlot.set(proxy, kind);
    holders.set(kind, proxy);
    return proxy;
  }

  // https://html.spec.whatwg.org/multipage/webstorage.html#the-storageevent-interface
  const eventData = host.slots.event('tinybrowser.storageevent.data');
  const freshStorageEvent = () => ({ key: null, oldValue: null, newValue: null, url: '', storageArea: null });
  function dataOf(event) {
    return __tbEventEntry(event, eventData, freshStorageEvent);
  }
  function nullableString(value) {
    return value === undefined || value === null ? null : String(value);
  }
  const StorageEvent = globalThis.StorageEvent = class StorageEvent extends Event {
    constructor(type, init = undefined) {
      if (arguments.length < 1) {
        throw new TypeError("Failed to construct 'StorageEvent': 1 argument required, but only 0 present.");
      }
      const eventInit = init === undefined ? {} : Object(init);
      const event = __tbConstruct(__tbEventConstructor, [String(type), eventInit], new.target);
      eventData.set(event, {
          key: nullableString(eventInit.key),
          oldValue: nullableString(eventInit.oldValue),
          newValue: nullableString(eventInit.newValue),
          url: eventInit.url === undefined ? '' : String(eventInit.url),
          storageArea: eventInit.storageArea === undefined ? null : eventInit.storageArea,
      });
      return event;
    }
    get key() { return dataOf(this).key; }
    get oldValue() { return dataOf(this).oldValue; }
    get newValue() { return dataOf(this).newValue; }
    get url() { return dataOf(this).url; }
    get storageArea() { return dataOf(this).storageArea; }
    initStorageEvent(type, bubbles = false, cancelable = false, key = null, oldValue = null, newValue = null, url = '', storageArea = null) {
      if (arguments.length < 1) {
        throw new TypeError("Failed to execute 'initStorageEvent' on 'StorageEvent': 1 argument required, but only 0 present.");
      }
      Event.prototype.initEvent.call(this, String(type), Boolean(bubbles), Boolean(cancelable));
      const data = dataOf(this);
      data.key = key === null ? null : String(key);
      data.oldValue = oldValue === null ? null : String(oldValue);
      data.newValue = newValue === null ? null : String(newValue);
      data.url = String(url);
      data.storageArea = storageArea;
    }
  };
  __tbPlatform.set(StorageEvent.prototype, true);
  Object.defineProperty(globalThis.StorageEvent.prototype, Symbol.toStringTag, {
    value: 'StorageEvent', writable: false, enumerable: false, configurable: true,
  });

  // https://html.spec.whatwg.org/multipage/webstorage.html#concept-storage-broadcast
  host.__tbFireStorageEvent = function(kind, key, oldValue, newValue, url) {
    host.__tbDispatchTrusted(new StorageEvent('storage', {
      key: decode(key), oldValue: decode(oldValue), newValue: decode(newValue),
      url: url, storageArea: area(kind),
    }));
  };

  Object.defineProperty(globalThis, 'localStorage', {
    get() { return area('local'); }, configurable: true,
  });
  Object.defineProperty(globalThis, 'sessionStorage', {
    get() { return area('session'); }, configurable: true,
  });
  host.__tbStorageArea = area;
  host.__tbStorageEncode = encode;
  host.__tbStorageDecode = decode;
})();
