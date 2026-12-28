import { __tbBrand, __tbDefineInterface, __tbHasBrand, __tbIDLString, __tbIDLUSVString } from '../bindings.js';
import {
  ArrayBuffer, Boolean, Date, JSON, Number, String, Symbol, __tbApply, __tbArray, __tbBytesCopy,
  __tbDefineProperty, __tbStringEndsWith, __tbStringSplit, __tbStringToLowerCase, __tbStringTrim,
  TypeError, __tbUint8Array,
} from '../primordials.js';
import { __tbDecodeBytes, __tbIsArrayBuffer, __tbUtf8Encode } from './encoding.js';
import {
  __tbByteString, __tbCancelPageRequest, __tbHeadersAppendRaw, __tbHeadersConstructor,
  __tbHeadersGet, __tbHeadersList, __tbHeadersLookupRaw, __tbIsHeaderName, __tbIsHeaderValue,
  __tbLookupObjectUrl, __tbQueuePageRequest,
} from './fetch.js';
import { __tbBlobData, __tbParamsSlots } from './file_data.js';
import { __tbMakeBlob } from './file.js';
import { __tbEventTargetConstructor } from './constructors.js';
import { __tbSetManagedHandler } from './messaging.js';

// https://xhr.spec.whatwg.org/#the-xmlhttprequest-interface
const __tbXhrData = host.slots('tinybrowser.xhr');
const __tbXhrResetDocument = (data, value) => { data.responseDocument = value; };
const __tbXhrCancel = data => {
  data.generation++;
  __tbCancelPageRequest(data.request);
  data.request = null;
  if (data.timer !== null) clearTimeout(data.timer);
  data.timer = null;
};
// https://xhr.spec.whatwg.org/#request-error-steps
const __tbXhrResetResponse = data => {
  __tbXhrCancel(data);
  data.sent = false;
  data.state = 4;
  data.status = 0;
  data.responseURL = '';
  data.responseHeaders = new __tbHeadersConstructor();
  data.responseBytes = host.slots.bytes(0);
  __tbXhrResetDocument(data, undefined);
};
// https://xhr.spec.whatwg.org/#request-error-steps
const __tbXhrError = (xhr, data, type) => {
  __tbXhrResetResponse(data);
  xhr.dispatchEvent(new Event('readystatechange'));
  xhr.dispatchEvent(new ProgressEvent(type));
  xhr.dispatchEvent(new ProgressEvent('loadend'));
};
// https://xhr.spec.whatwg.org/#request-error-steps
const __tbXhrSyncError = (data, message) => {
  __tbXhrResetResponse(data);
  throw new DOMException(message, 'NetworkError');
};
// https://xhr.spec.whatwg.org/#the-timeout-attribute
const __tbXhrTimeout = (xhr, data) => {
  if (data.timer !== null) clearTimeout(data.timer);
  data.timer = null;
  if (!data.sent || data.timeout === 0) return;
  const generation = data.generation;
  data.timer = host.__tb_timeouts.length;
  host.__tb_timeouts[data.timer] = () => {
    if (data.sent && data.generation === generation) __tbXhrError(xhr, data, 'timeout');
  };
  host.__scheduleTimeout(data.timer, Math.max(0, data.started + data.timeout - Date.now()));
};
// https://fetch.spec.whatwg.org/#bodyinit-safely-extract
const __tbSyncRequestBody = body => {
  if (body === null || body === undefined) return { bytes: new __tbUint8Array(0), type: null };
  if (__tbHasBrand(body, __tbBlobData)) {
    const stored = __tbBlobData.get(body);
    return { bytes: stored.bytes, type: body.type || null };
  }
  if (__tbIsArrayBuffer(body)) return { bytes: new __tbUint8Array(body), type: null };
  if (ArrayBuffer.isView(body)) {
    return {
      bytes: new __tbUint8Array(body.buffer, body.byteOffset, body.byteLength),
      type: null,
    };
  }
  if (__tbHasBrand(body, __tbParamsSlots)) {
    return {
      bytes: __tbUtf8Encode(String(body)),
      type: 'application/x-www-form-urlencoded;charset=UTF-8',
    };
  }
  return {
    bytes: __tbUtf8Encode(String(body)),
    type: 'text/plain;charset=UTF-8',
  };
};
// https://xhr.spec.whatwg.org/#final-mime-type
// https://xhr.spec.whatwg.org/#response-mime-type
const __tbXhrFinalMime = data => {
  if (data.overrideMimeType !== null) return data.overrideMimeType;
  const header = __tbApply(__tbHeadersGet, data.responseHeaders, ['content-type']);
  const mime = header === null ? '' : host.__tbExtractMimeType(header);
  return mime === '' ? 'text/xml' : mime;
};
// https://xhr.spec.whatwg.org/#handle-response-end-of-body
const __tbXhrFinish = (xhr, data, generation, status, bytes, url, fields, sync) => {
  if (data.generation !== generation || !data.sent) return;
  data.request = null;
  if (status === 0) {
    __tbXhrError(xhr, data, 'error');
    return;
  }
  data.status = status;
  data.responseURL = url;
  // https://fetch.spec.whatwg.org/#concept-response-header-list
  data.responseHeaders = new __tbHeadersConstructor(fields);
  // https://xhr.spec.whatwg.org/#handle-response-end-of-body
  if (sync) {
    data.responseBytes = host.slots.bytes(bytes);
  } else {
    data.state = 2;
    xhr.dispatchEvent(new Event('readystatechange'));
    if (data.generation !== generation || data.state !== 2 || !data.sent) return;
    data.responseBytes = host.slots.bytes(bytes);
    if (bytes.length) {
      data.state = 3;
      xhr.dispatchEvent(new Event('readystatechange'));
      if (data.generation !== generation || data.state !== 3 || !data.sent) return;
      xhr.dispatchEvent(new ProgressEvent('progress', { loaded: bytes.length }));
      if (data.generation !== generation || data.state !== 3 || !data.sent) return;
    }
  }
  if (data.timer !== null) clearTimeout(data.timer);
  data.timer = null;
  data.state = 4;
  data.sent = false;
  xhr.dispatchEvent(new Event('readystatechange'));
  if (data.generation !== generation || data.state !== 4) return;
  xhr.dispatchEvent(new ProgressEvent('load', { loaded: bytes.length }));
  xhr.dispatchEvent(new ProgressEvent('loadend', { loaded: bytes.length }));
};
// https://xhr.spec.whatwg.org/#xmlhttprequesteventtarget
const __tbXhrTargetKey = Symbol('XMLHttpRequestEventTarget');
const __tbXhrHandlers = host.slots('tinybrowser.xhr.handlers');
const XMLHttpRequestEventTarget = class XMLHttpRequestEventTarget extends __tbEventTargetConstructor {
  constructor(...args) {
    if (args[0] !== __tbXhrTargetKey) throw new TypeError('Illegal constructor');
    super();
    __tbXhrHandlers.set(this, { __proto__: null });
  }
};
const XMLHttpRequestUpload = class XMLHttpRequestUpload extends XMLHttpRequestEventTarget {
  constructor(...args) {
    if (args[0] !== __tbXhrTargetKey) throw new TypeError('Illegal constructor');
    super(__tbXhrTargetKey);
  }
};
const XMLHttpRequest = class XMLHttpRequest extends XMLHttpRequestEventTarget {
  constructor() {
    super(__tbXhrTargetKey);
    __tbXhrData.set(this, {
        __proto__: null,
        state: 0, sent: false, method: '', url: '', headers: new __tbHeadersConstructor(),
        responseHeaders: new __tbHeadersConstructor(), responseURL: '', status: 0, responseBytes: host.slots.bytes(0),
        responseType: '', overrideMimeType: null, timeout: 0, withCredentials: false, sync: false, generation: 0,
        request: null, timer: null, started: 0, responseDocument: undefined,
        upload: new XMLHttpRequestUpload(__tbXhrTargetKey),
    });
  }
  get readyState() { return __tbBrand(this, __tbXhrData).state; }
  get status() { return __tbBrand(this, __tbXhrData).status; }
  get statusText() { return ''; }
  get responseURL() { return __tbBrand(this, __tbXhrData).responseURL; }
  get upload() { return __tbBrand(this, __tbXhrData).upload; }
  get timeout() { return __tbBrand(this, __tbXhrData).timeout; }
  set timeout(value) {
    const data = __tbBrand(this, __tbXhrData);
    // https://xhr.spec.whatwg.org/#the-timeout-attribute
    if (data.sync) throw new DOMException('Synchronous requests do not support timeout', 'InvalidAccessError');
    data.timeout = Number(value) >>> 0;
    __tbXhrTimeout(this, data);
  }
  get withCredentials() { return __tbBrand(this, __tbXhrData).withCredentials; }
  set withCredentials(value) {
    const data = __tbBrand(this, __tbXhrData);
    if (data.state > 1 || data.sent) throw new DOMException('Request already sent', 'InvalidStateError');
    data.withCredentials = Boolean(value);
  }
  get responseType() { return __tbBrand(this, __tbXhrData).responseType; }
  set responseType(value) {
    const data = __tbBrand(this, __tbXhrData);
    // https://xhr.spec.whatwg.org/#the-responsetype-attribute
    if (data.state >= 3) throw new DOMException('Response loading', 'InvalidStateError');
    const next = String(value);
    // https://xhr.spec.whatwg.org/#dom-xmlhttprequest-responsetype — unknown values are silently ignored rather than throwing WebIDL TypeError, matching Chrome and Firefox
    if (!['', 'text', 'json', 'arraybuffer', 'blob', 'document'].includes(next)) return;
    if (data.sync) throw new DOMException('Synchronous requests do not support responseType', 'InvalidAccessError');
    data.responseType = next;
  }
  get responseText() {
    const data = __tbBrand(this, __tbXhrData);
    if (data.responseType !== '' && data.responseType !== 'text') throw new DOMException('Not a text response', 'InvalidStateError');
    return data.state < 3 ? '' : __tbDecodeBytes(data.responseBytes, 'utf-8', false, false);
  }
  get response() {
    // https://xhr.spec.whatwg.org/#dom-xmlhttprequest-response
    const data = __tbBrand(this, __tbXhrData);
    if (data.responseType === '' || data.responseType === 'text') return this.responseText;
    if (data.state !== 4) return null;
    if (data.responseType === 'arraybuffer') return __tbBytesCopy(data.responseBytes).buffer;
    if (data.responseType === 'blob') {
      // https://xhr.spec.whatwg.org/#the-response-attribute
      return __tbMakeBlob(__tbBytesCopy(data.responseBytes), __tbXhrFinalMime(data));
    }
    if (data.responseType === 'json') {
      try { return JSON.parse(__tbDecodeBytes(data.responseBytes, 'utf-8', false, false)); }
      catch (_) { return null; }
    }
    if (data.responseType === 'document') return this.responseXML;
    return null;
  }
  get responseXML() {
    // https://xhr.spec.whatwg.org/#response-xml
    if (globalThis.document === undefined) return null;
    const data = __tbBrand(this, __tbXhrData);
    if (data.responseType !== '' && data.responseType !== 'document') {
      throw new DOMException('Not a document response', 'InvalidStateError');
    }
    if (data.state !== 4) return null;
    if (data.responseDocument !== undefined) return data.responseDocument;
    const header = data.overrideMimeType || __tbApply(__tbHeadersGet, data.responseHeaders, ['content-type']) || '';
    const essence = __tbApply(__tbStringTrim, __tbApply(__tbStringSplit, __tbIDLString(header), [';'])[0], []);
    const mime = __tbApply(__tbStringToLowerCase, essence, []);
    const xml = mime === 'text/xml' || mime === 'application/xml' || mime === 'application/xhtml+xml'
      || mime === 'image/svg+xml' || __tbApply(__tbStringEndsWith, mime, ['+xml']);
    const supported = ['text/html', 'text/xml', 'application/xml', 'application/xhtml+xml', 'image/svg+xml'];
    let type = null;
    if (xml) type = __tbArray.indexOf(supported, mime) !== -1 ? mime : 'application/xml';
    else if (mime === 'text/html' && data.responseType === 'document') type = 'text/html';
    if (type === null) {
      __tbXhrResetDocument(data, null);
      return null;
    }
    let source;
    try {
      source = host.__tbDecodeXmlResponse(data.responseBytes, header);
    } catch (_) {
      __tbXhrResetDocument(data, null);
      return null;
    }
    let parsed;
    try {
      // https://xhr.spec.whatwg.org/#document-response
      parsed = host.__tbXhrParseDocument(source, type, data.responseURL);
    } catch (_) {
      parsed = null;
    }
    // https://xhr.spec.whatwg.org/#document-response
    if (parsed !== null && parsed.documentElement !== null
      && parsed.documentElement.localName === 'parsererror'
      && parsed.documentElement.namespaceURI === 'http://www.mozilla.org/newlayout/xml/parsererror.xml') parsed = null;
    data.responseDocument = parsed !== null && parsed.documentElement !== null ? parsed : null;
    return data.responseDocument;
  }
  // https://xhr.spec.whatwg.org/#the-open(
  open(method, url, async) {
    const data = __tbBrand(this, __tbXhrData);
    const verb = String(method);
    if (!/^[!#$%&'*+.^_`|~0-9A-Za-z-]+$/.test(verb)) throw new DOMException('Invalid HTTP method', 'SyntaxError');
    if (/^(CONNECT|TRACE|TRACK)$/i.test(verb)) throw new DOMException('Forbidden HTTP method', 'SecurityError');
    const parsed = host.__tbEncodingParseUrl(__tbIDLUSVString(url));
    if (parsed == null) throw new DOMException('Invalid URL', 'SyntaxError');
    // https://xhr.spec.whatwg.org/#the-open(
    const asynchronous = arguments.length < 3 ? true : Boolean(async);
    if (!asynchronous && (data.timeout !== 0 || data.responseType !== '')) {
      throw new DOMException('Synchronous requests do not support timeout or responseType', 'InvalidAccessError');
    }
    __tbXhrCancel(data);
    data.sync = !asynchronous;
    data.method = /^(GET|HEAD|POST|PUT|DELETE|OPTIONS)$/i.test(verb) ? verb.toUpperCase() : verb;
    data.url = parsed;
    data.sent = false;
    data.headers = new __tbHeadersConstructor();
    data.responseHeaders = new __tbHeadersConstructor();
    data.responseURL = '';
    data.responseBytes = host.slots.bytes(0);
    __tbXhrResetDocument(data, undefined);
    data.status = 0;
    if (data.state !== 1) {
      data.state = 1;
      this.dispatchEvent(new Event('readystatechange'));
    }
  }
  // https://xhr.spec.whatwg.org/#the-setrequestheader(
  setRequestHeader(name, value) {
    const data = __tbBrand(this, __tbXhrData);
    if (data.state !== 1 || data.sent) throw new DOMException('Request not open', 'InvalidStateError');
    // https://xhr.spec.whatwg.org/#dom-xmlhttprequest-setrequestheader
    const headerName = __tbByteString(name);
    const headerValue = __tbByteString(value).replace(/^[\t\n\r ]+|[\t\n\r ]+$/g, '');
    if (!__tbIsHeaderName(headerName) || !__tbIsHeaderValue(headerValue)) {
      throw new DOMException('Invalid header', 'SyntaxError');
    }
    __tbHeadersAppendRaw(data.headers, headerName, headerValue);
  }
  // https://xhr.spec.whatwg.org/#the-send(
  send(body = null) {
    const data = __tbBrand(this, __tbXhrData);
    if (data.state !== 1 || data.sent) throw new DOMException('Request not open', 'InvalidStateError');
    if (data.method === 'GET' || data.method === 'HEAD') body = null;
    data.sent = true;
    data.started = Date.now();
    const generation = data.generation;
    this.dispatchEvent(new ProgressEvent('loadstart'));
    if (data.state !== 1 || !data.sent || data.generation !== generation) return;
    if (data.sync) {
      // https://w3c.github.io/webappsec-csp/#should-request-be-blocked-by-content-security-policy
      // https://xhr.spec.whatwg.org/#request-error-steps
      if (host.__tbCspAllowsConnect(data.url) === false) {
        __tbXhrSyncError(data, 'The request was blocked by Content Security Policy.');
      }
      // https://fetch.spec.whatwg.org/#scheme-fetch
      if (data.url.indexOf('blob:') === 0) {
        if (data.method !== 'GET') {
          __tbXhrSyncError(data, 'The request failed due to a network error.');
        }
        const entry = __tbLookupObjectUrl(data.url);
        if (entry === null) {
          __tbXhrSyncError(data, 'The request failed due to a network error.');
        }
        const bytes = __tbBytesCopy(entry.contents);
        // https://fetch.spec.whatwg.org/#scheme-fetch
        __tbXhrFinish(this, data, generation, 200, bytes, data.url, [['content-type', entry.type]], true);
        return;
      }
      const payload = __tbSyncRequestBody(body);
      if (payload === null) {
        __tbXhrSyncError(data, 'The request body could not be extracted.');
      }
      const type = __tbApply(__tbHeadersGet, data.headers, ['content-type']) === null ? payload.type : null;
      const fields = __tbArray.map(__tbHeadersList(data.headers), entry => [entry[0], entry[1]]);
      // https://xhr.spec.whatwg.org/#the-send(
      const result = host.__tbSyncFetch(data.url, data.method, payload.bytes, type, fields, { referrer: 'about:client', withCredentials: data.withCredentials === true }, data.timeout);
      if (result === null || result === undefined) {
        __tbXhrSyncError(data, 'The request failed due to a network error.');
      }
      __tbXhrFinish(this, data, generation, result[0], result[1], result[2], result[3], true);
      return;
    }
    // https://fetch.spec.whatwg.org/#scheme-fetch
    if (data.url.indexOf('blob:') === 0) {
      const blobGeneration = data.generation;
      const entry = data.method === 'GET' ? __tbLookupObjectUrl(data.url) : null;
      setTimeout(() => {
        if (entry === null) {
          __tbXhrError(this, data, 'error');
          return;
        }
        const bytes = __tbBytesCopy(entry.contents);
        __tbXhrFinish(this, data, blobGeneration, 200, bytes, data.url,
          [['content-type', entry.type]], false);
      }, 0);
      __tbXhrTimeout(this, data);
      return;
    }
    data.request = __tbQueuePageRequest(data.url, data.method, body, data.headers, {
      mode: 'cors',
      credentials: data.withCredentials ? 'include' : 'same-origin',
      redirect: 'follow',
      keepalive: false,
      bodySize: 0,
      delivery: 'buffer',
    }, 'about:client', outcome => {
      if (outcome.body.kind === 'undecodable') __tbXhrError(this, data, 'error');
      else __tbXhrFinish(this, data, generation, outcome.status, outcome.body.bytes, outcome.url, outcome.headers, false);
    }, 'xmlhttprequest');
    __tbXhrTimeout(this, data);
  }
  // https://xhr.spec.whatwg.org/#the-abort(
  abort() {
    const data = __tbBrand(this, __tbXhrData);
    if (data.sent || data.state === 2 || data.state === 3) {
      __tbXhrError(this, data, 'abort');
    } else {
      __tbXhrCancel(data);
      data.status = 0;
      data.responseURL = '';
      data.responseHeaders = new __tbHeadersConstructor();
      data.responseBytes = host.slots.bytes(0);
      __tbXhrResetDocument(data, undefined);
    }
    if (data.state === 4) data.state = 0;
  }
  getResponseHeader(name) {
    const data = __tbBrand(this, __tbXhrData);
    const headerName = __tbByteString(name);
    if (data.state < 2 || !__tbIsHeaderName(headerName)) return null;
    return __tbHeadersLookupRaw(data.responseHeaders, headerName.toLowerCase());
  }
  getAllResponseHeaders() {
    const data = __tbBrand(this, __tbXhrData);
    if (data.state < 2) return '';
    return __tbArray.map(__tbHeadersList(data.responseHeaders), entry => [entry[0], entry[1]])
      .toSorted(([left], [right]) => left.localeCompare(right))
      .map(([name, value]) => name + ': ' + value + '\r\n').join('');
  }
  // https://xhr.spec.whatwg.org/#the-overridemimetype(
  overrideMimeType(value) {
    const data = __tbBrand(this, __tbXhrData);
    if (data.state >= 3) throw new DOMException('Response loading', 'InvalidStateError');
    // https://xhr.spec.whatwg.org/#the-overridemimetype(
    const parsed = host.__tbParseMimeType(String(value));
    data.overrideMimeType = parsed === '' ? 'application/octet-stream' : parsed;
  }
};
for (const [name, value] of [['UNSENT', 0], ['OPENED', 1], ['HEADERS_RECEIVED', 2], ['LOADING', 3], ['DONE', 4]]) {
  for (const target of [XMLHttpRequest, XMLHttpRequest.prototype]) {
    __tbDefineProperty(target, name, { __proto__: null, value, writable: false, enumerable: true, configurable: false });
  }
}
// https://html.spec.whatwg.org/multipage/webappapis.html#event-handler-idl-attributes
const __tbXhrEventHandlers = (prototype, names) => {
  for (let index = 0; index < names.length; index++) {
    const name = names[index];
    const type = name.slice(2);
    const get = function () { return __tbBrand(this, __tbXhrHandlers)[name] ?? null; };
    const set = function (value) {
      __tbSetManagedHandler(this, __tbBrand(this, __tbXhrHandlers), type, name, value);
    };
    __tbDefineProperty(get, 'name', { __proto__: null, value: `get ${name}`, configurable: true });
    __tbDefineProperty(set, 'name', { __proto__: null, value: `set ${name}`, configurable: true });
    __tbDefineProperty(prototype, name, { __proto__: null, get, set, enumerable: true, configurable: true });
  }
};
__tbXhrEventHandlers(XMLHttpRequestEventTarget.prototype,
  ['onloadstart', 'onprogress', 'onabort', 'onerror', 'onload', 'ontimeout', 'onloadend']);
__tbXhrEventHandlers(XMLHttpRequest.prototype, ['onreadystatechange']);
__tbDefineProperty(XMLHttpRequestEventTarget.prototype, Symbol.toStringTag, { __proto__: null, value: 'XMLHttpRequestEventTarget', configurable: true });
__tbDefineProperty(XMLHttpRequest.prototype, Symbol.toStringTag, { __proto__: null, value: 'XMLHttpRequest', configurable: true });
__tbDefineProperty(XMLHttpRequestUpload.prototype, Symbol.toStringTag, { __proto__: null, value: 'XMLHttpRequestUpload', configurable: true });

// https://webidl.spec.whatwg.org/#es-interfaces
__tbDefineInterface('XMLHttpRequestEventTarget', XMLHttpRequestEventTarget);
__tbDefineInterface('XMLHttpRequestUpload', XMLHttpRequestUpload);
__tbDefineInterface('XMLHttpRequest', XMLHttpRequest);
