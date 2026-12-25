import { __tbBrand, __tbDefineInterface, __tbHasBrand } from '../bindings.js';
import {
  ArrayBuffer, Boolean, Number, Object, String, Symbol, TypeError, __tbArray, __tbArrayFrom,
  __tbBytesCopy, __tbConstruct, __tbDefineProperty, __tbEventEntry, __tbObjectCreate,
  __tbUint8Array,
} from '../primordials.js';
import { __tbIsArrayBuffer, __tbUtf8Encode } from './encoding.js';
import { __tbEventConstructor, __tbEventTargetConstructor } from './constructors.js';
import { __tbBlobData } from './file_data.js';
import { __tbMakeBlob } from './file.js';
import { __tbMessageEventConstructor } from './messaging.js';

// https://websockets.spec.whatwg.org/#the-websocket-interface
const __tbWebSocketData = host.slots('tinybrowser.websocket.data');
const __tbWebSocketSockets = __tbObjectCreate(null);
const __tbWebSocketBrand = value => __tbBrand(value, __tbWebSocketData, 'Illegal invocation');
// https://websockets.spec.whatwg.org/#dom-websocket-websocket
const __tbWebSocketToken = /^[!#$%&'*+\-.^_`|~0-9A-Za-z]+$/;
const __tbWebSocketCloseEventData = host.slots.event('tinybrowser.closeevent.data');
const __tbCloseEventFresh = () => ({ __proto__: null, wasClean: false, code: 0, reason: '' });
const CloseEvent = class CloseEvent extends __tbEventConstructor {
  constructor(type, init) {
    const eventInit = init === undefined ? {} : Object(init);
    const event = __tbConstruct(__tbEventConstructor, [String(type), eventInit], new.target);
    __tbWebSocketCloseEventData.set(event, {
      __proto__: null,
      wasClean: eventInit.wasClean === undefined ? false : Boolean(eventInit.wasClean),
      code: eventInit.code === undefined ? 0 : Number(eventInit.code) & 0xffff,
      reason: eventInit.reason === undefined ? '' : String(eventInit.reason),
    });
    return event;
  }
  get wasClean() { return __tbEventEntry(this, __tbWebSocketCloseEventData, __tbCloseEventFresh).wasClean; }
  get code() { return __tbEventEntry(this, __tbWebSocketCloseEventData, __tbCloseEventFresh).code; }
  get reason() { return __tbEventEntry(this, __tbWebSocketCloseEventData, __tbCloseEventFresh).reason; }
};
__tbDefineProperty(CloseEvent.prototype, Symbol.toStringTag, {
  __proto__: null,
  value: 'CloseEvent', writable: false, enumerable: false, configurable: true,
});
// https://websockets.spec.whatwg.org/#feedback-from-the-protocol
host.__tbWebSocketOpened = function(id, protocol, extensions) {
  const socket = __tbWebSocketSockets[id];
  if (socket === undefined) return;
  const data = __tbWebSocketData.get(socket);
  if (data === undefined || data.state !== 0) return;
  // https://websockets.spec.whatwg.org/#dom-websocket-protocol
  data.state = 1;
  data.protocol = protocol === null || protocol === undefined ? '' : String(protocol);
  data.extensions = String(extensions === undefined ? '' : extensions);
  host.__tbDispatchTargetTrusted(socket, new Event('open'));
};
host.__tbWebSocketSent = function(id, bytes) {
  const socket = __tbWebSocketSockets[id];
  if (socket === undefined) return;
  const data = __tbWebSocketData.get(socket);
  if (data === undefined) return;
  // https://websockets.spec.whatwg.org/#dom-websocket-bufferedamount
  data.bufferedAmount = Math.max(0, data.bufferedAmount - Number(bytes));
};
// https://websockets.spec.whatwg.org/#feedback-from-the-protocol
host.__tbFireWebSocketEvent = function(id, kind, text, bytes, code, reason, clean) {
  const socket = __tbWebSocketSockets[id];
  if (socket === undefined) return;
  const data = __tbWebSocketData.get(socket);
  if (data === undefined) return;
  if (kind === 'message') {
    // https://websockets.spec.whatwg.org/#dom-websocket-binarytype
    let value;
    if (text !== null && text !== undefined) value = String(text);
    else if (data.binaryType === 'arraybuffer') value = __tbBytesCopy(bytes).buffer;
    else value = __tbMakeBlob(__tbBytesCopy(bytes), '');
    host.__tbDispatchTargetTrusted(socket, new __tbMessageEventConstructor('message', { data: value }));
  } else if (kind === 'fail') {
    // https://websockets.spec.whatwg.org/#feedback-from-the-protocol
    host.__tbDispatchTargetTrusted(socket, new Event('error'));
  } else if (kind === 'close') {
    data.state = 3;
    delete __tbWebSocketSockets[id];
    host.__tbDispatchTargetTrusted(socket, new CloseEvent('close', {
      wasClean: Boolean(clean), code: Number(code), reason: String(reason),
    }));
  }
};
// https://websockets.spec.whatwg.org/#the-websocket-interface
const WebSocket = class WebSocket extends __tbEventTargetConstructor {
  constructor(url, protocols) {
    super();
    // https://webidl.spec.whatwg.org/#dfn-required-argument
    if (arguments.length === 0) {
      throw new TypeError("Failed to construct 'WebSocket': 1 argument required, but only 0 present.");
    }
    const base = globalThis.location === undefined ? undefined : globalThis.location.href;
    let parsed;
    try {
      parsed = base === undefined ? new URL(String(url)) : new URL(String(url), base);
    } catch (_) {
      throw new DOMException("Failed to construct 'WebSocket': The URL is invalid.", 'SyntaxError');
    }
    // https://websockets.spec.whatwg.org/#dom-websocket-websocket
    if (parsed.protocol === 'http:') parsed.protocol = 'ws:';
    else if (parsed.protocol === 'https:') parsed.protocol = 'wss:';
    if (parsed.protocol !== 'ws:' && parsed.protocol !== 'wss:') {
      throw new DOMException(
        "Failed to construct 'WebSocket': The URL's scheme must be either 'ws' or 'wss'.",
        'SyntaxError',
      );
    }
    if (parsed.hash !== '') {
      throw new DOMException(
        "Failed to construct 'WebSocket': The URL contains a fragment identifier.",
        'SyntaxError',
      );
    }
    let list = [];
    if (protocols !== undefined && protocols !== null) {
      let values;
      if (typeof protocols === 'string') {
        values = [protocols];
      } else {
        // https://webidl.spec.whatwg.org/#es-sequence — a non-iterable second argument is a TypeError
        if (typeof protocols[Symbol.iterator] !== 'function') {
          throw new TypeError("Failed to construct 'WebSocket': The protocols argument is not iterable.");
        }
        values = __tbArrayFrom(protocols);
      }
      for (let index = 0; index < values.length; index++) {
        const protocol = String(values[index]);
        if (!__tbWebSocketToken.test(protocol)) {
          throw new DOMException(
            "Failed to construct 'WebSocket': The subprotocol '" + protocol + "' is invalid.",
            'SyntaxError',
          );
        }
        if (__tbArray.indexOf(list, protocol) !== -1) {
          throw new DOMException(
            "Failed to construct 'WebSocket': The subprotocol '" + protocol + "' is duplicated.",
            'SyntaxError',
          );
        }
        // https://websockets.spec.whatwg.org/#dom-websocket-websocket — a repeated subprotocol is rejected regardless of case
        for (let other = 0; other < list.length; other++) {
          if (list[other].toLowerCase() === protocol.toLowerCase()) {
            throw new DOMException(
              "Failed to construct 'WebSocket': The subprotocol '" + protocol + "' is duplicated.",
              'SyntaxError',
            );
          }
        }
        __tbArray.push(list, protocol);
      }
    }
    const id = host.__tbNextWebSocketId();
    if (!host.__tbWebSocketOpen(id, parsed.href, list)) {
      throw new DOMException("Failed to construct 'WebSocket': The URL is invalid.", 'SyntaxError');
    }
    __tbWebSocketData.set(this, {
      __proto__: null,
      id: id,
      url: parsed.href,
      state: 0,
      protocol: '',
      extensions: '',
      binaryType: 'blob',
      bufferedAmount: 0,
    });
    __tbWebSocketSockets[id] = this;
  }
  get url() { return __tbWebSocketBrand(this).url; }
  get readyState() { return __tbWebSocketBrand(this).state; }
  get protocol() { return __tbWebSocketBrand(this).protocol; }
  get extensions() { return __tbWebSocketBrand(this).extensions; }
  get binaryType() { return __tbWebSocketBrand(this).binaryType; }
  set binaryType(value) {
    const data = __tbWebSocketBrand(this);
    // https://websockets.spec.whatwg.org/#dom-websocket-binarytype — an unknown value is ignored, matching Chrome and Firefox
    const next = String(value);
    if (next === 'blob' || next === 'arraybuffer') data.binaryType = next;
  }
  get bufferedAmount() { return __tbWebSocketBrand(this).bufferedAmount; }
  // https://websockets.spec.whatwg.org/#dom-websocket-send
  send(data) {
    const entry = __tbWebSocketBrand(this);
    if (entry.state === 0) throw new DOMException('Still in CONNECTING state.', 'InvalidStateError');
    if (entry.state !== 1) return;
    // https://websockets.spec.whatwg.org/#websocket-constructor-usvstring
    let text = null;
    let bytes = null;
    if (__tbHasBrand(data, __tbBlobData)) {
      bytes = __tbBytesCopy(__tbBlobData.get(data).bytes);
    } else if (__tbIsArrayBuffer(data)) {
      bytes = __tbBytesCopy(new __tbUint8Array(data));
    } else if (ArrayBuffer.isView(data)) {
      bytes = __tbBytesCopy(new __tbUint8Array(data.buffer, data.byteOffset, data.byteLength));
    } else {
      text = String(data);
    }
    const payload = text === null ? bytes : __tbUtf8Encode(text);
    // https://websockets.spec.whatwg.org/#dom-websocket-bufferedamount
    entry.bufferedAmount += payload.length;
    host.__tbWebSocketSend(entry.id, text, bytes);
  }
  // https://websockets.spec.whatwg.org/#dom-websocket-close
  close(code, reason) {
    const entry = __tbWebSocketBrand(this);
    let closeCode = 0;
    if (code !== undefined) {
      // https://webidl.spec.whatwg.org/#idl-unsigned-short — [Clamp] clamps to 65535 after the integer conversion
      const number = Number(code);
      closeCode = Number.isFinite(number) ? Math.min(Math.max(Math.trunc(number), 0), 0xffff) : 0;
      if (closeCode !== 1000 && (closeCode < 3000 || closeCode > 4999)) {
        throw new DOMException("Failed to execute 'close': The close code must be either 1000 or in the range 3000 to 4999.", 'InvalidAccessError');
      }
    }
    const closeReason = reason === undefined ? '' : String(reason);
    if (__tbUtf8Encode(closeReason).length > 123) {
      throw new DOMException("Failed to execute 'close': The close reason must not be longer than 123 UTF-8 bytes.", 'SyntaxError');
    }
    // https://websockets.spec.whatwg.org/#close-the-websocket
    if (entry.state === 2 || entry.state === 3) return;
    entry.state = 2;
    host.__tbWebSocketClose(entry.id, closeCode, closeReason);
  }
};
__tbDefineProperty(WebSocket.prototype, Symbol.toStringTag, {
  __proto__: null,
  value: 'WebSocket', writable: false, enumerable: false, configurable: true,
});
const __tbWebSocketStates = [['CONNECTING', 0], ['OPEN', 1], ['CLOSING', 2], ['CLOSED', 3]];
for (let index = 0; index < __tbWebSocketStates.length; index++) {
  const name = __tbWebSocketStates[index][0];
  const value = __tbWebSocketStates[index][1];
  __tbDefineProperty(WebSocket, name, {
    __proto__: null, value: value, writable: false, enumerable: true, configurable: false,
  });
  __tbDefineProperty(WebSocket.prototype, name, {
    __proto__: null, value: value, writable: false, enumerable: true, configurable: false,
  });
}

// https://webidl.spec.whatwg.org/#es-interfaces
__tbDefineInterface('CloseEvent', CloseEvent);
__tbDefineInterface('WebSocket', WebSocket);
