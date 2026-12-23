import { __tbBrand, __tbWindowData } from '../bindings.js';
import {
  Array, ArrayBuffer, Boolean, Date, Error, Map, Number, Object, Promise, RegExp, Set, String,
  Symbol, TypeError, Uint8Array, WeakMap, WeakSet, __tbApply, __tbArray, __tbArrayFrom,
  __tbConstruct, __tbDefineProperty, __tbEventEntry, __tbFreeze, __tbHasOwnProperty, __tbIsArray,
  __tbIsArrayBufferView, __tbJsonParse, __tbJsonStringify, __tbPrivateArray, __tbPrivateMap,
  __tbPrivateSet, __tbSetPrototypeOf, __tbUint8Array,
} from '../primordials.js';
import { __tbBase64Encode, __tbIsArrayBuffer } from './encoding.js';
import { __tbEventConstructor, __tbEventTargetConstructor } from './constructors.js';
import { __tbBlobData, __tbFileData, __tbFileListData } from './file_data.js';
import { __tbIsReadableStream } from './stream_data.js';
import defer * as streams from './streams.js';

// https://html.spec.whatwg.org/multipage/web-messaging.html#messageevent
const __tbMessageEventData = host.slots.event('tinybrowser.messageevent.data', 'data');
const __tbFreshMessageEvent = () => ({
  data: null, origin: '', lastEventId: '', source: null, ports: __tbFreeze([]),
});
export const __tbMessageEventConstructor = globalThis.MessageEvent = class MessageEvent extends Event {
  constructor(type, init) {
    const eventInit = init === undefined ? {} : Object(init);
    const event = __tbConstruct(__tbEventConstructor, [String(type), eventInit], new.target);
    __tbMessageEventData.set(event, {
        data: __tbApply(__tbHasOwnProperty, eventInit, ['data']) ? eventInit.data : null,
        origin: eventInit.origin === undefined ? '' : String(eventInit.origin),
        lastEventId: eventInit.lastEventId === undefined ? '' : String(eventInit.lastEventId),
        source: eventInit.source === undefined ? null : eventInit.source,
        ports: eventInit.ports === undefined ? __tbFreeze([]) : __tbFreeze(__tbArrayFrom(eventInit.ports)),
    });
    return event;
  }
  get data() { return __tbEventEntry(this, __tbMessageEventData, __tbFreshMessageEvent).data; }
  get origin() { return __tbEventEntry(this, __tbMessageEventData, __tbFreshMessageEvent).origin; }
  get lastEventId() { return __tbEventEntry(this, __tbMessageEventData, __tbFreshMessageEvent).lastEventId; }
  get source() { return __tbEventEntry(this, __tbMessageEventData, __tbFreshMessageEvent).source; }
  get ports() { return __tbEventEntry(this, __tbMessageEventData, __tbFreshMessageEvent).ports; }
};
Object.defineProperty(globalThis.MessageEvent.prototype, Symbol.toStringTag, { value: 'MessageEvent', writable: false, enumerable: false, configurable: true });
// https://html.spec.whatwg.org/multipage/structured-data.html#structuredserializeinternal
export const __tbPayloadVersion = 'tb1:';
export const __tbPlatform = host.slots('tinybrowser.platform');
const __tbCryptoKeyData = host.slots('tinybrowser.cryptokey.data');
const __tbPortData = host.slots('tinybrowser.messageport.data');
// https://html.spec.whatwg.org/multipage/browsers.html#the-origin-interface
host.__tbSetEventMessage = (event, payload, ports) => {
  __tbMessageEventData.get(event).message = { payload, ports };
};
host.__tbOriginOfMessageEvent = event => {
  const entry = __tbMessageEventData.get(event);
  if (entry === undefined) return undefined;
  if (entry.source === null) return null;
  return entry.origin;
};

// https://html.spec.whatwg.org/multipage/browsers.html#the-origin-interface
host.__tbWindowProxyAccess = value => {
  if (value === null || (typeof value !== 'object' && typeof value !== 'function')) {
    return undefined;
  }
  // https://html.spec.whatwg.org/multipage/browsers.html#the-origin-interface
  if (value === globalThis) return undefined;
  const entry = __tbWindowData.get(value);
  if (entry === undefined || entry.frame === undefined) return undefined;
  return host.__tbFrameSameOrigin(entry.frame) ? 'same' : 'cross';
};


const __tbCloneFailure = () => new globalThis.DOMException('The object could not be cloned.', 'DataCloneError');
export const __tbBase64Bytes = text => {
  const binary = globalThis.atob(text);
  const bytes = new Uint8Array(binary.length);
  for (let index = 0; index < binary.length; index++) bytes[index] = binary.charCodeAt(index);
  return bytes;
};
const __tbProbe = (read, value) => {
  try { read(value); return true; } catch (error) { return false; }
};
export const __tbIsDate = value => __tbProbe(candidate => Date.prototype.getTime.call(candidate), value);
const __tbIsRegExp = value => __tbProbe(candidate => Object.getOwnPropertyDescriptor(RegExp.prototype, 'source').get.call(candidate), value);
const __tbIsMap = value => __tbProbe(candidate => Object.getOwnPropertyDescriptor(Map.prototype, 'size').get.call(candidate), value);
const __tbIsSet = value => __tbProbe(candidate => Object.getOwnPropertyDescriptor(Set.prototype, 'size').get.call(candidate), value);
export const __tbIsDataView = value => __tbProbe(candidate => Object.getOwnPropertyDescriptor(DataView.prototype, 'byteLength').get.call(candidate), value);
const __tbTypedArrayPrototype = Object.getPrototypeOf(Uint8Array.prototype);
export const __tbIsTypedArray = value => __tbProbe(candidate => Object.getOwnPropertyDescriptor(__tbTypedArrayPrototype, 'length').get.call(candidate), value);
const __tbIsBoxedBoolean = value => __tbProbe(candidate => Boolean.prototype.valueOf.call(candidate), value);
const __tbIsBoxedNumber = value => __tbProbe(candidate => Number.prototype.valueOf.call(candidate), value);
const __tbIsBoxedString = value => __tbProbe(candidate => String.prototype.valueOf.call(candidate), value);
const __tbIsBoxedBigInt = value => typeof BigInt === 'function'
  && __tbProbe(candidate => BigInt.prototype.valueOf.call(candidate), value);
// https://html.spec.whatwg.org/multipage/structured-data.html#serializable-objects
const __tbImageDataPrototype = typeof globalThis.ImageData === 'function'
  ? globalThis.ImageData.prototype
  : null;
// https://html.spec.whatwg.org/multipage/structured-data.html#structureddeserialize
const __tbHasPrototype = (value, prototype) => {
  if (value === null || (typeof value !== 'object' && typeof value !== 'function')) {
    return false;
  }
  for (let object = Object.getPrototypeOf(value); object !== null; object = Object.getPrototypeOf(object)) {
    if (object === prototype) return true;
  }
  return false;
};
const __tbIsImageData = value => __tbImageDataPrototype !== null
  && __tbHasPrototype(value, __tbImageDataPrototype);
const __tbImageBitmapPrototype = typeof globalThis.ImageBitmap === 'function'
  ? globalThis.ImageBitmap.prototype
  : null;
const __tbIsImageBitmap = value => __tbImageBitmapPrototype !== null
  && __tbHasPrototype(value, __tbImageBitmapPrototype)
  && typeof value.__tbBitmap === 'number';
// https://html.spec.whatwg.org/multipage/structured-data.html#structureddeserialize
const __tbCloneIntrinsic = name =>
  typeof globalThis[name] === 'function' ? globalThis[name] : undefined;
const __tbBlobCtor = __tbCloneIntrinsic('Blob');
const __tbFileCtor = __tbCloneIntrinsic('File');
const __tbImageDataCtor = __tbCloneIntrinsic('ImageData');
const __tbOffscreenCanvasCtor = __tbCloneIntrinsic('OffscreenCanvas');
const __tbDomExceptionCtor = __tbCloneIntrinsic('DOMException');
const __tbUint8ClampedCtor = globalThis.Uint8ClampedArray;
const __tbViewCtors = Object.create(null);
for (const name of [
  'Int8Array', 'Uint8Array', 'Uint8ClampedArray', 'Int16Array', 'Uint16Array',
  'Int32Array', 'Uint32Array', 'Float32Array', 'Float64Array',
  'BigInt64Array', 'BigUint64Array',
]) {
  if (typeof globalThis[name] === 'function') __tbViewCtors[name] = globalThis[name];
}
if (typeof globalThis.Float16Array === 'function') {
  __tbViewCtors.Float16Array = globalThis.Float16Array;
}
const __tbErrorCtors = Object.create(null);
for (const name of [
  'Error', 'EvalError', 'RangeError', 'ReferenceError', 'SyntaxError',
  'TypeError', 'URIError', 'AggregateError',
]) {
  if (typeof globalThis[name] === 'function') __tbErrorCtors[name] = globalThis[name];
}
const __tbIsArrayIndex = key => {
  const number = Number(key);
  return Number.isInteger(number) && number >= 0 && number < 4294967295
    && String(number) === key;
};
// https://html.spec.whatwg.org/multipage/structured-data.html#structuredserializeinternal
const __tbIsError = value => Object.prototype.toString.call(value) === '[object Error]'
  && value[Symbol.toStringTag] === undefined;
const __tbIsWeakMap = value => __tbProbe(candidate => WeakMap.prototype.has.call(candidate, candidate), value);
const __tbIsWeakSet = value => __tbProbe(candidate => WeakSet.prototype.has.call(candidate, candidate), value);
const __tbIsPromise = value => typeof Promise === 'function' && Object.prototype.toString.call(value) === '[object Promise]';
const __tbIsWeakRef = value => typeof WeakRef === 'function' && Object.prototype.toString.call(value) === '[object WeakRef]';
const __tbHasInternalSlots = value => __tbIsPromise(value) || __tbIsWeakMap(value)
  || __tbIsWeakSet(value) || __tbIsWeakRef(value);

const __tbNumberWire = value => {
  if (value !== value) return 'NaN';
  if (value === Infinity) return 'Infinity';
  if (value === -Infinity) return '-Infinity';
  if (value === 0 && 1 / value === -Infinity) return '-0';
  return value;
};
const __tbNumberValue = wire => wire === 'NaN' ? NaN
  : wire === 'Infinity' ? Infinity
  : wire === '-Infinity' ? -Infinity
  : wire === '-0' ? -0
  : wire;

// https://webidl.spec.whatwg.org/#es-sequence
const __tbTransferList = transfer => {
  if (transfer === undefined) return [];
  if (transfer === null || typeof transfer !== 'object' || typeof transfer[Symbol.iterator] !== 'function') {
    throw new TypeError('The transfer list must be an iterable object');
  }
  const items = Array.from(transfer);
  // https://webidl.spec.whatwg.org/#es-object
  for (const item of items) {
    if (item === null || (typeof item !== 'object' && typeof item !== 'function')) {
      throw new TypeError('The transfer list must contain only objects');
    }
  }
  return items;
};

// https://webidl.spec.whatwg.org/#dfn-overload-resolution-algorithm
export const __tbPostMessageTransfer = transfer => {
  if (transfer !== null && typeof transfer === 'object'
      && typeof transfer[Symbol.iterator] === 'function') {
    return transfer;
  }
  if (transfer === null || transfer === undefined) return undefined;
  return transfer.transfer;
};

const __tbStartStreamTransfer = (stream, port) => {
  let reader;
  try {
    reader = stream.getReader();
  } catch (error) {
    throw __tbCloneFailure();
  }
  let busy = false;
  let closed = false;
  const finish = (kind, value) => {
    if (closed) return;
    closed = true;
    try { port.postMessage([kind, value]); } catch (error) { /* the peer is gone */ }
    port.close();
  };
  port.onmessage = event => {
    const message = event.data;
    if (message === 'pull') {
      if (busy || closed) return;
      busy = true;
      reader.read().then(step => {
        busy = false;
        if (step.done) {
          finish('close');
        } else {
          try {
            port.postMessage(['chunk', step.value]);
          } catch (error) {
            finish('error', error);
          }
        }
      }, error => {
        busy = false;
        finish('error', error);
      });
    } else if (__tbIsArray(message) && message[0] === 'cancel') {
      if (closed) return;
      closed = true;
      reader.cancel(message[1]).catch(() => {});
      port.close();
    }
  };
};

// https://html.spec.whatwg.org/multipage/structured-data.html#structuredserializewithtransfer
export const __tbEncode = (value, transfer, sourcePort) => {
  host.__tbBeginSharedSerialization();
  let encoded;
  try {
    encoded = __tbSerialize(value, transfer, sourcePort);
  } catch (error) {
    host.__tbAbortSharedSerialization();
    throw error;
  }
  host.__tbFinishSharedSerialization();
  return encoded;
};

const __tbSerialize = (value, transfer, sourcePort) => {
  const buffers = new __tbPrivateMap();
  const transferred = new __tbPrivateMap();
  const streamIndexes = new __tbPrivateMap();
  const pendingStreams = __tbPrivateArray();
  const canvases = new __tbPrivateMap();
  const transferredBitmaps = new __tbPrivateSet();
  const bitmapDescriptors = new __tbPrivateMap();
  for (const item of __tbTransferList(transfer)) {
    if (item instanceof ArrayBuffer) {
      if (buffers.has(item)) throw new globalThis.DOMException('Transfer list contains duplicate buffers', 'DataCloneError');
      if (typeof item.transfer !== 'function') throw new globalThis.DOMException('The buffer is not transferable', 'DataCloneError');
      buffers.set(item, -1);
    } else if (item instanceof __tbMessagePortConstructor) {
      if (item === sourcePort) throw new globalThis.DOMException('Cannot transfer the source port', 'DataCloneError');
      const itemData = __tbBrand(item, __tbPortData);
      if (itemData.closed) throw new globalThis.DOMException('Cannot transfer a detached MessagePort', 'DataCloneError');
      if (transferred.has(item)) throw new globalThis.DOMException('Transfer list contains duplicate ports', 'DataCloneError');
      transferred.set(item, itemData.id);
    } else if (__tbIsReadableStream(item)) {
      // https://streams.spec.whatwg.org/#readable-stream-transfer
      if (item.locked) {
        throw new globalThis.DOMException('Cannot transfer a locked ReadableStream', 'DataCloneError');
      }
      if (streamIndexes.has(item)) {
        throw new globalThis.DOMException('Transfer list contains duplicate streams', 'DataCloneError');
      }
      streamIndexes.set(item, -1);
    } else if (typeof globalThis.OffscreenCanvas === 'function'
               && item instanceof globalThis.OffscreenCanvas) {
      if (canvases.has(item)) {
        throw new globalThis.DOMException('Transfer list contains duplicate canvases', 'DataCloneError');
      }
      if (host.__tbOffscreenDetached(item)) {
        throw new globalThis.DOMException('Cannot transfer a detached OffscreenCanvas', 'DataCloneError');
      }
      // https://html.spec.whatwg.org/multipage/structured-data.html#structuredserializeinternal
      if (host.__tbOffscreenHasContext(item)) {
        throw new globalThis.DOMException('Cannot transfer an OffscreenCanvas with a context', 'InvalidStateError');
      }
      canvases.set(item, -1);
    } else if (__tbIsImageBitmap(item)) {
      if (transferredBitmaps.has(item)) {
        throw new globalThis.DOMException('Transfer list contains duplicate bitmaps', 'DataCloneError');
      }
      if (host.__tbImageBitmapPixels(item) == null) {
        throw new globalThis.DOMException('Cannot transfer a detached ImageBitmap', 'DataCloneError');
      }
      transferredBitmaps.add(item);
    } else {
      throw new globalThis.DOMException('Value not transferable', 'DataCloneError');
    }
  }
  const nodes = __tbPrivateArray();
  const seen = new __tbPrivateMap();
  const slot = descriptor => {
    if (descriptor !== null) __tbSetPrototypeOf(descriptor, null);
    const index = nodes.length;
    __tbArray.push(nodes, descriptor);
    return index;
  };
  const encode = input => {
    if (input === null) return slot(['null']);
    const kind = typeof input;
    if (kind === 'undefined') return slot(['undefined']);
    if (kind === 'boolean') return slot(['boolean', input]);
    if (kind === 'number') return slot(['number', __tbNumberWire(input)]);
    if (kind === 'string') return slot(['string', input]);
    if (kind === 'bigint') return slot(['bigint', String(input)]);
    if (kind === 'function' || kind === 'symbol') throw __tbCloneFailure();
    if (seen.has(input)) return seen.get(input);
    // https://html.spec.whatwg.org/multipage/structured-data.html#structuredserializeinternal
    if (__tbWindowData.get(input) !== undefined) throw __tbCloneFailure();
    if (transferred.has(input)) {
      const index = slot(['port', transferred.get(input)]);
      seen.set(input, index);
      return index;
    }
    if (__tbIsReadableStream(input)) {
      // https://streams.spec.whatwg.org/#readable-stream-transfer
      if (!streamIndexes.has(input)) throw __tbCloneFailure();
      const channel = new globalThis.MessageChannel();
      const id = __tbBrand(channel.port2, __tbPortData).id;
      const index = slot(['stream', id]);
      transferred.set(channel.port2, id);
      __tbArray.push(pendingStreams, { __proto__: null, stream: input, port: channel.port1 });
      seen.set(input, index);
      return index;
    }
    if (buffers.has(input)) {
      const index = slot(null);
      seen.set(input, index);
      buffers.set(input, index);
      return index;
    }
    if (canvases.has(input)) {
      const index = slot(['offscreen', input.width, input.height]);
      seen.set(input, index);
      canvases.set(input, index);
      return index;
    }
    if (typeof globalThis.OffscreenCanvas === 'function'
        && input instanceof globalThis.OffscreenCanvas) {
      // https://html.spec.whatwg.org/multipage/structured-data.html#structuredserializeinternal
      throw __tbCloneFailure();
    }
    if (__tbBlobData.get(input) !== undefined) {
      const blob = __tbBlobData.get(input);
       const bytes = __tbBase64Encode(blob.bytes);
      let descriptor;
      if (__tbFileData.get(input) !== undefined) {
        const file = __tbFileData.get(input);
        descriptor = ['file', file.name, blob.type, file.lastModified, bytes];
      } else {
        descriptor = ['blob', blob.type, bytes];
      }
      const index = slot(descriptor);
      seen.set(input, index);
      return index;
    }
    // https://w3c.github.io/webcrypto/#cryptokey-interface-clone
    const cryptoKey = __tbCryptoKeyData.has(input) ? host.__tbSerializeCryptoKey(input) : undefined;
    if (cryptoKey !== undefined) {
      const index = slot(cryptoKey);
      seen.set(input, index);
      return index;
    }
    // https://w3c.github.io/FileAPI/#filelist-section
    if (__tbFileListData.get(input) !== undefined) {
      const files = __tbFileListData.get(input).files;
      const index = slot(null);
      seen.set(input, index);
      const entries = __tbPrivateArray();
      for (let item = 0; item < files.length; item++) {
        __tbArray.push(entries, encode(files[item]));
      }
      nodes[index] = __tbSetPrototypeOf(['filelist', entries], null);
      return index;
    }
    // https://html.spec.whatwg.org/multipage/structured-data.html#serializable-objects
    if (__tbIsImageData(input)) {
      const index = slot([
        'imagedata', input.width, input.height,
        __tbBase64Encode(new __tbUint8Array(input.data.buffer, input.data.byteOffset, input.data.byteLength)),
      ]);
      seen.set(input, index);
      return index;
    }
    // https://html.spec.whatwg.org/multipage/structured-data.html#serializable-objects
    if (__tbIsImageBitmap(input)) {
      let descriptor = bitmapDescriptors.get(input);
      if (descriptor === undefined) {
        const pixels = host.__tbImageBitmapPixels(input);
        if (pixels === null || pixels === undefined) throw __tbCloneFailure();
        descriptor = [
          'bitmap', input.width, input.height, input.__tbOriginClean === true,
          __tbBase64Encode(new __tbUint8Array(pixels.buffer, pixels.byteOffset, pixels.byteLength)),
        ];
        bitmapDescriptors.set(input, descriptor);
      }
      const index = slot(descriptor);
      seen.set(input, index);
      return index;
    }
    if (__tbIsArrayBuffer(input)) {
      let view;
      try {
        view = new Uint8Array(input);
      } catch (error) {
        throw __tbCloneFailure();
      }
      const index = slot([
        'buffer', __tbBase64Encode(view), input.maxByteLength, input.resizable === true,
      ]);
      seen.set(input, index);
      return index;
    }
    if (typeof SharedArrayBuffer === 'function' && input instanceof SharedArrayBuffer) {
      // https://html.spec.whatwg.org/multipage/structured-data.html#structuredserializeinternal
      if (host.__tbCrossOriginIsolated !== true) throw __tbCloneFailure();
      // https://html.spec.whatwg.org/multipage/structured-data.html#structuredserializeinternal
      const id = host.__tbRegisterSharedBuffer(input);
      if (id === undefined || id === null) throw __tbCloneFailure();
      const growable = input.growable === true;
      const index = slot([
        'shared', id, input.byteLength, growable ? input.maxByteLength : 0,
      ]);
      seen.set(input, index);
      return index;
    }
    // https://tc39.es/ecma262/#sec-arraybuffer.isview
    if (__tbIsArrayBufferView(input)) {
      // https://html.spec.whatwg.org/multipage/structured-data.html#structuredserializeinternal
      if (host.__tbIsOutOfBoundsView(input)) throw __tbCloneFailure();
      const tag = Object.prototype.toString.call(input);
      const viewKind = tag.slice(8, -1);
      let buffer;
      let byteOffset;
      let byteLength;
      try {
        buffer = input.buffer;
        byteOffset = input.byteOffset;
        byteLength = input.byteLength;
      } catch (error) {
        throw __tbCloneFailure();
      }
      // https://html.spec.whatwg.org/multipage/structured-data.html#structuredserializeinternal
      if (byteOffset + byteLength > buffer.byteLength) throw __tbCloneFailure();
      // https://tc39.es/ecma262/#sec-arraybuffer.prototype.resize
      const tracked = buffer.resizable === true
        && byteOffset === 0 && byteLength === buffer.byteLength;
      const encoded = encode(buffer);
      const descriptor = viewKind === 'DataView'
        ? ['view', encoded, 'DataView', byteOffset, byteLength, tracked]
        : ['view', encoded, viewKind, byteOffset, input.length, tracked];
      const index = slot(descriptor);
      seen.set(input, index);
      return index;
    }
    // https://html.spec.whatwg.org/multipage/structured-data.html#serializable-objects
    if (Object.prototype.toString.call(input) === '[object DOMException]') {
      return slot(['domexception', String(input.name), String(input.message)]);
    }
    if (__tbPortData.has(input)) throw __tbCloneFailure();
    for (let object = input; object !== null; object = Object.getPrototypeOf(object)) {
      if (__tbPlatform.has(object)) throw __tbCloneFailure();
    }
    // https://html.spec.whatwg.org/multipage/structured-data.html#structuredserializeinternal
    if (__tbHasInternalSlots(input)) throw __tbCloneFailure();
    if (__tbIsDate(input)) return slot(['date', __tbNumberWire(input.getTime())]);
    if (__tbIsRegExp(input)) return slot(['regexp', input.source, input.flags]);
    if (__tbIsError(input)) {
      const index = slot(null);
      seen.set(input, index);
      // https://html.spec.whatwg.org/multipage/structured-data.html#structuredserializeinternal
      const hasMessage = __tbHasOwnProperty.call(input, 'message');
      const cause = __tbHasOwnProperty.call(input, 'cause') ? encode(input.cause) : null;
      nodes[index] = __tbSetPrototypeOf([
        'error',
        String(input.name),
        hasMessage ? String(input.message) : '',
        hasMessage,
        cause,
      ], null);
      return index;
    }
    if (__tbIsBoxedBoolean(input)) return slot(['boxed', 'Boolean', input.valueOf()]);
    if (__tbIsBoxedNumber(input)) return slot(['boxed', 'Number', __tbNumberWire(input.valueOf())]);
    if (__tbIsBoxedString(input)) return slot(['boxed', 'String', input.valueOf()]);
    if (__tbIsBoxedBigInt(input)) return slot(['boxedbigint', String(input.valueOf())]);
    if (__tbIsMap(input)) {
      const index = slot(null);
      seen.set(input, index);
      const entries = __tbPrivateArray();
      for (const [key, entry] of input) __tbArray.push(entries, __tbSetPrototypeOf([encode(key), encode(entry)], null));
      nodes[index] = __tbSetPrototypeOf(['map', entries], null);
      return index;
    }
    if (__tbIsSet(input)) {
      const index = slot(null);
      seen.set(input, index);
      const entries = __tbPrivateArray();
      for (const entry of input) __tbArray.push(entries, encode(entry));
      nodes[index] = __tbSetPrototypeOf(['set', entries], null);
      return index;
    }
    if (Array.isArray(input)) {
      const index = slot(null);
      seen.set(input, index);
      const items = __tbPrivateArray();
      for (let item = 0; item < input.length; item++) __tbArray.push(items, encode(input[item]));
      // https://html.spec.whatwg.org/multipage/structured-data.html#structuredserializeinternal
      const properties = __tbPrivateArray();
      for (const key of Object.keys(input)) {
        if (__tbIsArrayIndex(key)) continue;
        __tbArray.push(properties, __tbSetPrototypeOf([key, encode(input[key])], null));
      }
      nodes[index] = __tbSetPrototypeOf(['array', items, properties], null);
      return index;
    }
    // https://html.spec.whatwg.org/multipage/structured-data.html#structuredserializeinternal
    const index = slot(null);
    seen.set(input, index);
    const entries = __tbPrivateArray();
    for (const key of Object.keys(input)) __tbArray.push(entries, __tbSetPrototypeOf([key, encode(input[key])], null));
    nodes[index] = __tbSetPrototypeOf(['object', entries], null);
    return index;
  };
  const root = encode(value);
  // https://html.spec.whatwg.org/multipage/structured-data.html#structuredserializewithtransfer
  for (const [buffer, index] of buffers) {
    let moved;
    try {
      moved = buffer.transfer();
    } catch (error) {
      throw new globalThis.DOMException('The buffer is already detached', 'DataCloneError');
    }
    if (index !== -1) {
      nodes[index] = __tbSetPrototypeOf([
        'buffer',
        __tbBase64Encode(new __tbUint8Array(moved)),
        moved.maxByteLength,
        moved.resizable === true,
      ], null);
    }
  }
  for (const [canvas] of canvases) {
    host.__tbOffscreenDetach(canvas);
  }
  // https://html.spec.whatwg.org/multipage/structured-data.html#structuredserializewithtransfer
  for (const bitmap of transferredBitmaps) {
    bitmap.close();
  }
  const ports = __tbPrivateArray();
  for (const [port, id] of transferred) {
    if (!host.__tbPortDetach(id)) throw new globalThis.DOMException('Cannot transfer a detached MessagePort', 'DataCloneError');
    __tbBrand(port, __tbPortData).closed = true;
    delete __tbPorts[id];
    __tbArray.push(ports, id);
  }
  for (let index = 0; index < pendingStreams.length; index++) {
    const pending = pendingStreams[index];
    __tbStartStreamTransfer(pending.stream, pending.port);
  }
  return { __proto__: null, payload: __tbPayloadVersion + __tbJsonStringify({ __proto__: null, root, nodes }), ports };
};

export const __tbDecode = (payload, ports, local) => {
  const text = String(payload);
  if (text.indexOf(__tbPayloadVersion) !== 0) throw new Error('structured clone payload mismatch');
  const wire = __tbJsonParse(text.slice(__tbPayloadVersion.length));
  const nodes = wire.nodes;
  const values = __tbPrivateArray();
  values.length = nodes.length;
  for (let index = 0; index < nodes.length; index++) {
    switch (nodes[index][0]) {
      case 'buffer': {
        const bytes = __tbBase64Bytes(nodes[index][1]);
        const resizable = nodes[index][3] === true;
        const max = typeof nodes[index][2] === 'number' ? nodes[index][2] : bytes.length;
        // https://tc39.es/ecma262/#sec-arraybuffer-constructor
        const buffer = resizable && max > bytes.length
          ? new ArrayBuffer(bytes.length, { maxByteLength: max })
          : resizable
            ? new ArrayBuffer(bytes.length, { maxByteLength: bytes.length })
            : new ArrayBuffer(bytes.length);
        new Uint8Array(buffer).set(bytes);
        values[index] = buffer;
        break;
      }
      case 'shared': {
        // https://html.spec.whatwg.org/multipage/structured-data.html#structureddeserialize
        const buffer = host.__tbCreateSharedBuffer(
          nodes[index][1], nodes[index][2], nodes[index][3], local === true);
        if (buffer === undefined || buffer === null) throw __tbCloneFailure();
        if (buffer.byteLength !== nodes[index][2]) throw __tbCloneFailure();
        if (nodes[index][3] !== 0 && buffer.maxByteLength !== nodes[index][3]) {
          throw __tbCloneFailure();
        }
        values[index] = buffer;
        break;
      }
      case 'object': values[index] = {}; break;
      case 'array': values[index] = new Array(nodes[index][1].length); break;
      case 'map': values[index] = new Map(); break;
      case 'set': values[index] = new Set(); break;
      default: values[index] = undefined; break;
    }
  }
  for (let index = 0; index < nodes.length; index++) {
    const descriptor = nodes[index];
    switch (descriptor[0]) {
      case 'view': {
        const buffer = values[descriptor[1]];
        // https://tc39.es/ecma262/#sec-arraybuffer.prototype.resize
        const tracked = descriptor[5] === true;
        if (descriptor[2] === 'DataView') {
          values[index] = tracked
            ? new DataView(buffer, descriptor[3])
            : new DataView(buffer, descriptor[3], descriptor[4]);
        } else {
          const View = __tbViewCtors[descriptor[2]];
          if (View === undefined) throw new Error(`unknown typed array ${descriptor[2]}`);
          values[index] = tracked
            ? new View(buffer, descriptor[3])
            : new View(buffer, descriptor[3], descriptor[4]);
        }
        break;
      }
      case 'undefined': values[index] = undefined; break;
      case 'null': values[index] = null; break;
      case 'boolean': values[index] = descriptor[1]; break;
      case 'number': values[index] = __tbNumberValue(descriptor[1]); break;
      case 'string': values[index] = descriptor[1]; break;
      case 'bigint': values[index] = BigInt(descriptor[1]); break;
      case 'offscreen':
        values[index] = new __tbOffscreenCanvasCtor(descriptor[1], descriptor[2]);
        break;
      case 'date': values[index] = new Date(__tbNumberValue(descriptor[1])); break;
      case 'regexp': values[index] = new RegExp(descriptor[1], descriptor[2]); break;
      case 'domexception':
        values[index] = new __tbDomExceptionCtor(descriptor[2], descriptor[1]);
        break;
      case 'error': {
        const name = descriptor[1];
        const ctor = __tbErrorCtors[name] ?? __tbErrorCtors.Error;
        values[index] = descriptor[3] ? new ctor(descriptor[2]) : new ctor();
        values[index].name = name;
        break;
      }
      case 'boxed': {
        const ctor = __tbCloneIntrinsic(descriptor[1]);
        values[index] = new ctor(__tbNumberValue(descriptor[2]));
        break;
      }
      case 'boxedbigint': values[index] = Object(BigInt(descriptor[1])); break;
      case 'blob':
        values[index] = new __tbBlobCtor([__tbBase64Bytes(descriptor[2])], { type: descriptor[1] });
        break;
      case 'file':
        values[index] = new __tbFileCtor([__tbBase64Bytes(descriptor[4])], descriptor[1], {
          type: descriptor[2], lastModified: descriptor[3],
        });
        break;
      case 'filelist': {
        break;
      }
      // https://w3c.github.io/webcrypto/#cryptokey-interface-clone
      case 'cryptokey': {
        const key = host.__tbDeserializeCryptoKey(
          descriptor[1], descriptor[2], descriptor[3], descriptor[4], descriptor[5]);
        if (key === undefined) throw __tbCloneFailure();
        values[index] = key;
        break;
      }
      case 'imagedata': {
        const bytes = __tbBase64Bytes(descriptor[3]);
        const data = new __tbUint8ClampedCtor(bytes.length);
        for (let byte = 0; byte < bytes.length; byte++) data[byte] = bytes[byte];
        values[index] = new __tbImageDataCtor(data, descriptor[1], descriptor[2]);
        break;
      }
      case 'bitmap': {
        const bytes = __tbBase64Bytes(descriptor[4]);
        const data = new __tbUint8Array(bytes.length);
        for (let byte = 0; byte < bytes.length; byte++) data[byte] = bytes[byte];
        values[index] = host.__tbImageBitmapFrom(
          descriptor[1], descriptor[2], descriptor[3], data);
        break;
      }
      case 'port': {
        const port = ports[descriptor[1]];
        if (port === undefined) throw new Error('missing transferred MessagePort');
        values[index] = port;
        break;
      }
      case 'stream': {
        const port = ports[descriptor[1]];
        if (port === undefined) throw new Error('missing transferred ReadableStream');
        values[index] = streams.__tbStreamFromPort(port);
        break;
      }
    }
  }
  // https://w3c.github.io/FileAPI/#filelist-section
  for (let index = 0; index < nodes.length; index++) {
    const descriptor = nodes[index];
    if (descriptor[0] !== 'filelist') continue;
    const files = __tbArray.map(descriptor[1], slot => values[slot]);
    values[index] = host.__tbCreateFileList(files);
  }
  for (let index = 0; index < nodes.length; index++) {
    const descriptor = nodes[index];
    switch (descriptor[0]) {
      case 'object': {
        const target = values[index];
        const entries = descriptor[1];
        for (let entry = 0; entry < entries.length; entry++) {
          const key = entries[entry][0];
          const slot = entries[entry][1];
          // https://html.spec.whatwg.org/multipage/structured-data.html#structureddeserialize
          __tbDefineProperty(target, key, {
            __proto__: null,
            value: values[slot], writable: true, enumerable: true, configurable: true,
          });
        }
        break;
      }
      case 'array': {
        const target = values[index];
        for (let item = 0; item < descriptor[1].length; item++) target[item] = values[descriptor[1][item]];
        const properties = descriptor[2] === undefined ? [] : descriptor[2];
        for (let entry = 0; entry < properties.length; entry++) {
          __tbDefineProperty(target, properties[entry][0], {
            __proto__: null,
            value: values[properties[entry][1]],
            writable: true,
            enumerable: true,
            configurable: true,
          });
        }
        break;
      }
      case 'error': {
        if (descriptor[4] !== null && descriptor[4] !== undefined) {
          values[index].cause = values[descriptor[4]];
        }
        break;
      }
      case 'map': {
        const target = values[index];
        const entries = descriptor[1];
        for (let entry = 0; entry < entries.length; entry++) target.set(values[entries[entry][0]], values[entries[entry][1]]);
        break;
      }
      case 'set': {
        const target = values[index];
        for (let entry = 0; entry < descriptor[1].length; entry++) target.add(values[descriptor[1][entry]]);
        break;
      }
    }
  }
  return values[wire.root];
};
// https://html.spec.whatwg.org/multipage/structured-data.html#dom-structuredclone
export const __tbStructuredClone = globalThis.structuredClone = function(value, options) {
  if (options != null && typeof options !== 'object') {
    throw new TypeError('The provided value is not of type StructuredSerializeOptions');
  }
  const transfer = options == null ? undefined : options.transfer;
  const encoded = __tbEncode(value, transfer, null);
  const materialized = __tbMaterializePorts(encoded.ports);
  let clone;
  try {
    clone = __tbDecode(encoded.payload, materialized.ports, true);
  } finally {
    host.__tbClearSharedBuffers();
    __tbFirePortCloses(materialized.closes);
  }
  return clone;
};

const __tbPorts = Object.create(null);

// https://html.spec.whatwg.org/multipage/web-messaging.html#disentangle
export const __tbMaterializePorts = ids => {
  const ports = { __proto__: null };
  const closes = __tbPrivateArray();
  for (let index = 0; index < ids.length; index++) {
    const id = ids[index];
    const pendingClose = host.__tbPortAdopt(id);
    if (pendingClose == null) throw new Error('missing transferred MessagePort');
    ports[id] = __tbMaterializePort(id);
    if (pendingClose) __tbArray.push(closes, id);
  }
   return { __proto__: null, ports, closes };
};
export const __tbFirePortCloses = ids => {
  for (let index = 0; index < ids.length; index++) {
    const id = ids[index];
    const port = __tbPortLookup(id);
    if (port === null) continue;
    const data = __tbBrand(port, __tbPortData);
    data.closed = true;
    host.__tbPortClose(id);
    host.__tbDispatchTargetTrusted(port, new __tbEventConstructor('close'));
  }
};
export const __tbDiscardPorts = ids => {
  for (let index = 0; index < ids.length; index++) {
    const id = ids[index];
    const port = __tbPortLookup(id);
    if (port === null) continue;
    __tbBrand(port, __tbPortData).closed = true;
    host.__tbPortClose(id);
  }
};
export const __tbMaterializePort = id => {
  if (__tbPorts[id] !== undefined) return __tbPorts[id];
  const port = __tbConstruct(__tbEventTargetConstructor, [], __tbMessagePortConstructor);
  __tbPortData.set(port, { id: id, closed: false, onmessage: null, onclose: null });
  __tbPorts[id] = port;
  return port;
};
// https://webidl.spec.whatwg.org/#idl-event-handler
export const __tbEventHandler = value => {
  if (value === null || value === undefined) return null;
  if (typeof value === 'function') return value;
  if (typeof value === 'object' && typeof value.handleEvent === 'function') return value;
  return null;
};
const __tbPortLookup = id => {
  const port = __tbPorts[id];
  return port === undefined ? null : port;
};
// https://html.spec.whatwg.org/multipage/web-messaging.html#messageport
// https://html.spec.whatwg.org/multipage/webappapis.html#activate-an-event-handler
function __tbSetManagedHandler(target, data, type, prop, value, coerce) {
  const listenerKey = prop + 'Listener';
  const handler = __tbEventHandler(value);
  data[prop] = coerce ? handler : value;
  if (typeof host.__tbMarkManagedHandler === 'function') {
    host.__tbMarkManagedHandler(target, type);
  }
  if (handler !== null) {
    if (!data[listenerKey]) {
      const wrapper = function(event) {
        const current = __tbEventHandler(data[prop]);
        if (current !== null) return current.call(this, event);
      };
      target.addEventListener(type, wrapper);
      data[listenerKey] = wrapper;
    }
  } else if (data[listenerKey]) {
    target.removeEventListener(type, data[listenerKey]);
    data[listenerKey] = null;
  }
}

const __tbMessagePortConstructor = globalThis.MessagePort = class MessagePort extends EventTarget {
  constructor() { throw new TypeError('Illegal constructor'); }
  postMessage(message, transfer) {
    const data = __tbBrand(this, __tbPortData);
    // https://webidl.spec.whatwg.org/#overload-resolution
    if (arguments.length < 1) {
      throw new TypeError("Failed to execute 'postMessage' on 'MessagePort': 1 argument required, but only 0 present.");
    }
    // https://html.spec.whatwg.org/multipage/web-messaging.html#message-port-post-message-steps
    const encoded = __tbEncode(message, __tbPostMessageTransfer(transfer), this);
    if (data.closed) return;
    // https://html.spec.whatwg.org/multipage/web-messaging.html#message-port-post-message-steps
    const peer = host.__tbPortPeer(data.id);
    if (peer != null && __tbArray.indexOf(encoded.ports, peer) !== -1) return;
    host.__tbPortPost(data.id, encoded.payload, encoded.ports);
  }
  start() {
    const data = __tbBrand(this, __tbPortData);
    if (data.closed) return;
    host.__tbPortStart(data.id);
  }
  close() {
    const data = __tbBrand(this, __tbPortData);
    if (data.closed) return;
    data.closed = true;
    host.__tbPortClose(data.id);
  }
  get onmessage() { return __tbBrand(this, __tbPortData).onmessage; }
  set onmessage(value) {
    const data = __tbBrand(this, __tbPortData);
    __tbSetManagedHandler(this, data, 'message', 'onmessage', value, true);
    // https://html.spec.whatwg.org/multipage/web-messaging.html#message-ports
    if (!data.closed) host.__tbPortStart(data.id);
  }
  get onmessageerror() { return __tbBrand(this, __tbPortData).onmessageerror; }
  set onmessageerror(value) {
    const data = __tbBrand(this, __tbPortData);
    __tbSetManagedHandler(this, data, 'messageerror', 'onmessageerror', value, true);
  }
  get onclose() { return __tbBrand(this, __tbPortData).onclose; }
  set onclose(value) {
    const data = __tbBrand(this, __tbPortData);
    __tbSetManagedHandler(this, data, 'close', 'onclose', value, true);
  }
};
Object.defineProperty(globalThis.MessagePort.prototype, Symbol.toStringTag, { value: 'MessagePort', writable: false, enumerable: false, configurable: true });
// https://html.spec.whatwg.org/multipage/web-messaging.html#messagechannel
export const __tbMessageChannelConstructor = globalThis.MessageChannel = class MessageChannel {
  constructor() {
    const pair = host.__tbPortNew();
    const port1 = __tbMaterializePort(pair[0]);
    const port2 = __tbMaterializePort(pair[1]);
    Object.defineProperty(this, 'port1', { value: port1, writable: false, enumerable: true, configurable: true });
    Object.defineProperty(this, 'port2', { value: port2, writable: false, enumerable: true, configurable: true });
  }
};
Object.defineProperty(globalThis.MessageChannel.prototype, Symbol.toStringTag, { value: 'MessageChannel', writable: false, enumerable: false, configurable: true });

// https://html.spec.whatwg.org/multipage/web-messaging.html#broadcastchannel
const __tbBroadcastData = host.slots('tinybrowser.broadcastchannel.data');
const __tbBroadcastChannels = new __tbPrivateSet();

globalThis.BroadcastChannel = class BroadcastChannel extends EventTarget {
  constructor(name) {
    if (arguments.length < 1) {
      throw new TypeError("Failed to construct 'BroadcastChannel': 1 argument required, but only 0 present.");
    }
    super();
    __tbBroadcastData.set(this, {
        id: host.__tbBroadcastChannelId(), name: String(name), closed: false,
        onmessage: null, onmessageerror: null,
    });
    __tbBroadcastChannels.add(this);
  }
  get name() { return __tbBrand(this, __tbBroadcastData).name; }
  postMessage(message) {
    if (arguments.length < 1) {
      throw new TypeError("Failed to execute 'postMessage' on 'BroadcastChannel': 1 argument required, but only 0 present.");
    }
    const data = __tbBrand(this, __tbBroadcastData);
    if (data.closed) {
      throw new globalThis.DOMException('The channel is closed.', 'InvalidStateError');
    }
    const encoded = __tbEncode(message, [], null);
    host.__tbBroadcastPost(data.name, encoded.payload, data.id);
  }
  close() {
    const data = __tbBrand(this, __tbBroadcastData);
    if (data.closed) return;
    data.closed = true;
    __tbBroadcastChannels.delete(this);
  }
  get onmessage() { return __tbBrand(this, __tbBroadcastData).onmessage; }
  set onmessage(value) {
    const data = __tbBrand(this, __tbBroadcastData);
    __tbSetManagedHandler(this, data, 'message', 'onmessage', value, false);
  }
  get onmessageerror() { return __tbBrand(this, __tbBroadcastData).onmessageerror; }
  set onmessageerror(value) {
    const data = __tbBrand(this, __tbBroadcastData);
    __tbSetManagedHandler(this, data, 'messageerror', 'onmessageerror', value, false);
  }
};
Object.defineProperty(globalThis.BroadcastChannel.prototype, Symbol.toStringTag, {
  value: 'BroadcastChannel', writable: false, enumerable: false, configurable: true,
});

host.__tbDeliverBroadcast = function(name, payload, origin, sourceChannel) {
  for (const channel of __tbBroadcastChannels) {
    const data = __tbBroadcastData.get(channel);
    if (data === undefined || data.closed || data.name !== name) continue;
    if (sourceChannel !== null && sourceChannel !== undefined && data.id === sourceChannel) continue;
    let event;
    try {
      event = new __tbMessageEventConstructor('message', {
        data: __tbDecode(payload, [], false), origin: origin, source: null, ports: Object.freeze([]),
      });
    } catch (error) {
      event = new __tbMessageEventConstructor('messageerror', {
        data: null, origin: origin, source: null, ports: Object.freeze([]),
      });
    }
    host.__tbDispatchTargetTrusted(channel, event);
  }
};
host.__tbDeliverPortMessage = function(endpoint, payload, portIds) {
  const port = __tbPortLookup(endpoint);
  if (port === null) return true;
  const data = __tbBrand(port, __tbPortData);
  if (data.closed) return true;
  if (String(payload).indexOf(__tbPayloadVersion) !== 0) return false;
  const materialized = __tbMaterializePorts(portIds);
  let value;
  try {
    value = __tbDecode(payload, materialized.ports, false);
  } catch (error) {
    __tbDiscardPorts(portIds);
    return false;
  }
  const portArray = __tbArray.map(portIds, id => materialized.ports[id]);
  host.__tbDispatchTargetTrusted(port, new __tbMessageEventConstructor('message', {
    data: value, ports: Object.freeze(portArray),
  }));
  __tbFirePortCloses(materialized.closes);
  return true;
};
host.__tbDeliverPortMessageError = function(endpoint) {
  const port = __tbPortLookup(endpoint);
  if (port === null) return;
  host.__tbDispatchTargetTrusted(port, new __tbMessageEventConstructor('messageerror'));
};
// https://html.spec.whatwg.org/multipage/structured-data.html#structuredserialize
host.__tbCloneValue = value =>
  __tbDecode(__tbEncode(value, [], null).payload, Object.create(null), false);
host.__tbDecodeMessage = (payload, ports) => __tbDecode(payload, ports, false);
host.__tbEncodeMessage = (value) => __tbEncode(value, [], null);
host.__tbDeliverPortClose = function(endpoint) {
  const port = __tbPortLookup(endpoint);
  if (port === null) return;
  const data = __tbBrand(port, __tbPortData);
  if (data.closed) return;
  host.__tbDispatchTargetTrusted(port, new __tbEventConstructor('close'));
};

// https://html.spec.whatwg.org/multipage/structured-data.html#serializable-objects
(function() {
  const names = [
    'Event', 'EventTarget', 'Node', 'DOMException', 'Attr', 'NamedNodeMap',
    'TokenList', 'Implementation', 'DOMParser', 'XMLSerializer', 'MutationObserver',
    'MutationRecord', 'AbstractRange', 'Range', 'MessageEvent', 'MessagePort', 'MessageChannel', 'Headers',
    'Request', 'Response', 'Blob', 'File', 'FileList', 'FileReader', 'ProgressEvent',
    'TextDecoder', 'TextEncoder', 'URL', 'URLSearchParams',
    'AbortController', 'AbortSignal', 'CustomEvent', 'Document',
    'Navigator', 'WorkerNavigator',
  ];
  for (const name of names) {
    const ctor = globalThis[name];
    if (typeof ctor === 'function' && ctor.prototype !== undefined) {
      try {
        __tbPlatform.set(ctor.prototype, true);
      } catch (error) {}
    }
  }
  __tbPlatform.set(globalThis, true);
})();
