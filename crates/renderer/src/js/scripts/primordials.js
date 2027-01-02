export const {
  Object, Function, String, Number, Boolean, Array, ArrayBuffer, Uint8Array,
  Date, JSON, Promise, RegExp, Proxy, Reflect, Symbol, Map, Set, WeakMap, WeakSet,
  Error, TypeError, RangeError,
} = globalThis;
export const __tbApply = Reflect.apply;
export const __tbConstruct = Reflect.construct;
export const __tbDefineProperty = Object.defineProperty;
export const __tbGetOwnPropertyDescriptor = Object.getOwnPropertyDescriptor;
export const __tbGetOwnPropertyNames = Object.getOwnPropertyNames;
export const __tbGetOwnPropertySymbols = Object.getOwnPropertySymbols;
export const __tbGetPrototypeOf = Object.getPrototypeOf;
export const __tbIsArray = Array.isArray;
export const __tbSymbolToString = Symbol.prototype.toString;
export const __tbNumberIsFinite = Number.isFinite;
export const __tbNumberIsNaN = Number.isNaN;
export const __tbNumberParseFloat = Number.parseFloat;
export const __tbMathFloor = Math.floor;
export const __tbMathTrunc = Math.trunc;
export const __tbMath = Object.assign(Object.create(null), {
  atan: Math.atan, cos: Math.cos, sin: Math.sin, tan: Math.tan, round: Math.round, abs: Math.abs,
  floor: Math.floor, random: Math.random, PI: Math.PI, atan2: Math.atan2, sqrt: Math.sqrt,
});
export const __tbDateNow = Date.now;
export const __tbMaxSafeInteger = Number.MAX_SAFE_INTEGER;
export const __tbPromiseThen = Promise.prototype.then;
export const __tbSetConstructor = Set;
export const __tbSetHas = Set.prototype.has;
export const __tbSetAdd = Set.prototype.add;
export const __tbOwnKeys = Reflect.ownKeys;
export const __tbSetPrototypeOf = Object.setPrototypeOf;
export const __tbObjectCreate = Object.create;
export const __tbObjectPrototype = Object.prototype;
export const __tbStringCtor = String;
export const __tbNumberCtor = Number;
export const __tbRegExpExec = RegExp.prototype.exec;
export const __tbRegExpTest = RegExp.prototype.test;
export const __tbHasOwnProperty = Object.prototype.hasOwnProperty;
export const __tbJsonParse = JSON.parse;
export const __tbJsonStringify = JSON.stringify;
export const __tbIteratorSymbol = Symbol.iterator;
export const __tbPrivateArray = () => {
  const array = [];
  __tbSetPrototypeOf(array, null);
  return array;
};
export const __tbEventEntry = (event, data, fresh) => {
  const entry = data.get(event);
  if (entry !== undefined) return entry;
  if (!host.__tbIsEvent(event)) throw new TypeError('Illegal invocation');
  const initialized = fresh();
  data.set(event, initialized);
  return initialized;
};
export const __tbArray = Object.create(null);
for (const name of ['some', 'sort', 'join', 'indexOf', 'concat']) {
  const method = Array.prototype[name];
  __tbArray[name] = (array, ...args) => __tbApply(method, array, args);
}
__tbArray.push = (array, ...values) => {
  for (let index = 0; index < values.length; index++) {
    __tbDefineProperty(array, array.length, {
      __proto__: null,
      value: values[index], writable: true, enumerable: true, configurable: true,
    });
  }
  return array.length;
};
__tbArray.remove = (array, index) => {
  for (; index + 1 < array.length; index++) array[index] = array[index + 1];
  array.length--;
};
__tbArray.shift = array => {
  if (array.length === 0) return undefined;
  const value = array[0];
  __tbArray.remove(array, 0);
  return value;
};
__tbArray.iterator = array => {
  let index = 0;
  return {
    next() {
      // https://tc39.es/ecma262/#sec-%arrayiteratorprototype%.next
      if (array === null || index >= array.length) {
        array = null;
        return { value: undefined, done: true };
      }
      return { value: array[index++], done: false };
    },
    [__tbIteratorSymbol]() { return this; },
  };
};
export const __tbUint8Array = Uint8Array;
export const __tbArrayFrom = Array.from;
export const __tbObjectKeys = Object.keys;
export const __tbIsArrayBufferView = ArrayBuffer.isView;
export const __tbStringSlice = String.prototype.slice;
export const __tbStringSplit = String.prototype.split;
export const __tbStringTrim = String.prototype.trim;
export const __tbStringIncludes = String.prototype.includes;
export const __tbStringStartsWith = String.prototype.startsWith;
export const __tbStringEndsWith = String.prototype.endsWith;
export const __tbStringToLowerCase = String.prototype.toLowerCase;
// https://infra.spec.whatwg.org/#ascii-lowercase
export const __tbAsciiLower = value => __tbStringCtor(value).replace(/[A-Z]/g, c => c.toLowerCase());
// https://webidl.spec.whatwg.org/#es-DOMString
export const __tbToDOMString = value => {
  if (typeof value === 'symbol') {
    throw new TypeError('Cannot convert a Symbol value to a string');
  }
  return __tbStringCtor(value);
};
export const __tbMapConstructor = Map;
export const __tbMapGet = Map.prototype.get;
export const __tbMapSet = Map.prototype.set;
const __tbMapHas = Map.prototype.has;
const __tbMapDelete = Map.prototype.delete;
const __tbMapClear = Map.prototype.clear;
const __tbMapKeys = Map.prototype.keys;
const __tbMapValues = Map.prototype.values;
export const __tbMapEntries = Map.prototype.entries;
const __tbMapSize = Object.getOwnPropertyDescriptor(Map.prototype, 'size').get;
export const __tbMapNext = Object.getPrototypeOf(new Map().entries()).next;
export const __tbFreeze = Object.freeze;
export const __tbPrivateMap = function() {
  const map = new __tbMapConstructor();
  const iterator = method => {
    const inner = __tbApply(method, map, []);
    return {
      next() {
        const result = __tbApply(__tbMapNext, inner, []);
        if (!result.done && method === __tbMapEntries) {
          const entry = result.value;
          __tbSetPrototypeOf(entry, null);
          __tbDefineProperty(entry, __tbIteratorSymbol, { __proto__: null, value: () => __tbArray.iterator(entry) });
        }
        return result;
      },
      [__tbIteratorSymbol]() { return this; },
    };
  };
  const facade = {
    __proto__: null,
    get size() { return __tbApply(__tbMapSize, map, []); },
    get(key) { return __tbApply(__tbMapGet, map, [key]); },
    set(key, value) { __tbApply(__tbMapSet, map, [key, value]); return facade; },
    has(key) { return __tbApply(__tbMapHas, map, [key]); },
    delete(key) { return __tbApply(__tbMapDelete, map, [key]); },
    clear() { __tbApply(__tbMapClear, map, []); },
    keys() { return iterator(__tbMapKeys); },
    values() { return iterator(__tbMapValues); },
    entries() { return iterator(__tbMapEntries); },
    [__tbIteratorSymbol]() { return iterator(__tbMapEntries); },
  };
  return __tbFreeze(facade);
};
export const __tbPrivateSet = function() {
  const map = new __tbPrivateMap();
  const facade = {
    __proto__: null,
    get size() { return map.size; },
    add(value) { map.set(value, true); return facade; },
    has(value) { return map.has(value); },
    delete(value) { return map.delete(value); },
    clear() { map.clear(); },
    values() { return map.keys(); },
    [__tbIteratorSymbol]() { return map.keys(); },
  };
  return __tbFreeze(facade);
};
const __tbTypedArrayPrototype = Object.getPrototypeOf(Uint8Array.prototype);
const __tbTypedArraySet = __tbTypedArrayPrototype.set;
const __tbTypedArrayBuffer = Object.getOwnPropertyDescriptor(__tbTypedArrayPrototype, 'buffer').get;
const __tbTypedArrayByteOffset = Object.getOwnPropertyDescriptor(__tbTypedArrayPrototype, 'byteOffset').get;
export const __tbBytesCopy = (bytes, start = 0, end = bytes.length) => {
  if (end > bytes.length) end = bytes.length;
  if (start > end) start = end;
  const result = new __tbUint8Array(end - start);
  __tbApply(__tbTypedArraySet, result, [new __tbUint8Array(
    __tbApply(__tbTypedArrayBuffer, bytes, []),
    __tbApply(__tbTypedArrayByteOffset, bytes, []) + start,
    end - start,
  )]);
  return result;
};
export const __tbBytesConcat = chunks => {
  let length = 0;
  for (let index = 0; index < chunks.length; index++) length += chunks[index].length;
  const bytes = new __tbUint8Array(length);
  let offset = 0;
  for (let index = 0; index < chunks.length; index++) {
    __tbApply(__tbTypedArraySet, bytes, [chunks[index], offset]);
    offset += chunks[index].length;
  }
  return bytes;
};
__tbArray.map = (array, callback) => {
  const result = [];
  for (let index = 0; index < array.length; index++) {
    __tbDefineProperty(result, index, {
      __proto__: null,
      value: callback(array[index], index), writable: true, enumerable: true, configurable: true,
    });
  }
  return result;
};
__tbArray.slice = (array, start, end) => {
  const length = array.length;
  let first = start === undefined ? 0 : start < 0 ? Math.max(length + start, 0) : Math.min(start, length);
  let last = end === undefined ? length : end < 0 ? Math.max(length + end, 0) : Math.min(end, length);
  const result = [];
  for (; first < last; first++) {
    __tbDefineProperty(result, result.length, {
      __proto__: null, value: array[first], writable: true, enumerable: true, configurable: true,
    });
  }
  return result;
};
__tbArray.splice = (array, start, deleteCount, ...items) => {
  const length = array.length;
  let index = start < 0 ? Math.max(length + start, 0) : Math.min(start, length);
  const count = deleteCount === undefined ? length - index : Math.min(Math.max(deleteCount, 0), length - index);
  const removed = [];
  for (let offset = 0; offset < count; offset++) {
    __tbDefineProperty(removed, offset, {
      __proto__: null, value: array[index + offset], writable: true, enumerable: true, configurable: true,
    });
  }
  for (let offset = index; offset + count < length; offset++) array[offset] = array[offset + count];
  array.length = length - count;
  for (let offset = 0; offset < items.length; offset++) {
    for (let move = array.length; move > index + offset; move--) array[move] = array[move - 1];
    array[index + offset] = items[offset];
  }
  return removed;
};
__tbArray.find = (array, callback) => {
  for (let index = 0; index < array.length; index++) {
    if (callback(array[index], index)) return array[index];
  }
  return undefined;
};
__tbArray.findIndex = (array, callback) => {
  for (let index = 0; index < array.length; index++) {
    if (callback(array[index], index)) return index;
  }
  return -1;
};
__tbArray.filter = (array, callback) => {
  const result = [];
  for (let index = 0; index < array.length; index++) {
    if (callback(array[index], index)) {
      __tbDefineProperty(result, result.length, {
        __proto__: null,
        value: array[index], writable: true, enumerable: true, configurable: true,
      });
    }
  }
  return result;
};
// https://tc39.es/ecma262/#sec-object-internal-methods-and-internal-slots
const __tbClassId = host.__tbClassId;
export const __tbClassTest = instance => {
  const expected = __tbClassId(instance);
  return value => __tbClassId(value) === expected;
};
