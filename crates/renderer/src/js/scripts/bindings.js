import {
  ArrayBuffer, Boolean, Function, Number, Object, Promise, Reflect, String, Symbol, TypeError,
  Uint8Array, __tbApply, __tbArray, __tbConstruct, __tbDefineProperty,
  __tbGetOwnPropertyDescriptor, __tbGetOwnPropertyNames, __tbUint8Array,
} from './primordials.js';

export const __tbIDLString = value => {
  // https://webidl.spec.whatwg.org/#es-DOMString
  if (typeof value === 'symbol') throw new TypeError('cannot convert a Symbol to DOMString');
  return String(value);
};
const __tbIDLCharCodeAt = String.prototype.charCodeAt;
export const __tbIDLFromCharCode = String.fromCharCode;
export const __tbIDLUSVString = value => {
  // https://webidl.spec.whatwg.org/#es-USVString
  const string = __tbIDLString(value);
  let result = '';
  for (let index = 0; index < string.length; index++) {
    const code = __tbApply(__tbIDLCharCodeAt, string, [index]);
    if (code >= 0xd800 && code <= 0xdbff) {
      const next = __tbApply(__tbIDLCharCodeAt, string, [index + 1]);
      if (next >= 0xdc00 && next <= 0xdfff) {
        result += string[index] + string[++index];
      } else {
        result += '\ufffd';
      }
    } else {
      result += code >= 0xdc00 && code <= 0xdfff ? '\ufffd' : string[index];
    }
  }
  return result;
};
const __tbIDLDescriptors = Object.getOwnPropertyDescriptors;
export const __tbIDLDescriptor = Object.getOwnPropertyDescriptor;
const __tbIDLGet = Reflect.get;
const __tbIDLSetPrototypeOf = Object.setPrototypeOf;
const __tbIDLInstanceOf = Function.prototype[Symbol.hasInstance];
const __tbIDLTypedArray = Object.getPrototypeOf(Uint8Array.prototype);
export const __tbIDLTypedArrayTag = __tbIDLDescriptor(__tbIDLTypedArray, Symbol.toStringTag).get;
export const __tbIDLTypedArrayLength = __tbIDLDescriptor(__tbIDLTypedArray, 'length').get;
export const __tbIDLTypedArrayBuffer = __tbIDLDescriptor(__tbIDLTypedArray, 'buffer').get;
export const __tbIDLTypedArrayByteOffset = __tbIDLDescriptor(__tbIDLTypedArray, 'byteOffset').get;
export const __tbIDLTypedArrayByteLength = __tbIDLDescriptor(__tbIDLTypedArray, 'byteLength').get;
export const __tbIDLTypedArraySet = __tbIDLTypedArray.set;
export const __tbIDLDataViewBuffer = __tbIDLDescriptor(DataView.prototype, 'buffer').get;
export const __tbIDLBufferLength = __tbIDLDescriptor(ArrayBuffer.prototype, 'byteLength').get;
export const __tbIDLResizable = __tbIDLDescriptor(ArrayBuffer.prototype, 'resizable')?.get;
const __tbIDLSharedPrototype = globalThis.SharedArrayBuffer?.prototype;
const __tbIDLSharedLength = __tbIDLSharedPrototype && __tbIDLDescriptor(__tbIDLSharedPrototype, 'byteLength').get;
const __tbIDLGrowable = __tbIDLSharedPrototype && __tbIDLDescriptor(__tbIDLSharedPrototype, 'growable')?.get;
export const __tbIDLBufferSource = (value, allowShared) => {
  // https://webidl.spec.whatwg.org/#es-buffer-source-types
  let buffer;
  try {
    __tbApply(__tbIDLTypedArrayTag, value, []);
    buffer = __tbApply(__tbIDLTypedArrayBuffer, value, []);
  } catch {
    buffer = undefined;
  }
  if (buffer === undefined) {
    try {
      buffer = __tbApply(__tbIDLDataViewBuffer, value, []);
    } catch {
      throw new TypeError('value is not an ArrayBufferView');
    }
  }
  let shared = false;
  try { __tbApply(__tbIDLBufferLength, buffer, []); }
  catch (error) {
    if (!allowShared || !__tbIDLSharedLength) throw error;
    __tbApply(__tbIDLSharedLength, buffer, []);
    shared = true;
  }
  if (shared) {
    if (__tbIDLGrowable && __tbApply(__tbIDLGrowable, buffer, [])) {
      throw new TypeError('growable buffers are not allowed');
    }
  } else if (__tbIDLResizable && __tbApply(__tbIDLResizable, buffer, [])) {
    throw new TypeError('resizable buffers are not allowed');
  }
  return value;
};
export const __tbIDLUint8Array = (value, allowShared) => {
  if (__tbApply(__tbIDLTypedArrayTag, value, []) !== 'Uint8Array') {
    throw new TypeError('value must be a Uint8Array');
  }
  return __tbIDLBufferSource(value, allowShared);
};
export const __tbIDLRealmUint8Array = (value, allowShared, realm) => {
  // https://webidl.spec.whatwg.org/#es-buffer-source-types
  value = __tbIDLUint8Array(value, allowShared);
  if (__tbApply(__tbIDLInstanceOf, realm.Uint8Array, [value])) return value;
  const length = __tbApply(__tbIDLTypedArrayLength, value, []);
  const copy = new realm.Uint8Array(length);
  for (let index = 0; index < length; index++) copy[index] = value[index];
  return copy;
};
export const __tbIDLResult = (value, type) => {
  if (typeof value !== type) throw new TypeError('algorithm result does not match IDL');
  return value;
};
export const __tbIDLBoolean = value => Boolean(value);
export const __tbIDLUnsignedLong = value => value >>> 0;
export const __tbIDLUnsignedLongLong = value => {
  // https://webidl.spec.whatwg.org/#es-unsigned-long-long
  const number = Number(value);
  if (!__tbIDLIsFinite(number) || number === 0) return 0;
  const truncated = Math.trunc(number);
  if (truncated < 0 || truncated >= 2 ** 64) {
    throw new TypeError('value is out of range for unsigned long long');
  }
  return truncated;
};
export const __tbIDLLong = value => value | 0;
export const __tbIDLDouble = value => Number(value);
const __tbIDLIsFinite = Number.isFinite;
export const __tbIDLRestrictedDouble = value => {
  const number = Number(value);
  if (!__tbIDLIsFinite(number)) throw new TypeError('value is not a finite double');
  return number;
};
export const __tbIDLEnum = (value, keywords) => {
  const string = __tbIDLString(value);
  for (let index = 0; index < keywords.length; index++) {
    if (string === keywords[index]) return string;
  }
  throw new TypeError('value is not a valid enumeration keyword');
};
export const __tbIDLSequence = (value, convert) => {
  // https://webidl.spec.whatwg.org/#es-sequence
  if (value === null || (typeof value !== 'object' && typeof value !== 'function')) {
    throw new TypeError('value is not iterable');
  }
  const iteratorMethod = value[Symbol.iterator];
  if (typeof iteratorMethod !== 'function') throw new TypeError('value is not iterable');
  // https://tc39.es/ecma262/#sec-getiteratorfrommethod
  const iterator = __tbApply(iteratorMethod, value, []);
  if (iterator === null || (typeof iterator !== 'object' && typeof iterator !== 'function')) {
    throw new TypeError('iterator is not an object');
  }
  const next = iterator.next;
  const result = [];
  while (true) {
    const step = __tbApply(next, iterator, []);
    if (step === null || (typeof step !== 'object' && typeof step !== 'function')) {
      throw new TypeError('iterator result is not an object');
    }
    if (step.done) return result;
    __tbArray.push(result, convert(step.value));
  }
};
export const __tbIDLSequenceResult = (value, convert) => {
  const result = [];
  for (let index = 0; index < value.length; index++) {
    result[result.length] = convert(value[index]);
  }
  return result;
};
export const __tbIDLFrozenArrayResult = (value, convert) =>
  Object.freeze(__tbIDLSequenceResult(value, convert));
export const __tbIDLPromise = (value, convert) => Promise.resolve(value).then(convert);
export const __tbIDLResultNumber = value => {
  if (typeof value !== 'number') throw new TypeError('algorithm result does not match IDL');
  return value;
};
export const __tbIDLResultEnum = (value, keywords) => {
  if (typeof value !== 'string') throw new TypeError('algorithm result does not match IDL');
  for (let index = 0; index < keywords.length; index++) {
    if (value === keywords[index]) return value;
  }
  throw new TypeError('algorithm result is not an enumeration keyword');
};
export const __tbIDLResultDictionary = (value, fields) => {
  // https://webidl.spec.whatwg.org/#es-to-js-dictionary
  const result = {};
  for (let index = 0; index < fields.length; index++) {
    const name = fields[index][0];
    const member = value[name];
    if (member === undefined) continue;
    __tbDefineProperty(result, name, {
      __proto__: null,
      value: fields[index][1](member), writable: true, enumerable: true, configurable: true,
    });
  }
  return result;
};
export const __tbIDLDictionary = (value, fields) => {
  // https://webidl.spec.whatwg.org/#es-dictionary
  if (value === null || value === undefined) value = {};
  if (typeof value !== 'object' && typeof value !== 'function') {
    throw new TypeError('value is not a dictionary');
  }
  const result = {};
  for (let index = 0; index < fields.length; index++) {
    const name = fields[index][0];
    const member = value[name];
    if (member === undefined) {
      if (fields[index][2]) throw new TypeError(name + ' is required');
      continue;
    }
    result[name] = fields[index][1](member);
  }
  return result;
};
const __tbPlatformPrototypes = host.slots('tinybrowser.platform');
// https://webidl.spec.whatwg.org/#define-the-global-property-references
export const __tbDefineInterface = (name, value) => {
  // https://html.spec.whatwg.org/multipage/structured-data.html#structuredserializeinternal
  if (typeof value === 'function') __tbPlatformPrototypes.set(value.prototype, true);
  __tbDefineProperty(globalThis, name, {
    __proto__: null, value, writable: true, enumerable: false, configurable: true,
  });
};
// https://webidl.spec.whatwg.org/#SecureContext
export const __tbDefineSecureInterface = (name, value) => {
  if (host.__tbSecureContext === true) __tbDefineInterface(name, value);
};
// https://webidl.spec.whatwg.org/#Exposed
export const __tbDefineWindowInterface = (name, value) => {
  if (host.__tbIsWorker !== true) __tbDefineInterface(name, value);
};
// https://webidl.spec.whatwg.org/#define-the-attributes
export const __tbDefineGlobalAttribute = (name, get) => {
  __tbDefineProperty(globalThis, name, {
    __proto__: null, get, set: undefined, enumerable: true, configurable: true,
  });
};
// https://webidl.spec.whatwg.org/#Replaceable
export const __tbDefineReplaceableGlobalAttribute = (name, get) => {
  __tbDefineProperty(globalThis, name, {
    __proto__: null,
    get,
    set(value) {
      __tbDefineProperty(globalThis, name, {
        __proto__: null, value, writable: true, enumerable: true, configurable: true,
      });
    },
    enumerable: true,
    configurable: true,
  });
};
// https://webidl.spec.whatwg.org/#SecureContext
export const __tbDefineSecureGlobalAttribute = (name, get) => {
  if (host.__tbSecureContext === true) __tbDefineGlobalAttribute(name, get);
};
// https://webidl.spec.whatwg.org/#define-the-attributes
export const __tbDefineMember = (value, name, get) => {
  __tbDefineProperty(value.prototype, name, {
    __proto__: null, get, set: undefined, enumerable: true, configurable: true,
  });
};
// https://webidl.spec.whatwg.org/#define-the-operations
export const __tbDefineMethod = (value, name, method) => {
  __tbDefineProperty(value.prototype, name, {
    __proto__: null, value: method, writable: true, enumerable: true, configurable: true,
  });
};
// https://webidl.spec.whatwg.org/#interface-prototype-object
export const __tbDefineEnumerableMembers = prototype => {
  const names = __tbGetOwnPropertyNames(prototype);
  for (let index = 0; index < names.length; index++) {
    const name = names[index];
    if (name === 'constructor') continue;
    const descriptor = __tbGetOwnPropertyDescriptor(prototype, name);
    descriptor.enumerable = true;
    __tbDefineProperty(prototype, name, descriptor);
  }
};
export const __tbInstallInterface = (implementation, name, construction, members) => {
  // https://webidl.spec.whatwg.org/#es-interface
  const brand = host.slots('webidl.' + name);
  const realm = { Uint8Array: __tbUint8Array };
  const secureContext = host.__tbSecureContext === true;
  const algorithms = __tbIDLDescriptors(implementation.prototype);
  // https://webidl.spec.whatwg.org/#interface-prototype-object
  const prototype = {};
  for (const member of members) {
    if (member.exposure.secureContext && !secureContext) continue;
    const descriptor = algorithms[member.name];
    const algorithm = member.kind === 'method' ? descriptor.value : descriptor[member.kind];
    const operation = {
      invoke(...args) {
        // https://webidl.spec.whatwg.org/#es-operations
        // https://webidl.spec.whatwg.org/#es-attributes
        if (!brand.has(this)) throw new TypeError('Illegal invocation');
        if (args.length < member.count) {
          throw new TypeError(name + ': insufficient arguments');
        }
        return member.result(__tbApply(algorithm, this, member.convert(args)), brand.get(this));
      },
    }.invoke;
    __tbDefineProperty(operation, 'name', { __proto__: null, value: member.kind === 'method' ? member.name : member.kind + ' ' + member.name, configurable: true });
    __tbDefineProperty(operation, 'length', { __proto__: null, value: member.count, configurable: true });
    const property = { __proto__: null, enumerable: true, configurable: true };
    if (member.kind === 'method') {
      property.value = operation;
      property.writable = true;
    } else {
      const prior = __tbIDLDescriptor(prototype, member.name);
      property.get = member.kind === 'get' ? operation : prior?.get;
      property.set = member.kind === 'set' ? operation : prior?.set;
    }
    __tbDefineProperty(prototype, member.name, property);
  }
  const constructor = function(...args) {
    // https://webidl.spec.whatwg.org/#es-interface-call
    if (new.target === undefined || construction === null) throw new TypeError('Illegal constructor');
    if (args.length < construction[0]) throw new TypeError(name + ': insufficient arguments');
    const converted = construction[1](args);
    // https://webidl.spec.whatwg.org/#internally-create-a-new-object-implementing-the-interface
    const target = __tbIDLGet(new.target, 'prototype');
    const value = __tbConstruct(implementation, [converted], implementation);
    const chosen = target !== null && (typeof target === 'object' || typeof target === 'function')
      ? target
      : prototype;
    __tbIDLSetPrototypeOf(value, chosen);
    brand.set(value, realm);
    return value;
  };
  __tbDefineProperty(constructor, 'name', { __proto__: null, value: name, configurable: true });
  __tbDefineProperty(constructor, 'length', { __proto__: null, value: construction === null ? 0 : construction[0], configurable: true });
  __tbDefineProperty(constructor, 'prototype', { __proto__: null, value: prototype, writable: false });
  __tbDefineProperty(prototype, 'constructor', { __proto__: null, value: constructor, writable: true, configurable: true });
  __tbDefineProperty(prototype, Symbol.toStringTag, { __proto__: null, value: name, configurable: true });
  if (construction === null) {
    const instance = __tbIDLSetPrototypeOf({}, prototype);
    brand.set(instance, realm);
    return [constructor, instance];
  }
  return constructor;
};
export const __tbInstallGlobal = (implementation, name, construction, members, secureOnly) => {
  // https://webidl.spec.whatwg.org/#es-interfaces
  const value = __tbInstallInterface(implementation, name, construction, members);
  if (!secureOnly || host.__tbSecureContext === true) {
    const global = construction === null ? value[0] : value;
    __tbDefineProperty(globalThis, name, {
      __proto__: null, value: global, writable: true, configurable: true,
    });
  }
  return value;
};
export const __tbBrand = (value, slots, message) => {
  const data = slots.get(value);
  if (data === undefined) throw new TypeError(message === undefined ? 'Illegal invocation' : message);
  return data;
};
// https://webidl.spec.whatwg.org/#implements — slots are shared between realms, so this also recognizes an object of another window
export const __tbHasBrand = (value, slots) =>
  value !== null && (typeof value === 'object' || typeof value === 'function') && slots.has(value);
export const __tbWindowData = host.slots('tinybrowser.window.data');
export const __tbIsWindow = value =>
  value === globalThis ||
  (value !== null && typeof value === 'object' && __tbWindowData.get(value) !== undefined);
// https://webidl.spec.whatwg.org/#dfn-create-operation-function
export const __tbCheckWindowReceiver = (value, operation) => {
  if (value === undefined || value === null || __tbIsWindow(value)) return;
  throw new TypeError(`Failed to execute '${operation}' on 'Window': Illegal invocation`);
};
