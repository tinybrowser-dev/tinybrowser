import {
  Object, Symbol, __tbDefineProperty, __tbGetOwnPropertyDescriptor, __tbGetPrototypeOf, __tbIsArray, __tbObjectCreate,
  __tbOwnKeys, __tbSetPrototypeOf,
} from '../primordials.js';
import { __tbWindowData } from '../bindings.js';

// https://developer.chrome.com/docs/extensions/develop/concepts/content-scripts#work-in-isolated-worlds
const views = host.slots('tinybrowser.event.views');
const errorData = host.slots('ErrorEvent');
const rejectionData = host.slots('PromiseRejectionEvent');
const eventPrototype = globalThis.Event.prototype;
const toStringTag = Symbol.toStringTag;
const freeze = Object.freeze;
const ownFrame = host.__tb_frameId;

// https://html.spec.whatwg.org/multipage/nav-history-apis.html#the-windowproxy-exotic-object
__tbWindowData.set(globalThis, { frame: ownFrame });

// https://webidl.spec.whatwg.org/#dfn-class-string
function interfacePrototype(event) {
  for (let object = __tbGetPrototypeOf(event); object !== null; object = __tbGetPrototypeOf(object)) {
    const tag = __tbGetOwnPropertyDescriptor(object, toStringTag);
    if (tag === undefined || typeof tag.value !== 'string') continue;
    const constructor = globalThis[tag.value];
    if (typeof constructor !== 'function') continue;
    for (let own = constructor.prototype; own !== null && own !== undefined; own = __tbGetPrototypeOf(own)) {
      if (own === eventPrototype) return constructor.prototype;
    }
  }
  return eventPrototype;
}

const isObject = value => (typeof value === 'object' && value !== null) || typeof value === 'function';

const loadWebApis = () => {
  if (host.__tbLoadWebApis !== undefined) host.__tbLoadWebApis();
};

// https://html.spec.whatwg.org/multipage/nav-history-apis.html#the-windowproxy-exotic-object
function windowInWorld(frame) {
  if (frame === ownFrame) return globalThis;
  loadWebApis();
  return host.__tbFrameProxy(frame);
}

// https://webidl.spec.whatwg.org/#dfn-platform-object
function platformValueInWorld(value) {
  const window = __tbWindowData.get(value);
  if (window !== undefined && window.frame !== undefined) return windowInWorld(window.frame);
  const node = host.__tbNodeInRealm(value);
  if (node !== undefined) return node;
  if (!__tbIsArray(value)) return value;
  const items = [];
  for (let index = 0; index < value.length; index++) {
    const item = value[index];
    __tbDefineProperty(items, index, {
      __proto__: null,
      value: isObject(item) ? platformValueInWorld(item) : item,
      writable: true, enumerable: true, configurable: true,
    });
  }
  return freeze(items);
}

// https://html.spec.whatwg.org/multipage/structured-data.html#structuredserialize — a value of the page's scripts reaches another world as a clone, or as null when it cannot be cloned; Chromium does the same in WorldSafeV8Reference::GetAcrossWorld.
function scriptValueInWorld(value, message) {
  loadWebApis();
  try {
    return message === undefined
      ? host.__tbCloneValue(value)
      : host.__tbDecodeMessage(message.payload, message.ports);
  } catch {
    return null;
  }
}

function memberInWorld(record, value, convert) {
  if (!isObject(value)) return value;
  if (record.values.has(value)) return record.values.get(value);
  const converted = convert(value);
  record.values.set(value, converted);
  return converted;
}

function entryInWorld(record, entry, scriptValues) {
  let copy;
  const members = __tbOwnKeys(entry);
  for (let index = 0; index < members.length; index++) {
    const member = members[index];
    const value = entry[member];
    const converted = scriptValues !== undefined && scriptValues[member] === true
      ? memberInWorld(record, value, object => scriptValueInWorld(object, entry.message))
      : memberInWorld(record, value, platformValueInWorld);
    if (converted === value) continue;
    if (copy === undefined) copy = { __proto__: null, ...entry };
    copy[member] = converted;
  }
  // https://html.spec.whatwg.org/multipage/browsing-the-web.html#the-beforeunloadevent-interface — worlds share an entry that needs no conversion, so a returnValue set in one is seen in all.
  return copy === undefined ? entry : copy;
}

function recordOf(event, world) {
  let records = views.get(event);
  if (records === undefined) {
    records = __tbObjectCreate(null);
    views.set(event, records);
  }
  if (records[world] === undefined) {
    const view = host.__tbViewEvent(event);
    __tbSetPrototypeOf(view, interfacePrototype(event));
    records[world] = { __proto__: null, view, values: host.slots() };
  }
  return records[world];
}

// https://dom.spec.whatwg.org/#concept-event-listener-inner-invoke
host.__tbEventInWorld = (event, world) => {
  // https://html.spec.whatwg.org/multipage/webappapis.html#runtime-script-errors — the errors and rejections of a world stay in it, as in Chromium's ErrorEvent::CanBeDispatchedInWorld.
  if (errorData.has(event) || rejectionData.has(event)) return null;
  const record = recordOf(event, world);
  for (let table = host.slots.events(); table !== null; table = table.next) {
    const entry = table.slots.get(event);
    if (entry !== undefined) {
      table.slots.set(record.view, entryInWorld(record, entry, table.scriptValues));
    }
  }
  return record.view;
};
