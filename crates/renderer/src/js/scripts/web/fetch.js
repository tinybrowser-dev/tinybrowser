import {
  __tbBrand, __tbHasBrand, __tbIDLTypedArrayTag, __tbIDLUSVString,
} from '../bindings.js';
import {
  ArrayBuffer, Boolean, JSON, Number, Object, Promise, RangeError, Reflect, RegExp, String, Symbol,
  TypeError, Uint8Array, __tbApply, __tbArray, __tbArrayFrom, __tbBytesCopy,
  __tbGetOwnPropertyDescriptor, __tbObjectCreate, __tbPrivateMap, __tbToDOMString, __tbUint8Array,
} from '../primordials.js';
import { __tbDecodeBytes, __tbIsArrayBuffer, __tbUtf8Encode } from './encoding.js';
import { __tbBlobData, __tbFormDataLists, __tbParamsSlots } from './file_data.js';
import { __tbMakeBlob } from './file.js';
import { __tbMultipartFormData } from './multipart.js';
import { __tbIsReadableStream } from './stream_data.js';
import defer * as streams from './streams.js';

// https://fetch.spec.whatwg.org/#headers-class
const __tbHeadersData = host.slots('tinybrowser.headers.data');
const __tbHeadersIteratorState = host.slots('tinybrowser.headers.iterator');
const __tbResponseData = host.slots('tinybrowser.response.data');
const __tbRequestData = host.slots('tinybrowser.request.data');
// https://webidl.spec.whatwg.org/#es-ByteString
export const __tbByteString = value => {
  const text = __tbToDOMString(value);
  for (let index = 0; index < text.length; index++) {
    if (text.charCodeAt(index) > 0xFF) throw new TypeError('Value is not a byte string');
  }
  return text;
};
export const __tbIsHeaderName = value => /^[!#$%&'*+.^_`|~0-9A-Za-z-]+$/.test(value);
const __tbHeaderName = value => {
  const name = __tbByteString(value);
  if (!__tbIsHeaderName(name)) throw new TypeError('Invalid header name');
  return name.toLowerCase();
};
export const __tbIsHeaderValue = value => {
  for (let index = 0; index < value.length; index++) {
    const code = value.charCodeAt(index);
    if (code === 0x00 || code === 0x0A || code === 0x0D || code > 0xFF) return false;
  }
  return true;
};
const __tbHeaderValue = value => {
  const text = __tbByteString(value).replace(/^[\t\n\r ]+|[\t\n\r ]+$/g, '');
  if (!__tbIsHeaderValue(text)) throw new TypeError('Invalid header value');
  return text;
};
const __tbHttpTrim = value => value.replace(/^[\t ]+|[\t ]+$/g, '');
const __tbHeadersRecord = headers => __tbBrand(headers, __tbHeadersData);
export const __tbHeadersList = headers => __tbHeadersRecord(headers).list;
const __tbHeadersGuardOf = headers => __tbHeadersRecord(headers).guard;
const __tbHeadersTouch = record => {
  record.version += 1;
  record.sorted = null;
};
export const __tbHeadersLookupRaw = (headers, name) => {
  const entries = __tbHeadersList(headers);
  const values = [];
  for (let index = 0; index < entries.length; index++) {
    if (entries[index][0] === name) __tbArray.push(values, entries[index][1]);
  }
  return values.length === 0 ? null : __tbArray.join(values, ', ');
};
// https://fetch.spec.whatwg.org/#concept-header-list-sort-and-combine
const __tbSortedHeaders = headers => {
  const record = __tbHeadersRecord(headers);
  if (record.sorted !== null) return record.sorted;
  const entries = record.list;
  const list = [];
  const indexByName = Object.create(null);
  for (let index = 0; index < entries.length; index++) {
    const name = entries[index][0];
    const value = entries[index][1];
    if (name === 'set-cookie') {
      __tbArray.push(list, [name, value]);
      continue;
    }
    const at = indexByName[name];
    if (at === undefined) {
      indexByName[name] = list.length;
      __tbArray.push(list, [name, value]);
    } else {
      list[at][1] = list[at][1] + ', ' + value;
    }
  }
  __tbArray.sort(list, (a, b) => a[0] < b[0] ? -1 : a[0] > b[0] ? 1 : 0);
  record.sorted = list;
  return list;
};
const __tbHeadersIteratorProto = Object.create(Object.getPrototypeOf(Object.getPrototypeOf([][Symbol.iterator]())));
Object.defineProperty(__tbHeadersIteratorProto, Symbol.toStringTag, {
  value: 'Headers Iterator', writable: false, enumerable: false, configurable: true,
});
Object.defineProperty(__tbHeadersIteratorProto, 'next', {
  value: function() {
    const state = __tbBrand(this, __tbHeadersIteratorState);
    const list = __tbSortedHeaders(state.headers);
    if (state.index >= list.length) return { value: undefined, done: true };
    const entry = list[state.index++];
    return { value: state.kind === 'entries' ? [entry[0], entry[1]] : state.kind === 'keys' ? entry[0] : entry[1], done: false };
  },
  writable: true, enumerable: true, configurable: true,
});
const __tbHeadersIterator = (headers, kind) => {
  const iterator = Object.create(__tbHeadersIteratorProto);
  __tbHeadersIteratorState.set(iterator, { headers, kind, index: 0 });
  return iterator;
};
const __tbHeadersAllowed = (record, name, value, existing) => {
  switch (record.guard) {
    case 'none':
      return true;
    case 'immutable':
      throw new TypeError('Headers are immutable');
    case 'response':
      return name !== 'set-cookie' && name !== 'set-cookie2';
    case 'request':
    case 'request-no-cors':
      if (host.__tbIsForbiddenRequestHeader(name, value)) return false;
      if (record.guard === 'request') return true;
      return host.__tbIsNoCorsSafelistedHeader(
        name,
        existing === null ? value : existing + ', ' + value,
      );
    default:
      throw new TypeError('Invalid headers guard');
  }
};
export const __tbHeadersAppendRaw = (headers, name, value) => {
  const record = __tbHeadersRecord(headers);
  const header = [__tbHeaderName(name), __tbHeaderValue(value)];
  if (!__tbHeadersAllowed(record, header[0], header[1], __tbHeadersLookupRaw(headers, header[0]))) return;
  __tbArray.push(record.list, header);
  __tbHeadersTouch(record);
};
const __tbHeadersDeleteRaw = (headers, name) => {
  const record = __tbHeadersRecord(headers);
  if (record.guard === 'immutable') throw new TypeError('Headers are immutable');
  const normalized = __tbHeaderName(name);
  if ((record.guard === 'request' || record.guard === 'request-no-cors')
      && host.__tbIsForbiddenRequestHeader(normalized, '')) {
    return;
  }
  for (let index = record.list.length - 1; index >= 0; index--) {
    if (record.list[index][0] === normalized) __tbArray.remove(record.list, index);
  }
  __tbHeadersTouch(record);
};
const __tbHeadersSetRaw = (headers, name, value) => {
  const record = __tbHeadersRecord(headers);
  if (record.guard === 'immutable') throw new TypeError('Headers are immutable');
  const header = [__tbHeaderName(name), __tbHeaderValue(value)];
  if (!__tbHeadersAllowed(record, header[0], header[1], null)) return;
  for (let index = record.list.length - 1; index >= 0; index--) {
    if (record.list[index][0] === header[0]) __tbArray.remove(record.list, index);
  }
  __tbArray.push(record.list, header);
  __tbHeadersTouch(record);
};
const __tbHeadersGetRaw = (headers, name) => {
  const normalized = __tbHeaderName(name);
  return __tbHeadersLookupRaw(headers, normalized);
};
const __tbFillHeaders = (headers, init) => {
  if (init === undefined) return;
  if (init === null || (typeof init !== 'object' && typeof init !== 'function')) {
    throw new TypeError('The Headers init must be a sequence or a record');
  }
  const iteratorMethod = init[Symbol.iterator];
  if (iteratorMethod !== undefined && iteratorMethod !== null) {
    if (typeof iteratorMethod !== 'function') throw new TypeError('The Headers init must be iterable');
    const iterator = __tbApply(iteratorMethod, init, []);
    while (true) {
      const step = iterator.next();
      if (step.done) break;
      if (step.value === null || typeof step.value !== 'object') throw new TypeError('Header pairs must be objects');
      const values = __tbArrayFrom(step.value);
      if (values.length !== 2) throw new TypeError('Header pairs must contain two values');
      __tbHeadersAppendRaw(headers, values[0], values[1]);
    }
  } else {
    // https://webidl.spec.whatwg.org/#es-to-record
    const keys = Reflect.ownKeys(init);
    for (let index = 0; index < keys.length; index++) {
      const key = keys[index];
      const descriptor = __tbGetOwnPropertyDescriptor(init, key);
      if (descriptor === undefined || !descriptor.enumerable) continue;
      const name = __tbHeaderName(key);
      __tbHeadersAppendRaw(headers, name, init[key]);
    }
  }
};
// https://fetch.spec.whatwg.org/#concept-method-normalize
const __tbRequestMethod = value => {
  const method = String(value);
  if (!/^[!#$%&'*+.^_`|~0-9A-Za-z-]+$/.test(method) || /^(CONNECT|TRACE|TRACK)$/i.test(method)) {
    throw new TypeError('Invalid HTTP method');
  }
  return /^(DELETE|GET|HEAD|OPTIONS|POST|PUT)$/i.test(method) ? method.toUpperCase() : method;
};
// https://fetch.spec.whatwg.org/#request-class
const __tbRequestMode = value => {
  const mode = String(value);
  if (mode === 'same-origin' || mode === 'cors' || mode === 'no-cors') return mode;
  throw new TypeError('Invalid request mode');
};
const __tbCredentialsMode = value => {
  const mode = String(value);
  if (mode === 'omit' || mode === 'same-origin' || mode === 'include') return mode;
  throw new TypeError('Invalid credentials mode');
};
const __tbRedirectMode = value => {
  const mode = String(value);
  if (mode === 'follow' || mode === 'error' || mode === 'manual') return mode;
  throw new TypeError('Invalid redirect mode');
};
// https://fetch.spec.whatwg.org/#cors-safelisted-method
const __tbCorsSafelistedMethod = method => host.__tbIsCorsSafelistedMethod(method);
globalThis.Headers = class Headers {
  constructor(init) {
    __tbHeadersData.set(this, { list: [], guard: 'none', version: 0, sorted: null });
    __tbFillHeaders(this, init);
  }
  append(name, value) { __tbHeadersAppendRaw(this, name, value); }
  delete(name) { __tbHeadersDeleteRaw(this, name); }
  get(name) { return __tbHeadersGetRaw(this, name); }
  getSetCookie() {
    const entries = __tbHeadersList(this);
    const values = [];
    for (let index = 0; index < entries.length; index++) {
      if (entries[index][0] === 'set-cookie') __tbArray.push(values, entries[index][1]);
    }
    return values;
  }
  has(name) { return __tbHeadersGetRaw(this, name) !== null; }
  set(name, value) { __tbHeadersSetRaw(this, name, value); }
  forEach(callback, thisArg) {
    if (typeof callback !== 'function') throw new TypeError('callback is not a function');
    const list = __tbSortedHeaders(this);
    for (let index = 0; index < list.length; index++) {
      __tbApply(callback, thisArg, [list[index][1], list[index][0], this]);
    }
  }
  entries() { return __tbHeadersIterator(this, 'entries'); }
  keys() { return __tbHeadersIterator(this, 'keys'); }
  values() { return __tbHeadersIterator(this, 'values'); }
  [Symbol.iterator]() { return this.entries(); }
};
Object.defineProperty(globalThis.Headers.prototype, Symbol.toStringTag, { value: 'Headers', writable: false, enumerable: false, configurable: true });
export const __tbHeadersConstructor = globalThis.Headers;
export const __tbHeadersGet = __tbHeadersConstructor.prototype.get;
// https://fetch.spec.whatwg.org/#concept-headers-guard
const __tbMakeHeaders = (entries, guard) => {
  const headers = Object.create(__tbHeadersConstructor.prototype);
  __tbHeadersData.set(headers, { list: entries, guard, version: 0, sorted: null });
  return headers;
};
const __tbNewHeaders = (init, guard) => {
  const headers = Object.create(__tbHeadersConstructor.prototype);
  __tbHeadersData.set(headers, { list: [], guard, version: 0, sorted: null });
  __tbFillHeaders(headers, init);
  return headers;
};
// https://fetch.spec.whatwg.org/#bodyinit
const __tbFormDataBody = formData => __tbMultipartFormData(formData, __tbUtf8Encode);
// https://fetch.spec.whatwg.org/#bodyinit
export const __tbIsBodyObject = value =>
  __tbIsReadableStream(value) || __tbHasBrand(value, __tbBlobData)
  || __tbHasBrand(value, __tbFormDataLists) || __tbHasBrand(value, __tbParamsSlots)
  || __tbIsArrayBuffer(value) || ArrayBuffer.isView(value);
export const __tbExtractBody = body => {
  if (body === null || body === undefined) return { bytes: null, type: null, stream: null };
  if (__tbIsReadableStream(body)) {
    if (body.locked || streams.__tbStreamDisturbed(body)) throw new TypeError('Stream is locked or disturbed');
    return { bytes: null, type: null, stream: body };
  }
  if (__tbHasBrand(body, __tbBlobData)) {
    return { bytes: __tbBytesCopy(__tbBlobData.get(body).bytes), type: body.type === '' ? null : body.type, stream: null };
  }
  if (__tbHasBrand(body, __tbParamsSlots)) {
    return { bytes: __tbUtf8Encode(String(body)), type: 'application/x-www-form-urlencoded;charset=UTF-8', stream: null };
  }
  if (__tbHasBrand(body, __tbFormDataLists)) {
    const encoded = __tbFormDataBody(body);
    return { bytes: encoded.bytes, type: encoded.type, stream: null };
  }
  if (__tbIsArrayBuffer(body)) return { bytes: __tbBytesCopy(new __tbUint8Array(body)), type: null, stream: null };
  if (ArrayBuffer.isView(body)) {
    return { bytes: __tbBytesCopy(new __tbUint8Array(body.buffer, body.byteOffset, body.byteLength)), type: null, stream: null };
  }
  return { bytes: __tbUtf8Encode(__tbToDOMString(body)), type: 'text/plain;charset=UTF-8', stream: null };
};
// https://fetch.spec.whatwg.org/#concept-body-mime-type
const __tbBodyMimeType = headers => {
  const header = __tbHeadersLookupRaw(headers, 'content-type');
  return header === null ? '' : host.__tbExtractMimeType(header);
};
const __tbBodyStream = extracted => {
  if (extracted.stream !== null) return extracted.stream;
  if (extracted.bytes === null) return null;
  return new streams.ReadableStream({
    type: 'bytes',
    start(controller) {
      // https://streams.spec.whatwg.org/#readable-byte-stream-controller-enqueue — an empty body has no chunks to enqueue.
      if (extracted.bytes.byteLength > 0) controller.enqueue(extracted.bytes);
      controller.close();
    },
  });
};
const __tbBodyUsed = data =>
  data.bodyUsed || (data.stream !== null && streams.__tbStreamDisturbed(data.stream));
const __tbReadResult = bytes => {
  const result = __tbObjectCreate(null);
  result.bytes = bytes;
  return result;
};
const __tbBodyCheckAbort = (data, work) => {
  if (data.bodySignal !== undefined && data.bodySignal !== null && data.bodySignal.aborted) {
    return Promise.reject(data.bodySignal.reason);
  }
  return work();
};
const __tbConsumeBody = data => __tbBodyCheckAbort(data, () => {
  if (data.stream === null) return Promise.resolve(__tbReadResult(new __tbUint8Array(0)));
  if (data.stream.locked || __tbBodyUsed(data)) return Promise.reject(new TypeError('Body already used'));
  data.bodyUsed = true;
  const stream = data.stream;
  const markDisturbed = () => { streams.__tbReadableBrand(stream).disturbed = true; };
  // https://streams.spec.whatwg.org/#is-readable-stream-disturbed
  return __tbReadAllBytes(stream).then(
    result => { markDisturbed(); return result; },
    error => { markDisturbed(); throw error; },
  );
});
const __tbBodyData = (receiver, slots) => __tbBrand(receiver, slots);
const __tbInstallBody = (proto, slots) => {
  Object.defineProperties(proto, {
    body: {
      get() { return __tbBodyData(this, slots).stream; },
      configurable: true,
    },
    bodyUsed: {
      get() { return __tbBodyUsed(__tbBodyData(this, slots)); },
      configurable: true,
    },
    textStream: {
      value() {
        const data = __tbBodyData(this, slots);
        if (__tbBodyUsed(data)) throw new TypeError('Body already used');
        const source = data.stream;
        if (source === null) {
          return new streams.ReadableStream({ start(controller) { controller.close(); } });
        }
        data.bodyUsed = true;
        const reader = source.getReader();
        const decoder = new TextDecoder();
        return new streams.ReadableStream({
          async pull(controller) {
            const step = await reader.read();
            if (step.done) {
              const tail = decoder.decode();
              if (tail !== '') controller.enqueue(tail);
              controller.close();
              return;
            }
            const text = decoder.decode(step.value, { stream: true });
            if (text !== '') controller.enqueue(text);
          },
          cancel(reason) { return reader.cancel(reason); },
        });
      },
      writable: true, configurable: true,
    },
    text: {
      value() {
        const data = __tbBodyData(this, slots);
        return __tbBodyCheckAbort(data, () => __tbConsumeBody(data)
          .then(result => __tbDecodeBytes(result.bytes, 'utf-8', false, false)));
      },
      writable: true, configurable: true,
    },
    json: {
      value() {
        const data = __tbBodyData(this, slots);
        return __tbBodyCheckAbort(data, () => __tbConsumeBody(data)
          .then(result => JSON.parse(__tbDecodeBytes(result.bytes, 'utf-8', false, false))));
      },
      writable: true, configurable: true,
    },
    arrayBuffer: {
      value() {
        const data = __tbBodyData(this, slots);
        return __tbBodyCheckAbort(data, () => __tbConsumeBody(data)
          .then(result => __tbBytesCopy(result.bytes).buffer));
      },
      writable: true, configurable: true,
    },
    bytes: {
      value() {
        const data = __tbBodyData(this, slots);
        return __tbBodyCheckAbort(data, () => __tbConsumeBody(data)
          .then(result => __tbBytesCopy(result.bytes)));
      },
      writable: true, configurable: true,
    },
    blob: {
      value() {
        const data = __tbBodyData(this, slots);
        return __tbBodyCheckAbort(data, () => {
          const type = __tbBodyMimeType(data.headers);
          return __tbConsumeBody(data).then(result => __tbMakeBlob(result.bytes, type));
        });
      },
      writable: true, configurable: true,
    },
    formData: {
      value() {
        const data = __tbBodyData(this, slots);
        return __tbBodyCheckAbort(data, () => {
          const contentType = __tbContentType(data.headers);
          if (data.stream === null) {
            if (contentType !== null && contentType.essence === 'application/x-www-form-urlencoded') {
              return Promise.resolve(new FormData());
            }
            return Promise.reject(new TypeError('Body is not a form'));
          }
          return __tbConsumeBody(data)
            .then(result => __tbFormDataFromBytes(result.bytes, contentType));
        });
      },
      writable: true, configurable: true,
    },
  });
};
// https://mimesniff.spec.whatwg.org/#parse-a-mime-type
const __tbContentType = headers => {
  const value = __tbHeadersLookupRaw(headers, 'content-type');
  if (value === null) return null;
  const parts = host.__tbMimeTypeParts(value);
  if (parts.length === 0) return null;
  return { essence: parts[0], boundary: parts[1] === '' ? null : parts[1] };
};
const __tbBytesIndexOf = (bytes, needle, from) => {
  for (let index = from; index + needle.length <= bytes.length; index++) {
    let match = true;
    for (let offset = 0; offset < needle.length; offset++) {
      if (bytes[index + offset] !== needle[offset]) { match = false; break; }
    }
    if (match) return index;
  }
  return -1;
};
const __tbAsciiBytes = bytes => {
  let text = '';
  for (let index = 0; index < bytes.length; index++) text += String.fromCharCode(bytes[index]);
  return text;
};
const __tbDispositionParam = (head, key) => {
  const quoted = new RegExp('(?:^|;)\\s*' + key + '="([^"]*)"', 'i').exec(head);
  if (quoted !== null) return quoted[1];
  const bare = new RegExp('(?:^|;)\\s*' + key + '=([^;\\r\\n]*)', 'i').exec(head);
  return bare === null ? null : __tbHttpTrim(bare[1]);
};
const __tbParseMultipart = (bytes, boundary) => {
  const formData = new FormData();
  const delimiter = __tbUtf8Encode('--' + boundary);
  const crlfDelimiter = __tbUtf8Encode('\r\n--' + boundary);
  const separator = __tbUtf8Encode('\r\n\r\n');
  let position = __tbBytesIndexOf(bytes, delimiter, 0);
  if (position === -1) throw new TypeError('Missing multipart boundary');
  position += delimiter.length;
  while (true) {
    // https://www.rfc-editor.org/rfc/rfc2046#section-5.1.1
    while (position < bytes.length && (bytes[position] === 0x20 || bytes[position] === 0x09)) position += 1;
    if (position + 1 < bytes.length && bytes[position] === 0x2D && bytes[position + 1] === 0x2D) {
      position += 2;
      while (position < bytes.length && (bytes[position] === 0x20 || bytes[position] === 0x09)) position += 1;
      if (position < bytes.length && !(bytes[position] === 0x0D && bytes[position + 1] === 0x0A)) {
        throw new TypeError('Malformed multipart terminator');
      }
      break;
    }
    if (position + 1 >= bytes.length || bytes[position] !== 0x0D || bytes[position + 1] !== 0x0A) {
      throw new TypeError('Malformed multipart body');
    }
    position += 2;
    const headerEnd = __tbBytesIndexOf(bytes, separator, position);
    if (headerEnd === -1) throw new TypeError('Malformed multipart headers');
    const head = __tbAsciiBytes(bytes.subarray(position, headerEnd));
    const valueStart = headerEnd + separator.length;
    const next = __tbBytesIndexOf(bytes, crlfDelimiter, valueStart);
    if (next === -1) throw new TypeError('Missing multipart terminator');
    const value = bytes.subarray(valueStart, next);
    const name = __tbDispositionParam(head, 'name');
    if (name !== null) {
      const filename = __tbDispositionParam(head, 'filename');
      if (filename !== null) {
        const typeMatch = /content-type:\s*([^\r\n]+)/i.exec(head);
        const type = typeMatch === null ? 'text/plain' : __tbHttpTrim(typeMatch[1]);
        formData.append(name, new File([value], filename, { type }));
      } else {
        formData.append(name, __tbDecodeBytes(value, 'utf-8', false, true));
      }
    }
    position = next + crlfDelimiter.length;
  }
  return formData;
};
const __tbFormDataFromBytes = (bytes, contentType) => {
  if (bytes.length === 0) return new FormData();
  if (contentType === null) throw new TypeError('Body is not a form');
  if (contentType.essence === 'multipart/form-data') {
    if (contentType.boundary === null) throw new TypeError('Missing multipart boundary');
    return __tbParseMultipart(bytes, contentType.boundary);
  }
  if (contentType.essence === 'application/x-www-form-urlencoded') {
    const formData = new FormData();
    const parameters = new URLSearchParams(__tbDecodeBytes(bytes, 'utf-8', false, false));
    for (const entry of parameters) formData.append(entry[0], entry[1]);
    return formData;
  }
  throw new TypeError('Body is not a form');
};
const __tbToUint16 = value => {
  let number = Number(value);
  if (!Number.isFinite(number)) number = 0;
  number = Math.trunc(number) % 65536;
  return number < 0 ? number + 65536 : number;
};
const __tbStatusText = value => {
  const text = __tbByteString(value === undefined ? '' : value);
  for (let index = 0; index < text.length; index++) {
    const code = text.charCodeAt(index);
    if (code <= 0x08 || code === 0x0A || code === 0x0B || code === 0x0C ||
        (code >= 0x0E && code <= 0x1F) || code === 0x7F) {
      throw new TypeError('Invalid status text');
    }
  }
  return text;
};
const __tbErroredStream = () => new streams.ReadableStream({
  type: 'bytes',
  start(controller) { controller.error(new TypeError('Body decoding failed')); },
});
const __tbResponseRecord = (body, status, statusText, headers) => {
  const extracted = __tbExtractBody(body);
  // https://fetch.spec.whatwg.org/#dom-response
  if (extracted.type !== null && __tbHeadersLookupRaw(headers, 'content-type') === null) {
    __tbHeadersAppendRaw(headers, 'content-type', extracted.type);
  }
  return {
    stream: __tbBodyStream(extracted),
    bodyUsed: false,
    status,
    statusText,
    url: '',
    type: 'default',
    redirected: false,
    headers,
  };
};
const __tbCreateResponse = record => {
  const response = Object.create(globalThis.Response.prototype);
  __tbResponseData.set(response, record);
  return response;
};
const __tbWithSignal = (response, signal) => {
  __tbBrand(response, __tbResponseData).bodySignal = signal;
  return response;
};
// https://fetch.spec.whatwg.org/#response-class
globalThis.Response = class Response {
  constructor(body, init) {
    const options = init === undefined ? {} : Object(init);
    const status = __tbToUint16(options.status === undefined ? 200 : options.status);
    if (status < 200 || status > 599) throw new RangeError('Invalid response status');
    const statusText = __tbStatusText(options.statusText);
    const storedBody = body === undefined || body === null ? null : body;
    // https://fetch.spec.whatwg.org/#null-body-status
    if (storedBody !== null && (status === 204 || status === 205 || status === 304)) {
      throw new TypeError('A null body status cannot have a body');
    }
    const headers = __tbNewHeaders(options.headers, 'response');
    __tbResponseData.set(this, __tbResponseRecord(storedBody, status, statusText, headers));
  }
  get status() { return __tbBrand(this, __tbResponseData).status; }
  get statusText() { return __tbBrand(this, __tbResponseData).statusText; }
  get url() { return __tbBrand(this, __tbResponseData).url; }
  get type() { return __tbBrand(this, __tbResponseData).type; }
  get redirected() { return __tbBrand(this, __tbResponseData).redirected; }
  get headers() { return __tbBrand(this, __tbResponseData).headers; }
  get ok() { const status = __tbBrand(this, __tbResponseData).status; return status >= 200 && status <= 299; }
  clone() {
    const data = __tbBrand(this, __tbResponseData);
    if (__tbBodyUsed(data)) throw new TypeError('body already used');
    let stream = null;
    if (data.stream !== null) {
      if (data.stream.locked) throw new TypeError('body is locked');
      const branches = data.stream.tee();
      data.stream = branches[0];
      stream = branches[1];
    }
    const copy = Object.create(globalThis.Response.prototype);
    const headers = __tbMakeHeaders(
      __tbArray.map(__tbHeadersList(data.headers), entry => [entry[0], entry[1]]),
      __tbHeadersGuardOf(data.headers),
    );
    __tbResponseData.set(copy, { ...data, stream, bodyUsed: false, headers });
    return copy;
  }
  // https://fetch.spec.whatwg.org/#dom-response-json
  static json(data, init) {
    const options = init === undefined ? {} : Object(init);
    const body = JSON.stringify(data);
    if (body === undefined) throw new TypeError('The data is not JSON serializable');
    const status = __tbToUint16(options.status === undefined ? 200 : options.status);
    if (status < 200 || status > 599) throw new RangeError('Invalid response status');
    const statusText = __tbStatusText(options.statusText);
    if (status === 204 || status === 205 || status === 304) {
      throw new TypeError('A null body status cannot have a body');
    }
    const headers = __tbNewHeaders(options.headers, 'response');
    if (__tbHeadersLookupRaw(headers, 'content-type') === null) {
      __tbHeadersAppendRaw(headers, 'content-type', 'application/json');
    }
    return __tbCreateResponse(__tbResponseRecord(body, status, statusText, headers));
  }
  // https://fetch.spec.whatwg.org/#dom-response-redirect
  static redirect(url, status) {
    let resolved;
    try {
      const base = host.__tbResolveUrl('', undefined);
      resolved = new URL(__tbIDLUSVString(url), base === null ? undefined : base).href;
    } catch (error) {
      throw new TypeError('Invalid URL');
    }
    const code = __tbToUint16(status === undefined ? 302 : status);
    if (code !== 301 && code !== 302 && code !== 303 && code !== 307 && code !== 308) {
      throw new RangeError('Invalid redirect status');
    }
    return __tbCreateResponse({
      stream: null,
      bodyUsed: false,
      status: code,
      statusText: '',
      url: '',
      type: 'default',
      redirected: false,
      headers: __tbMakeHeaders([['location', resolved]], 'immutable'),
    });
  }
  // https://fetch.spec.whatwg.org/#dom-response-error
  static error() {
    return __tbCreateResponse({
      stream: null,
      bodyUsed: false,
      status: 0,
      statusText: '',
      url: '',
      type: 'error',
      redirected: false,
      headers: __tbMakeHeaders([], 'immutable'),
    });
  }
};
const __tbChunkBytes = chunk => {
  if (chunk instanceof Uint8Array) return chunk;
  if (ArrayBuffer.isView(chunk)) return new Uint8Array(chunk.buffer, chunk.byteOffset, chunk.byteLength);
  if (__tbIsArrayBuffer(chunk)) return new Uint8Array(chunk);
  throw new TypeError('A body stream chunk must be a BufferSource');
};
// https://fetch.spec.whatwg.org/#body-incrementally-read
const __tbUint8ArrayChunk = chunk => {
  const typed = ArrayBuffer.isView(chunk) && __tbApply(__tbIDLTypedArrayTag, chunk, []);
  if (typed === 'Uint8Array') return chunk;
  throw new TypeError('A body stream chunk must be a Uint8Array');
};
const __tbReadAllBytes = async stream => {
  const drained = streams.__tbDrainClosedStream(stream);
  if (drained !== null) {
    const chunks = [];
    let length = 0;
    for (let index = 0; index < drained.length; index++) {
      const chunk = __tbChunkBytes(drained[index]);
      __tbArray.push(chunks, chunk);
      length += chunk.length;
    }
    const bytes = new Uint8Array(length);
    let offset = 0;
    for (let index = 0; index < chunks.length; index++) {
      bytes.set(chunks[index], offset);
      offset += chunks[index].length;
    }
    return __tbReadResult(bytes);
  }
  const chunks = [];
  let length = 0;
  const reader = stream.getReader();
  while (true) {
    const step = await reader.read();
    if (step.done) break;
    const chunk = __tbChunkBytes(step.value);
    __tbArray.push(chunks, chunk);
    length += chunk.length;
  }
  const bytes = new Uint8Array(length);
  let offset = 0;
  for (let index = 0; index < chunks.length; index++) {
    bytes.set(chunks[index], offset);
    offset += chunks[index].length;
  }
  return __tbReadResult(bytes);
};
Object.defineProperty(globalThis.Response.prototype, Symbol.toStringTag, { value: 'Response', writable: false, enumerable: false, configurable: true });
export const __tbLookupObjectUrl = url => {
  const key = url.split('#')[0];
  const contents = host.__tbObjectUrlBytes(key);
  if (contents === null) return null;
  const content_type = host.__tbObjectUrlType(key);
  return { contents, type: content_type === null || content_type === undefined ? '' : content_type };
};
const __tbReferrerPolicy = value => {
  const policy = String(value);
  const allowed = ['', 'no-referrer', 'no-referrer-when-downgrade', 'origin', 'origin-when-cross-origin', 'unsafe-url', 'same-origin', 'strict-origin', 'strict-origin-when-cross-origin'];
  if (__tbArray.indexOf(allowed, policy) === -1) throw new TypeError('Invalid referrer policy');
  return policy;
};
const __tbRequestCache = value => {
  const cache = String(value);
  const allowed = ['default', 'no-store', 'reload', 'no-cache', 'force-cache', 'only-if-cached'];
  if (__tbArray.indexOf(allowed, cache) === -1) throw new TypeError('Invalid cache mode');
  return cache;
};
const __tbRequestDuplex = value => {
  if (String(value) !== 'half') throw new TypeError('Invalid duplex mode');
  return 'half';
};
globalThis.Request = class Request {
  constructor(input, init) {
    const options = init === undefined ? {} : Object(init);
    if (options.window !== undefined && options.window !== null) {
      throw new TypeError('RequestInit.window must be null');
    }
    const source = input instanceof globalThis.Request ? __tbBrand(input, __tbRequestData) : null;
    let url;
    if (source === null) {
      const resolved = host.__tbResolveUrl(__tbIDLUSVString(input), undefined);
      if (resolved == null) throw new TypeError('Invalid URL');
      const parsed = new URL(resolved);
      if (parsed.username !== '' || parsed.password !== '') throw new TypeError('URL with credentials');
      url = resolved;
    } else {
      url = source.url;
    }
    const method = options.method !== undefined ? __tbRequestMethod(options.method) : source === null ? 'GET' : source.method;
    const mode = options.mode !== undefined ? __tbRequestMode(options.mode) : source === null ? 'cors' : source.mode;
    const initHeaders = options.headers !== undefined ? options.headers : source === null ? undefined : source.headers;
    // https://fetch.spec.whatwg.org/#concept-headers-guard
    const headers = __tbNewHeaders(initHeaders, mode === 'no-cors' ? 'request-no-cors' : 'request');
    const credentials = options.credentials !== undefined ? __tbCredentialsMode(options.credentials) : source === null ? 'same-origin' : source.credentials;
    const redirect = options.redirect !== undefined ? __tbRedirectMode(options.redirect) : source === null ? 'follow' : source.redirect;
    const cache = options.cache !== undefined ? __tbRequestCache(options.cache) : source === null ? 'default' : source.cache;
    if (cache === 'only-if-cached' && mode !== 'same-origin') {
      throw new TypeError('only-if-cached requires same-origin mode');
    }
    if (mode === 'no-cors' && redirect !== 'follow') {
      throw new TypeError('no-cors requests must follow redirects');
    }
    const integrity = options.integrity !== undefined ? String(options.integrity) : source === null ? '' : source.integrity;
    if (options.priority !== undefined
        && options.priority !== 'high'
        && options.priority !== 'low'
        && options.priority !== 'auto') {
      throw new TypeError('Invalid request priority');
    }
    const keepalive = options.keepalive !== undefined ? Boolean(options.keepalive) : source === null ? false : source.keepalive;
    const duplex = options.duplex !== undefined ? __tbRequestDuplex(options.duplex) : source === null ? 'half' : source.duplex;
    const referrerPolicy = options.referrerPolicy !== undefined ? __tbReferrerPolicy(options.referrerPolicy) : source === null ? '' : source.referrerPolicy;
    let referrer;
    if (options.referrer !== undefined) {
      const value = String(options.referrer);
      if (value === '' || value === 'about:client') {
        referrer = value;
      } else {
        const resolved = host.__tbResolveUrl(__tbIDLUSVString(value), undefined);
        if (resolved == null) throw new TypeError('Invalid referrer');
        // https://fetch.spec.whatwg.org/#dom-request-referrer
        const origin = host.__tbOrigin();
        referrer = origin !== 'null' && new URL(resolved).origin === origin
          ? resolved
          : 'about:client';
      }
    } else {
      referrer = source === null ? 'about:client' : source.referrer;
    }
    const { AbortSignal, createDependent, toSignal } = host.__tbAbort;
    let followed = [];
    if (options.signal === undefined) followed = source === null ? [] : [source.signal];
    else if (options.signal !== null) followed = [toSignal(options.signal)];
    const signal = createDependent(AbortSignal, followed);
    // https://fetch.spec.whatwg.org/#dom-request
    const inheritedBody = options.body === undefined && source !== null;
    if (inheritedBody && source.stream !== null && (__tbBodyUsed(source) || source.stream.locked)) {
      throw new TypeError('Body already used');
    }
    if (options.body !== undefined && options.body !== null && __tbIsReadableStream(options.body) && options.duplex === undefined) {
      throw new TypeError('A stream body requires duplex');
    }
    if ((method === 'GET' || method === 'HEAD') && (inheritedBody ? source.stream !== null : options.body !== undefined && options.body !== null)) {
      throw new TypeError('GET and HEAD requests cannot have a body');
    }
    // https://fetch.spec.whatwg.org/#dom-request
    if (mode === 'no-cors' && !__tbCorsSafelistedMethod(method)) {
      throw new TypeError('Invalid request method for no-cors mode');
    }
    let stream;
    let bodySize = 0;
    let bodySourceIsStream;
    if (inheritedBody) {
      bodySourceIsStream = source.bodySourceIsStream === true;
      if (source.stream === null) {
        stream = null;
      } else {
        const reader = source.stream.getReader();
        source.bodyUsed = true;
        stream = new streams.ReadableStream({
          pull(controller) {
            return reader.read().then(step => {
              if (step.done) controller.close();
              else controller.enqueue(step.value);
            });
          },
        });
        bodySize = source.bodySize === undefined ? 0 : source.bodySize;
      }
    } else {
      bodySourceIsStream = __tbIsReadableStream(options.body);
      if (source !== null && source.stream !== null && !__tbBodyUsed(source) && !source.stream.locked) {
        source.stream.getReader();
        source.bodyUsed = true;
      }
      const extracted = __tbExtractBody(options.body === undefined ? null : options.body);
      if (__tbHasBrand(options.body, __tbFormDataLists)) {
        let empty = true;
        for (const _entry of options.body) {
          empty = false;
          break;
        }
        // https://fetch.spec.whatwg.org/#bodyinit-safely-extract
        if (empty) extracted.bytes = new __tbUint8Array(0);
      }
      if (extracted.type !== null && __tbHeadersLookupRaw(headers, 'content-type') === null) {
        __tbHeadersAppendRaw(headers, 'content-type', extracted.type);
      }
      stream = __tbBodyStream(extracted);
      bodySize = extracted.bytes === null ? 0 : extracted.bytes.length;
    }
    if (keepalive && bodySourceIsStream) {
      throw new TypeError('A keepalive request cannot have a stream body');
    }
    if (bodySourceIsStream && mode !== 'same-origin' && mode !== 'cors') {
      throw new TypeError('A stream body requires same-origin or cors mode');
    }
    // https://w3c.github.io/FileAPI/#lifeTime
    const blob = source !== null ? source.blob : url.indexOf('blob:') === 0 ? __tbLookupObjectUrl(url) : null;
    __tbRequestData.set(this, {
      url, method, blob, headers, stream, bodySourceIsStream, bodyUsed: false, bodySize, mode, credentials, redirect,
      referrer, referrerPolicy, cache, integrity, keepalive, duplex, signal,
      destination: source === null ? '' : source.destination,
      isReloadNavigation: false,
      isHistoryNavigation: false,
    });
  }
  get url() { return __tbBrand(this, __tbRequestData).url; }
  get method() { return __tbBrand(this, __tbRequestData).method; }
  get headers() { return __tbBrand(this, __tbRequestData).headers; }
  get mode() { return __tbBrand(this, __tbRequestData).mode; }
  get credentials() { return __tbBrand(this, __tbRequestData).credentials; }
  get redirect() { return __tbBrand(this, __tbRequestData).redirect; }
  get referrer() { return __tbBrand(this, __tbRequestData).referrer; }
  get referrerPolicy() { return __tbBrand(this, __tbRequestData).referrerPolicy; }
  get cache() { return __tbBrand(this, __tbRequestData).cache; }
  get integrity() { return __tbBrand(this, __tbRequestData).integrity; }
  get keepalive() { return __tbBrand(this, __tbRequestData).keepalive; }
  get duplex() { return __tbBrand(this, __tbRequestData).duplex; }
  get destination() { return __tbBrand(this, __tbRequestData).destination; }
  get isReloadNavigation() { return __tbBrand(this, __tbRequestData).isReloadNavigation; }
  get isHistoryNavigation() { return __tbBrand(this, __tbRequestData).isHistoryNavigation; }
  get signal() { return __tbBrand(this, __tbRequestData).signal; }
  clone() {
    const data = __tbBrand(this, __tbRequestData);
    if (__tbBodyUsed(data)) throw new TypeError('body already used');
    let stream = null;
    if (data.stream !== null) {
      if (data.stream.locked) throw new TypeError('body is locked');
      const branches = data.stream.tee();
      data.stream = branches[0];
      stream = branches[1];
    }
    const copy = Object.create(globalThis.Request.prototype);
    const headers = __tbMakeHeaders(
      __tbArray.map(__tbHeadersList(data.headers), entry => [entry[0], entry[1]]),
      __tbHeadersGuardOf(data.headers),
    );
    const signal = host.__tbAbort.createDependent(host.__tbAbort.AbortSignal, [data.signal]);
    __tbRequestData.set(copy, { ...data, stream, signal, bodyUsed: false, headers });
    return copy;
  }
};
Object.defineProperty(globalThis.Request.prototype, Symbol.toStringTag, { value: 'Request', writable: false, enumerable: false, configurable: true });
__tbInstallBody(globalThis.Response.prototype, __tbResponseData);
__tbInstallBody(globalThis.Request.prototype, __tbRequestData);
const __tbRequestConstructor = globalThis.Request;
// https://fetch.spec.whatwg.org/#concept-response-body
const __tbBodyBytes = bytes => ({ kind: 'bytes', bytes });

const __tbMakeResponse = (body, status, statusText, url, type, fields, responseType, redirected) => {
  // https://fetch.spec.whatwg.org/#concept-filtered-response-opaque
  const opaque = responseType === 'opaque';
  const headers = __tbMakeHeaders(opaque ? [] : fields, 'response');
  if (!opaque && type && __tbHeadersLookupRaw(headers, 'content-type') === null) {
    __tbHeadersAppendRaw(headers, 'content-type', type);
  }
  __tbHeadersRecord(headers).guard = 'immutable';
  const nullBody = opaque || status === 204 || status === 205 || status === 304;
  const undecodable = body.kind === 'undecodable';
  const extracted = __tbExtractBody(undecodable || nullBody ? null : body.bytes);
  const stream = undecodable ? __tbErroredStream() : nullBody ? null : __tbBodyStream(extracted);
  return __tbCreateResponse({
    stream,
    bodyUsed: false,
    status: opaque ? 0 : status,
    statusText: opaque ? '' : statusText === undefined ? '' : String(statusText),
    url: url === undefined ? '' : String(url),
    type: responseType,
    redirected: redirected === true,
    headers,
  });
};

const __tbBodyReads = new __tbPrivateMap();
host.__tbFinishBodyRead = (id, chunk, failed) => {
  const finish = __tbBodyReads.get(id);
  if (finish !== undefined) finish(chunk, failed);
};

// https://fetch.spec.whatwg.org/#concept-http-network-fetch — the network fills a buffer of one chunk ahead of the reads, so the end or the failure of the body reaches a reader that waits for neither.
const __tbNetworkBody = (id, signal) => {
  const { addAlgorithm, removeAlgorithm, stateOf } = host.__tbAbort;
  let controller;
  let buffer = null;
  let pulled = null;
  const settlePull = () => {
    if (pulled !== null) pulled();
    pulled = null;
  };
  const abort = () => {
    host.__tbCancelBody(id);
    settle();
    controller.error(stateOf(signal).reason);
    settlePull();
  };
  const settle = () => {
    buffer = null;
    __tbBodyReads.delete(id);
    if (signal !== null) removeAlgorithm(signal, abort);
  };
  const deliver = () => {
    const chunk = buffer;
    buffer = null;
    host.__tbReadBody(id);
    controller.enqueue(chunk);
    settlePull();
  };
  const finishRead = (chunk, failed) => {
    if (chunk !== undefined && chunk !== null) {
      buffer = chunk;
      if (pulled !== null) deliver();
      return;
    }
    settle();
    if (failed) {
      controller.error(new TypeError('Failed to fetch'));
    } else {
      controller.close();
      // https://streams.spec.whatwg.org/#readablestream-close
      if (controller.byobRequest !== null) controller.byobRequest.respond(0);
    }
    settlePull();
  };
  return new streams.ReadableStream({
    type: 'bytes',
    start(value) {
      controller = value;
      if (signal !== null && stateOf(signal).aborted) {
        abort();
        return;
      }
      if (signal !== null) addAlgorithm(signal, abort);
      __tbBodyReads.set(id, finishRead);
      host.__tbReadBody(id);
    },
    pull() {
      return new Promise(resolve => {
        pulled = resolve;
        if (buffer !== null) deliver();
      });
    },
    cancel() {
      host.__tbCancelBody(id);
      settle();
    },
  });
};

const __tbUploads = new __tbPrivateMap();
host.__tbResumeUpload = (id, wantsMore) => {
  const upload = __tbUploads.get(id);
  if (upload !== undefined) upload.resume(wantsMore);
};

// https://fetch.spec.whatwg.org/#concept-request-transmit-body
const __tbTransmitBody = (stream, terminate) => {
  const id = host.__tbOpenUpload();
  const reader = stream.getReader();
  const cancel = reason => {
    if (!__tbUploads.has(id)) return;
    __tbUploads.delete(id);
    host.__tbAbortUpload(id);
    reader.cancel(reason).catch(() => {});
  };
  const sendChunk = async () => {
    try {
      const step = await reader.read();
      if (!__tbUploads.has(id)) return;
      if (step.done) {
        __tbUploads.delete(id);
        host.__tbSendUpload(id, null);
        return;
      }
      host.__tbSendUpload(id, __tbUint8ArrayChunk(step.value));
    } catch (error) {
      cancel(error);
      terminate();
    }
  };
  __tbUploads.set(id, {
    resume(wantsMore) {
      if (wantsMore) sendChunk();
      else cancel(new TypeError('The network stopped reading the request body'));
    },
  });
  return { id, cancel };
};

const __tbMakeStreamingResponse = (outcome, signal) => {
  const headers = __tbMakeHeaders(outcome.headers, 'response');
  __tbHeadersRecord(headers).guard = 'immutable';
  const stream = __tbNetworkBody(outcome.body.id, signal);
  return __tbCreateResponse({
    stream,
    bodyUsed: false,
    status: outcome.status,
    statusText: outcome.statusText === undefined ? '' : String(outcome.statusText),
    url: outcome.url === undefined ? '' : String(outcome.url),
    type: outcome.responseType,
    redirected: outcome.redirectCount > 0,
    headers,
    bodySignal: signal,
  });
};

// https://fetch.spec.whatwg.org/#bodyinit-safely-extract
const __tbPageRequestPayload = body => {
  const extracted = __tbExtractBody(body);
  return { bytes: extracted.bytes === null ? new __tbUint8Array(0) : extracted.bytes, type: extracted.type };
};
export const __tbQueuePageRequest = (url, method, body, headers, cors, referrer, callback, initiator) => {
  const id = ++host.__tb_fetchSeq;
  // https://w3c.github.io/resource-timing/#sec-resource-timing
  const started = host.__tbPerformanceNow();
  const queuedInitiator = initiator === undefined ? 'fetch' : initiator;
  const reportResource = outcome => {
    const status = outcome && outcome.status ? outcome.status : 0;
    const bytes = outcome && outcome.body && outcome.body.bytes ? outcome.body.bytes.length : 0;
    let tao = outcome && outcome.responseType === 'basic';
    if (!tao && outcome && outcome.headers && globalThis.location && globalThis.location.origin) {
      const origin = String(globalThis.location.origin);
      for (let i = 0; i < outcome.headers.length; i++) {
        const pair = outcome.headers[i];
        if (String(pair[0]).toLowerCase() === 'timing-allow-origin') {
          const parts = String(pair[1]).split(',');
          for (let j = 0; j < parts.length; j++) {
            const token = parts[j].trim();
            if (token === '*' || (origin !== 'null' && token === origin)) {
              tao = true;
              break;
            }
          }
        }
        if (tao) break;
      }
    }
    host.__tbAddResourceTiming({
      name: String(url), initiatorType: queuedInitiator, startTime: started, endTime: host.__tbPerformanceNow(),
      responseStatus: status, bodySize: bytes, taoPassed: tao !== false,
    });
  };
  host.__tb_fetchCbs[id] = function(outcome) {
    delete host.__tb_fetchCbs[id];
    reportResource(outcome);
    callback(outcome);
  };
  const send = payload => {
    if (!host.__tb_fetchCbs[id]) return;
    const type = __tbApply(__tbHeadersGet, headers, ['content-type']) === null ? payload.type : null;
    const fields = __tbArray.map(__tbSortedHeaders(headers), entry => [entry[0], entry[1]]);
    host.__queueFetch(url, id, method, payload.bytes, type, fields, {
      referrer: referrer === null || referrer === undefined ? null : String(referrer),
      mode: cors.mode,
      credentials: cors.credentials,
      redirect: cors.redirect,
      keepalive: cors.keepalive,
      bodySize: cors.bodySize,
      integrity: cors.integrity === undefined || cors.integrity === '' ? null : String(cors.integrity),
      cache: cors.cache === undefined || cors.cache === '' ? null : String(cors.cache),
      delivery: cors.delivery,
      referrerPolicy: cors.referrerPolicy === undefined || cors.referrerPolicy === '' ? null : String(cors.referrerPolicy),
      beacon: initiator === 'beacon',
      initiator: queuedInitiator,
      hasBody: body !== null && body !== undefined,
      upload: cors.upload === undefined ? null : cors.upload,
    });
  };
  const fail = () => {
    const done = host.__tb_fetchCbs[id];
    if (done) done({ status: 0, statusText: '', body: __tbBodyBytes(new __tbUint8Array(0)), url: '', contentType: '', headers: [], responseType: 'error' });
  };
  if (cors.upload !== undefined && cors.upload !== null) {
    send({ bytes: new __tbUint8Array(0), type: null });
    return id;
  }
  if (__tbIsReadableStream(body)) {
    __tbReadAllBytes(body).then(result => send({ bytes: result.bytes, type: null })).catch(fail);
    return id;
  }
  // https://w3c.github.io/beacon/#sec-sendBeacon-method — the request is queued before the call returns, so it outlives a frame removed right after it
  try {
    send(__tbPageRequestPayload(body));
  } catch {
    Promise.resolve().then(fail);
  }
  return id;
};
// https://fetch.spec.whatwg.org/#fetch-controller
export const __tbCancelPageRequest = id => {
  if (id === null) return;
  delete host.__tb_fetchCbs[id];
  host.__cancelFetch(id);
};
// https://fetch.spec.whatwg.org/#concept-range-header
const __tbParseRange = (value, length) => {
  const match = /^bytes[ \t]*=[ \t]*([0-9]*)[ \t]*-[ \t]*([0-9]*)$/.exec(value);
  if (match === null) return null;
  const startText = match[1];
  const endText = match[2];
  if (startText === '' && endText === '') return null;
  if (startText === '') {
    const suffix = Number(endText);
    if (suffix === 0) return null;
    return { start: Math.max(length - suffix, 0), end: length - 1 };
  }
  const start = Number(startText);
  if (start >= length) return null;
  let end = endText === '' ? length - 1 : Number(endText);
  if (end < start) return null;
  if (end >= length) end = length - 1;
  return { start, end };
};
globalThis.fetch = function(input, init) {
  let request;
  try {
    request = new __tbRequestConstructor(input, init);
  } catch (error) {
    return Promise.reject(error);
  }
  const data = __tbBrand(request, __tbRequestData);
  const url = data.url;
  const method = data.method;
  const headers = data.headers;
  const body = data.stream;
  const mode = data.mode;
  const credentials = data.credentials;
  const redirect = data.redirect;
  // https://fetch.spec.whatwg.org/#concept-request-referrer
  const referrer = data.referrer;
  const signal = data.signal;
  const signalState = host.__tbAbort.stateOf(signal);
  const keepalive = data.keepalive;
  return new Promise(function(resolve, reject) {
    if (signalState.aborted) {
      if (body !== null) body.cancel(signalState.reason);
      reject(signalState.reason);
      return;
    }
    let requestID = null;
    let transmission = null;
    let settled = false;
    const onAbort = () => {
      if (settled) return;
      settled = true;
      if (transmission !== null) transmission.cancel(signalState.reason);
      else if (body !== null) body.cancel(signalState.reason);
      if (requestID !== null) __tbCancelPageRequest(requestID);
      reject(signalState.reason);
    };
    host.__tbAbort.addAlgorithm(signal, onAbort);
    const finish = (callback, value) => {
      if (settled) return;
      settled = true;
      host.__tbAbort.removeAlgorithm(signal, onAbort);
      callback(value);
    };
    if (url.indexOf('blob:') === 0) {
      if (method !== 'GET' || body !== null) {
        finish(reject, new TypeError('Failed to fetch'));
        return;
      }
      const entry = data.blob === null ? __tbLookupObjectUrl(url) : data.blob;
      if (entry === null) {
        finish(reject, new TypeError('Failed to fetch'));
        return;
      }
      const contents = __tbBytesCopy(entry.contents);
      const range = __tbHeadersLookupRaw(headers, 'range');
      if (range === null) {
        const blobType = entry.type === null || entry.type === undefined ? '' : entry.type;
        const fields = [
          ['content-length', String(contents.length)],
          ['content-type', host.__tbExtractMimeType(blobType) === '' ? '' : blobType],
        ];
        finish(resolve, __tbMakeResponse(__tbBodyBytes(contents), 200, 'OK', url, null, fields, 'basic', false));
        return;
      }
      const parsed = __tbParseRange(range, contents.length);
      if (parsed === null) {
        finish(reject, new TypeError('Failed to fetch'));
        return;
      }
      const fields = [
        ['content-range', 'bytes ' + parsed.start + '-' + parsed.end + '/' + contents.length],
        ['content-length', String(parsed.end - parsed.start + 1)],
        ['content-type', entry.type === null || entry.type === undefined ? '' : entry.type],
      ];
      finish(resolve, __tbMakeResponse(
        __tbBodyBytes(__tbBytesCopy(contents, parsed.start, parsed.end + 1)),
        206, 'Partial Content', url, entry.type, fields, 'basic', false,
      ));
      return;
    }
    // https://fetch.spec.whatwg.org/#keepalive-flag
    if (host.__tbKeepaliveQuotaFor === undefined) {
      const keepaliveQuotas = host.slots('tinybrowser.keepalive.quota');
      host.__tbKeepaliveQuotaFor = key => {
        const slotKey = key !== null && (typeof key === 'object' || typeof key === 'function')
          ? key
          : host;
        let quota = keepaliveQuotas.get(slotKey);
        if (quota === undefined) {
          quota = { bytes: 0 };
          keepaliveQuotas.set(slotKey, quota);
        }
        return quota;
      };
    }
    let keepaliveReserved = 0;
    const keepaliveQuota = keepalive ? host.__tbKeepaliveQuotaFor(globalThis.navigator) : null;
    if (keepaliveQuota !== null) {
      const size = typeof data.bodySize === 'number' && data.bodySize > 0 ? data.bodySize : 0;
      if (keepaliveQuota.bytes + size > 65536) {
        finish(reject, new TypeError('Failed to fetch'));
        return;
      }
      keepaliveQuota.bytes += size;
      keepaliveReserved = size;
    }
    const releaseKeepalive = () => {
      if (keepaliveReserved > 0 && keepaliveQuota !== null) {
        keepaliveQuota.bytes -= Math.min(keepaliveQuota.bytes, keepaliveReserved);
        keepaliveReserved = 0;
      }
    };
    // https://fetch.spec.whatwg.org/#concept-request-url
    const hash = url.indexOf('#');
    const networkUrl = hash === -1 ? url : url.slice(0, hash);
    if (data.bodySourceIsStream) {
      transmission = __tbTransmitBody(body, () => {
        __tbCancelPageRequest(requestID);
        finish(reject, new TypeError('Failed to fetch'));
      });
    }
    requestID = __tbQueuePageRequest(networkUrl, method, body, headers, {
      mode,
      credentials,
      redirect,
      keepalive,
      bodySize: data.bodySize,
      upload: transmission === null ? null : transmission.id,
      integrity: data.integrity,
      cache: data.cache,
      delivery: method !== 'HEAD' && data.integrity === '' ? 'stream' : 'buffer',
      referrerPolicy: data.referrerPolicy,
    }, referrer, outcome => {
      releaseKeepalive();
      const status = outcome.status;
      const statusText = outcome.statusText;
      const outcomeBody = outcome.body;
      const finalUrl = outcome.url;
      const type = outcome.contentType;
      const fields = outcome.headers;
      const responseType = outcome.responseType;
      if (responseType !== 'error') {
        // https://fetch.spec.whatwg.org/#concept-filtered-response-opaque-redirect
        if (responseType === 'opaqueredirect'
            || (redirect === 'manual' && (status === 301 || status === 302 || status === 303 || status === 307 || status === 308))) {
          finish(resolve, __tbMakeResponse(__tbBodyBytes(new __tbUint8Array(0)), 0, '', url, '', [], 'opaqueredirect', false));
          return;
        }
        if (status === 204 || status === 205 || status === 304) {
          if (outcomeBody.kind === 'stream') host.__tbCancelBody(outcomeBody.id);
          finish(resolve, __tbWithSignal(__tbMakeResponse(outcomeBody, status, statusText, finalUrl, type, fields, responseType, outcome.redirectCount > 0), signal));
          return;
        }
        if (outcomeBody.kind === 'stream') {
          finish(resolve, __tbMakeStreamingResponse(outcome, signal));
          return;
        }
        const response = __tbWithSignal(__tbMakeResponse(outcomeBody, status, statusText, finalUrl, type, fields, responseType, outcome.redirectCount > 0), signal);
        // https://fetch.spec.whatwg.org/#concept-head
        if (method === 'HEAD') __tbBrand(response, __tbResponseData).stream = null;
        finish(resolve, response);
      } else {
        if (transmission !== null) transmission.cancel(new TypeError('Failed to fetch'));
        finish(reject, new TypeError('Failed to fetch'));
      }
    });
  });
};
// https://w3c.github.io/FileAPI/#blob
