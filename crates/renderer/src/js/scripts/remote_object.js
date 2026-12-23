import {
  ArrayBuffer, Date, Error, Map, Number, Object, Promise, RegExp, Set, String, WeakMap, WeakSet,
  __tbApply, __tbDefineProperty, __tbFreeze, __tbGetOwnPropertyDescriptor, __tbGetOwnPropertyNames,
  __tbGetOwnPropertySymbols, __tbGetPrototypeOf, __tbIsArray, __tbIsArrayBufferView,
  __tbJsonStringify, __tbMapConstructor, __tbMapEntries, __tbMapGet, __tbMapNext, __tbMapSet,
  __tbNumberCtor, __tbNumberIsFinite, __tbNumberIsNaN, __tbObjectCreate, __tbObjectKeys,
  __tbRegExpTest, __tbSetAdd, __tbSetConstructor, __tbSetHas, __tbSetPrototypeOf, __tbStringCtor,
  __tbStringSlice, __tbStringToLowerCase, __tbSymbolToString,
} from './primordials.js';

host.__tb_getOwnPropertyNames = __tbGetOwnPropertyNames;
host.__tb_getOwnPropertySymbols = __tbGetOwnPropertySymbols;
host.__tb_getOwnPropertyDescriptor = __tbGetOwnPropertyDescriptor;
host.__tb_getPrototypeOf = __tbGetPrototypeOf;
host.__tb_symbolToString = __tbSymbolToString;
host.__tb_set = __tbSetConstructor;
host.__tb_set_has = __tbSetHas;
host.__tb_set_add = __tbSetAdd;

host.__tb_handle_group = __tbObjectCreate(null);
host.__tb_groups = __tbObjectCreate(null);

const __tbRawStringify = host.stringify;
const __tbSafeStringify = (value, depth = 0) => {
  if (depth > 150) {
    throw new Error('Cannot serialize result: object reference chain is too long.');
  }
  if (value === null) return 'null';
  const kind = typeof value;
  if (kind === 'boolean') return value ? 'true' : 'false';
  if (kind === 'number') return __tbNumberIsFinite(value) ? __tbStringCtor(value) : 'null';
  if (kind === 'string') return host.apply(__tbRawStringify, null, [value]);
  if (kind !== 'object') return undefined;
  if (__tbIsArray(value)) {
    let out = '[';
    for (let i = 0; i < value.length; i++) {
      if (i > 0) out += ',';
      const item = __tbSafeStringify(value[i], depth + 1);
      out += item === undefined ? 'null' : item;
    }
    return out + ']';
  }
  const keys = __tbGetOwnPropertyNames(value);
  let out = '{';
  let first = true;
  for (let i = 0; i < keys.length; i++) {
    const key = keys[i];
    const desc = __tbGetOwnPropertyDescriptor(value, key);
    if (!desc || !desc.enumerable) continue;
    const encoded = __tbSafeStringify(value[key], depth + 1);
    if (encoded === undefined) continue;
    if (!first) out += ',';
    first = false;
    out += host.apply(__tbRawStringify, null, [key]) + ':' + encoded;
  }
  return out + '}';
};
host.stringify = value => __tbSafeStringify(value, 0);

// https://html.spec.whatwg.org/multipage/browsers.html#crossoriginpropertyfallback-(-p-) — reading an unknown property of these throws when they are cross-origin
const __tbWindows = host.slots('tinybrowser.window.data');
const __tbCrossOriginLocations = host.slots('tinybrowser.location.cross-origin');
const __tbIsNode = value => typeof value === 'object' && value !== null &&
  !__tbWindows.has(value) && !__tbCrossOriginLocations.has(value) &&
  typeof value.nodeType === 'number' && typeof value.nodeName === 'string';

const __tbClassName = value => {
  const prototype = __tbGetPrototypeOf(value);
  if (prototype === null) return 'Object';
  const descriptor = __tbGetOwnPropertyDescriptor(prototype, 'constructor');
  const constructor = descriptor && descriptor.value;
  if (typeof constructor !== 'function') return 'Object';
  const name = __tbGetOwnPropertyDescriptor(constructor, 'name');
  if (!name || typeof name.value !== 'string' || name.value === '') return 'Object';
  return name.value;
};

const __tbPreview = (value, type, subtype) => {
  const properties = [];
  const names = __tbGetOwnPropertyNames(value);
  let overflow = false;
  for (let index = 0; index < names.length; index++) {
    if (index === 5) { overflow = true; break; }
    const descriptor = __tbGetOwnPropertyDescriptor(value, names[index]);
    if (!descriptor) continue;
    if ('value' in descriptor) {
      const kind = typeof descriptor.value;
      const entry = { __proto__: null, name: names[index], type: kind };
      if (descriptor.value === null) {
        entry.type = 'object';
        entry.subtype = 'null';
        entry.value = 'null';
      } else if (kind !== 'object' && kind !== 'function') {
        entry.value = __tbStringCtor(descriptor.value);
      }
      properties[properties.length] = entry;
    } else {
      properties[properties.length] = { __proto__: null, name: names[index], type: 'accessor' };
    }
  }
  const preview = { __proto__: null, type: type, overflow: overflow, properties: properties };
  if (subtype) preview.subtype = subtype;
  return preview;
};

host.remoteObject = (value, options) => {
  options = options || {};
  if (value === null) return { __proto__: null, type: 'object', subtype: 'null', value: null };
  const kind = typeof value;
  if (kind === 'undefined') return { __proto__: null, type: 'undefined' };
  if (kind === 'number') {
    // https://chromedevtools.github.io/devtools-protocol/tot/Runtime/#type-UnserializableValue
    if (value === 0 && 1 / value < 0) return { __proto__: null, type: 'number', unserializableValue: '-0' };
    if (__tbNumberIsFinite(value)) return { __proto__: null, type: 'number', value: value };
    return { __proto__: null, type: 'number', unserializableValue: __tbNumberIsNaN(value) ? 'NaN' : (value > 0 ? 'Infinity' : '-Infinity') };
  }
  if (kind === 'string' || kind === 'boolean') return { __proto__: null, type: kind, value: value };
  if (kind === 'bigint') {
    return { __proto__: null, type: 'bigint', unserializableValue: __tbStringCtor(value) };
  }
  if (options.returnByValue) {
    return { __proto__: null, type: kind === 'function' ? 'function' : 'object', value: value };
  }
  const objectId = host.__tb_mint();
  host.__tb_handles[objectId] = value;
  const group = typeof options.objectGroup === 'string' ? options.objectGroup : '';
  host.__tb_handle_group[objectId] = group;
  let members = host.__tb_groups[group];
  if (!members) {
    members = __tbObjectCreate(null);
    host.__tb_groups[group] = members;
  }
  members[objectId] = true;

  const type = kind === 'symbol' ? 'symbol' : (kind === 'function' ? 'function' : 'object');
  const object = { __proto__: null, type: type, objectId: objectId };
  let subtype = null;
  if (kind === 'symbol') {
    object.description = __tbApply(__tbSymbolToString, value, []);
  } else if (kind === 'function') {
    object.className = 'Function';
  } else if (__tbIsArray(value)) {
    subtype = 'array';
    object.className = 'Array';
  } else if (__tbIsNode(value)) {
    subtype = 'node';
    object.className = __tbClassName(value);
    object.description = value.nodeName;
  } else {
    object.className = __tbClassName(value);
  }
  if (subtype) object.subtype = subtype;
  if (options.generatePreview && kind === 'object') {
    object.preview = __tbPreview(value, type, subtype);
  }
  return object;
};

host.__tb_release_handle = objectId => {
  if (objectId in host.__tb_handles) delete host.__tb_handles[objectId];
  const group = host.__tb_handle_group[objectId];
  if (group !== undefined) {
    const members = host.__tb_groups[group];
    if (members && (objectId in members)) delete members[objectId];
    delete host.__tb_handle_group[objectId];
  }
};

host.__tb_release_group = objectGroup => {
  const members = host.__tb_groups[objectGroup];
  if (!members) return;
  const ids = __tbGetOwnPropertyNames(members);
  for (let index = 0; index < ids.length; index++) {
    delete host.__tb_handles[ids[index]];
    delete host.__tb_handle_group[ids[index]];
  }
  delete host.__tb_groups[objectGroup];
};

host.__tb_clear_handles = () => {
  const ids = __tbGetOwnPropertyNames(host.__tb_handles);
  for (let index = 0; index < ids.length; index++) delete host.__tb_handles[ids[index]];
  const groups = __tbGetOwnPropertyNames(host.__tb_groups);
  for (let index = 0; index < groups.length; index++) delete host.__tb_groups[groups[index]];
  const grouped = __tbGetOwnPropertyNames(host.__tb_handle_group);
  for (let index = 0; index < grouped.length; index++) delete host.__tb_handle_group[grouped[index]];
};

// https://w3c.github.io/webdriver-bidi/#serialize-as-a-remote-value — copies taken before page script runs.
{
  const getter = (object, name) => __tbGetOwnPropertyDescriptor(object, name).get;
  const nextOf = iterator => __tbGetPrototypeOf(iterator).next;
  host.__tbIntrinsics = __tbFreeze({
    __proto__: null,
    apply: __tbApply,
    defineProperty: __tbDefineProperty,
    setPrototypeOf: __tbSetPrototypeOf,
    jsonStringify: __tbJsonStringify,
    objectKeys: __tbObjectKeys,
    objectIs: Object.is,
    objectToString: Object.prototype.toString,
    isPrototypeOf: Object.prototype.isPrototypeOf,
    isArray: __tbIsArray,
    isArrayBufferView: __tbIsArrayBufferView,
    numberIsNaN: __tbNumberIsNaN,
    Number: __tbNumberCtor,
    mathRandom: Math.random,
    numberToString: Number.prototype.toString,
    regExpTest: __tbRegExpTest,
    String: __tbStringCtor,
    stringLastIndexOf: String.prototype.lastIndexOf,
    stringSlice: __tbStringSlice,
    stringToLowerCase: __tbStringToLowerCase,
    BigInt,
    bigIntToString: BigInt.prototype.toString,
    Date,
    dateToISOString: Date.prototype.toISOString,
    RegExp,
    regExpSource: getter(RegExp.prototype, 'source'),
    regExpFlags: getter(RegExp.prototype, 'flags'),
    Map: __tbMapConstructor,
    mapGet: __tbMapGet,
    mapSet: __tbMapSet,
    mapEntries: __tbMapEntries,
    mapIteratorNext: __tbMapNext,
    Set: __tbSetConstructor,
    setAdd: __tbSetAdd,
    setValues: Set.prototype.values,
    setIteratorNext: nextOf(new Set().values()),
    WeakMap,
    weakMapGet: WeakMap.prototype.get,
    weakMapSet: WeakMap.prototype.set,
    promiseThen: Promise.prototype.then,
    prototypes: __tbFreeze({
      __proto__: null,
      ArrayBuffer: ArrayBuffer.prototype,
      Date: Date.prototype,
      Error: Error.prototype,
      Map: Map.prototype,
      Promise: Promise.prototype,
      RegExp: RegExp.prototype,
      Set: Set.prototype,
      WeakMap: WeakMap.prototype,
      WeakSet: WeakSet.prototype,
    }),
  });
}
