import {
  __tbBrand, __tbIDLBufferLength, __tbIDLBufferSource, __tbIDLDataViewBuffer, __tbIDLFromCharCode,
  __tbIDLResizable, __tbIDLString, __tbIDLTypedArrayBuffer, __tbIDLTypedArrayByteLength,
  __tbIDLTypedArrayByteOffset, __tbIDLTypedArrayLength, __tbIDLTypedArrayTag, __tbInstallInterface,
} from '../bindings.js';
import {
  ArrayBuffer, Boolean, Number, Object, RangeError, String, Symbol, TypeError, __tbApply, __tbArray,
  __tbBytesCopy, __tbGetOwnPropertyDescriptor, __tbIsArrayBufferView, __tbPrivateArray,
  __tbStringToLowerCase, __tbUint8Array,
} from '../primordials.js';

const __tbDecoderData = host.slots('tinybrowser.textdecoder.data');
export const __tbToLatin1 = bytes => {
  // https://tc39.es/ecma262/#sec-apply
  const parts = __tbPrivateArray();
  for (let start = 0; start < bytes.length; start += 4096) {
    __tbArray.push(parts, __tbApply(__tbIDLFromCharCode, null, __tbBytesCopy(bytes, start, start + 4096)));
  }
  return __tbArray.join(parts, '');
};
const __tbBufferDetached = __tbGetOwnPropertyDescriptor(ArrayBuffer.prototype, 'detached').get;
const __tbDataViewByteOffset = __tbGetOwnPropertyDescriptor(DataView.prototype, 'byteOffset').get;
const __tbDataViewByteLength = __tbGetOwnPropertyDescriptor(DataView.prototype, 'byteLength').get;
// https://webidl.spec.whatwg.org/#es-buffer-source-types
export const __tbIsArrayBuffer = value => {
  try {
    __tbApply(__tbIDLBufferLength, value, []);
    return true;
  } catch {
    return false;
  }
};
export const __tbIsBufferSource = value => __tbIsArrayBufferView(value) || __tbIsArrayBuffer(value);
export const __tbBufferSource = value => {
  if (__tbIsArrayBufferView(value)) return __tbIDLBufferSource(value, false);
  __tbApply(__tbIDLBufferLength, value, []);
  if (__tbApply(__tbIDLResizable, value, [])) {
    throw new TypeError('resizable buffers are not allowed');
  }
  return value;
};
// https://webidl.spec.whatwg.org/#dfn-get-buffer-source-copy
export const __tbBufferSourceBytes = source => {
  let buffer = source;
  let read;
  if (__tbIsArrayBufferView(source)) {
    const typed = __tbApply(__tbIDLTypedArrayTag, source, []) !== undefined;
    buffer = __tbApply(typed ? __tbIDLTypedArrayBuffer : __tbIDLDataViewBuffer, source, []);
    read = typed
      ? [__tbIDLTypedArrayByteOffset, __tbIDLTypedArrayByteLength]
      : [__tbDataViewByteOffset, __tbDataViewByteLength];
  }
  if (__tbApply(__tbBufferDetached, buffer, [])) return new __tbUint8Array(0);
  if (read === undefined) return new __tbUint8Array(new __tbUint8Array(buffer));
  return new __tbUint8Array(new __tbUint8Array(
    buffer, __tbApply(read[0], source, []), __tbApply(read[1], source, []),
  ));
};
export const __tbUtf8Encode = value => host.__tbUtf8Encode(__tbIDLString(value));
export const __tbEncoding = label => {
  const name = host.__tbEncodingName(String(label));
  return name === null || name === undefined
    ? null
    : String(__tbApply(__tbStringToLowerCase, name, []));
};
export const __tbDecodeBytes = (bytes, encoding, fatal, ignoreBOM) =>
  host.__tbDecode(bytes, encoding, fatal, ignoreBOM);
// https://w3c.github.io/FileAPI/#convert-line-endings-to-native
export const __tbNativeEndings = value => String(value).replace(/\r\n?|\n/g, '\n');
// https://webidl.spec.whatwg.org/#Clamp
export const __tbClampRound = value => {
  value = Number(value);
  if (Number.isNaN(value) || value === 0) return 0;
  if (value === Infinity) return Number.MAX_SAFE_INTEGER;
  if (value === -Infinity) return Number.MIN_SAFE_INTEGER;
  const floor = Math.floor(value);
  const fraction = value - floor;
  if (fraction < 0.5) return floor;
  if (fraction > 0.5) return floor + 1;
  return floor % 2 === 0 ? floor : floor + 1;
};
globalThis.TextEncoder = __tbInstallInterface(class TextEncoder {
  constructor() {}
  get encoding() { return 'utf-8'; }
  encode(input) {
    return __tbUtf8Encode(input);
  }
  encodeInto(source, destination) {
    const length = __tbApply(__tbIDLTypedArrayLength, destination, []);
    const packed = host.__tbEncodeInto(__tbIDLString(source), length);
    const read = packed.read;
    const written = packed.written;
    const bytes = packed.bytes;
    for (let index = 0; index < written; index++) destination[index] = bytes[index];
    return { read, written };
  }
});
const __tbDecoderFinalizer = (() => {
  try {
    if (typeof FinalizationRegistry === 'function') {
      return new FinalizationRegistry(id => {
        try { host.__tbDecoderFree(id); } catch (_) {}
      });
    }
  } catch (_) {}
  return null;
})();
globalThis.TextDecoder = class TextDecoder {
  constructor(label, options) {
    const optionsObject = options === undefined ? {} : Object(options);
    const encoding = label === undefined ? 'utf-8' : __tbEncoding(__tbIDLString(label));
    if (encoding === null) throw new RangeError('The encoding label is not supported');
    const fatal = optionsObject.fatal !== undefined && Boolean(optionsObject.fatal);
    const ignoreBOM = optionsObject.ignoreBOM !== undefined && Boolean(optionsObject.ignoreBOM);
    // https://encoding.spec.whatwg.org/#dom-textdecoder-decode
    const decoder = host.__tbDecoderInit(encoding, ignoreBOM);
    __tbDecoderData.set(this, { decoder, encoding, fatal, ignoreBOM });
    if (__tbDecoderFinalizer !== null) {
      try { __tbDecoderFinalizer.register(this, decoder); } catch (_) {}
    }
  }
  get encoding() { return __tbBrand(this, __tbDecoderData).encoding; }
  get fatal() { return __tbBrand(this, __tbDecoderData).fatal; }
  get ignoreBOM() { return __tbBrand(this, __tbDecoderData).ignoreBOM; }
  decode(input, options) {
    const data = __tbBrand(this, __tbDecoderData);
    let bytes = new __tbUint8Array(0);
    if (input !== undefined && input !== null) {
      if (__tbIsArrayBufferView(input)) {
        if (__tbApply(__tbIDLTypedArrayTag, input, []) === 'Uint8Array') {
          bytes = input;
        } else if (input.byteLength !== 0) {
          const buffer = input.buffer;
          const offset = input.byteOffset;
          const length = input.byteLength;
          bytes = new __tbUint8Array(buffer, offset, length);
        }
      } else if (input instanceof ArrayBuffer) {
        if (input.byteLength !== 0) bytes = new __tbUint8Array(input);
      } else throw new TypeError('The input argument must be an ArrayBuffer or ArrayBufferView');
    }
    const stream = options !== undefined && options !== null && Boolean(options.stream);
    return host.__tbDecoderDecode(data.decoder, bytes, data.fatal, stream);
  }
};
Object.defineProperty(globalThis.TextDecoder.prototype, Symbol.toStringTag, { value: 'TextDecoder', writable: false, enumerable: false, configurable: true });
const __tbDecoderStreamData = host.slots('tinybrowser.textdecoderstream.data');
const __tbEncoderStreamData = host.slots('tinybrowser.textencoderstream.data');
const __tbStreamBytes = value => {
  // https://encoding.spec.whatwg.org/#concept-stream-process-item
  if (__tbIsArrayBufferView(value)) {
    if (value.byteLength === 0) return new __tbUint8Array(0);
    if (__tbApply(__tbIDLTypedArrayTag, value, []) === 'Uint8Array') return value;
    return new __tbUint8Array(value.buffer, value.byteOffset, value.byteLength);
  }
  if (value instanceof ArrayBuffer) {
    if (value.byteLength === 0) return new __tbUint8Array(0);
    return new __tbUint8Array(value);
  }
  throw new TypeError('The chunk must be an ArrayBuffer or ArrayBufferView');
};
const __tbIsLeadingSurrogate = unit => unit >= 0xD800 && unit <= 0xDBFF;
const __tbIsTrailingSurrogate = unit => unit >= 0xDC00 && unit <= 0xDFFF;
globalThis.TextDecoderStream = class TextDecoderStream {
  constructor(label, options) {
    // https://encoding.spec.whatwg.org/#dom-textdecoderstream
    const optionsObject = options === undefined ? {} : Object(options);
    const encoding = label === undefined ? 'utf-8' : __tbEncoding(__tbIDLString(label));
    if (encoding === null) throw new RangeError('The encoding label is not supported');
    const fatal = optionsObject.fatal !== undefined && Boolean(optionsObject.fatal);
    const ignoreBOM = optionsObject.ignoreBOM !== undefined && Boolean(optionsObject.ignoreBOM);
    const decoder = host.__tbDecoderInit(encoding, ignoreBOM);
    const holder = { decoder };
    const stream = new globalThis.TransformStream({
      transform(chunk, controller) {
        // https://encoding.spec.whatwg.org/#decode-and-enqueue-a-chunk
        const text = host.__tbDecoderDecode(holder.decoder, __tbStreamBytes(chunk), fatal, true);
        if (text !== '') controller.enqueue(text);
      },
      flush(controller) {
        // https://encoding.spec.whatwg.org/#flush-and-enqueue
        const text = host.__tbDecoderDecode(holder.decoder, new __tbUint8Array(0), fatal, false);
        if (text !== '') controller.enqueue(text);
      },
    });
    __tbDecoderStreamData.set(this, { encoding, fatal, ignoreBOM, decoder, stream });
    if (__tbDecoderFinalizer !== null) {
      try { __tbDecoderFinalizer.register(stream.readable, decoder); } catch (_) {}
    }
  }
  get encoding() { return __tbBrand(this, __tbDecoderStreamData).encoding; }
  get fatal() { return __tbBrand(this, __tbDecoderStreamData).fatal; }
  get ignoreBOM() { return __tbBrand(this, __tbDecoderStreamData).ignoreBOM; }
  get readable() { return __tbBrand(this, __tbDecoderStreamData).stream.readable; }
  get writable() { return __tbBrand(this, __tbDecoderStreamData).stream.writable; }
};
Object.defineProperty(globalThis.TextDecoderStream.prototype, Symbol.toStringTag, { value: 'TextDecoderStream', writable: false, enumerable: false, configurable: true });
globalThis.TextEncoderStream = class TextEncoderStream {
  constructor() {
    // https://encoding.spec.whatwg.org/#dom-textencoderstream
    const data = { leadingSurrogate: null };
    const stream = new globalThis.TransformStream({
      transform(chunk, controller) {
        // https://encoding.spec.whatwg.org/#encode-and-enqueue-a-chunk
        const input = __tbIDLString(chunk);
        let output = '';
        let index = 0;
        while (index < input.length) {
          const unit = input.charCodeAt(index);
          if (data.leadingSurrogate !== null) {
            const leading = data.leadingSurrogate;
            data.leadingSurrogate = null;
            if (__tbIsTrailingSurrogate(unit)) {
              output += __tbApply(__tbIDLFromCharCode, null, [leading, unit]);
              index++;
              continue;
            }
            output += '\uFFFD';
            continue;
          }
          if (__tbIsLeadingSurrogate(unit)) {
            if (index + 1 < input.length && __tbIsTrailingSurrogate(input.charCodeAt(index + 1))) {
              output += __tbApply(__tbIDLFromCharCode, null, [unit, input.charCodeAt(index + 1)]);
              index += 2;
              continue;
            }
            if (index + 1 === input.length) {
              data.leadingSurrogate = unit;
              index++;
              continue;
            }
            output += '\uFFFD';
            index++;
            continue;
          }
          if (__tbIsTrailingSurrogate(unit)) {
            output += '\uFFFD';
            index++;
            continue;
          }
          output += input[index];
          index++;
        }
        if (output !== '') controller.enqueue(__tbUtf8Encode(output));
      },
      flush(controller) {
        // https://encoding.spec.whatwg.org/#encode-and-flush
        if (data.leadingSurrogate !== null) {
          data.leadingSurrogate = null;
          controller.enqueue(__tbUtf8Encode('\uFFFD'));
        }
      },
    });
    __tbEncoderStreamData.set(this, { stream });
  }
  get encoding() { return 'utf-8'; }
  get readable() { return __tbBrand(this, __tbEncoderStreamData).stream.readable; }
  get writable() { return __tbBrand(this, __tbEncoderStreamData).stream.writable; }
};
Object.defineProperty(globalThis.TextEncoderStream.prototype, Symbol.toStringTag, { value: 'TextEncoderStream', writable: false, enumerable: false, configurable: true });

// https://html.spec.whatwg.org/multipage/webappapis.html#atob
export const __tbBase64Encode = bytes => host.__tbBase64Encode(__tbToLatin1(bytes));
globalThis.btoa = function(input) {
  const encoded = host.__tbBtoa(__tbIDLString(input));
  if (encoded === null || encoded === undefined) {
    throw new DOMException('The string to be encoded contains characters outside of the Latin1 range.', 'InvalidCharacterError');
  }
  return encoded;
};
globalThis.atob = function(input) {
  const decoded = host.__tbAtob(__tbIDLString(input));
  if (decoded === null || decoded === undefined) {
    throw new DOMException('The string to be decoded is not correctly encoded.', 'InvalidCharacterError');
  }
  return decoded;
};
