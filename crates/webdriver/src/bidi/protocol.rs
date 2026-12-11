// https://w3c.github.io/webdriver-bidi/#protocol

use std::sync::OnceLock;

use serde_json::{Value, json};

#[derive(Clone, Debug)]
pub(crate) struct BidiError {
    pub(crate) code: &'static str,
    pub(crate) message: String,
}

impl BidiError {
    pub(crate) fn new(code: &'static str, message: impl Into<String>) -> Self {
        Self {
            code,
            message: message.into(),
        }
    }

    pub(crate) fn invalid_argument(message: impl Into<String>) -> Self {
        Self::new("invalid argument", message)
    }

    // https://w3c.github.io/webdriver-bidi/#handle-an-incoming-message
    pub(crate) fn invalid_session_id() -> Self {
        Self::new("invalid session id", "no active session")
    }

    pub(crate) fn no_such_frame(message: impl Into<String>) -> Self {
        Self::new("no such frame", message)
    }

    pub(crate) fn unsupported_operation(message: impl Into<String>) -> Self {
        Self::new("unsupported operation", message)
    }

    // https://w3c.github.io/webdriver-bidi/#command-webExtension-install
    pub(crate) fn invalid_web_extension(message: impl Into<String>) -> Self {
        Self::new("invalid web extension", message)
    }

    // https://w3c.github.io/webdriver-bidi/#command-webExtension-install
    pub(crate) fn no_such_web_extension(message: impl Into<String>) -> Self {
        Self::new("no such web extension", message)
    }

    pub(crate) fn no_such_node(message: impl Into<String>) -> Self {
        Self::new("no such node", message)
    }

    pub(crate) fn no_such_element(message: impl Into<String>) -> Self {
        Self::new("no such element", message)
    }

    pub(crate) fn move_target_out_of_bounds(message: impl Into<String>) -> Self {
        Self::new("move target out of bounds", message)
    }

    pub(crate) fn no_such_handle(message: impl Into<String>) -> Self {
        Self::new("no such handle", message)
    }

    pub(crate) fn no_such_script(message: impl Into<String>) -> Self {
        Self::new("no such script", message)
    }

    pub(crate) fn no_such_intercept(message: impl Into<String>) -> Self {
        Self::new("no such intercept", message)
    }

    pub(crate) fn no_such_request(message: impl Into<String>) -> Self {
        Self::new("no such request", message)
    }

    pub(crate) fn no_such_user_context(message: impl Into<String>) -> Self {
        Self::new("no such user context", message)
    }

    pub(crate) fn no_such_alert(message: impl Into<String>) -> Self {
        Self::new("no such alert", message)
    }

    pub(crate) fn unable_to_capture_screen(message: impl Into<String>) -> Self {
        Self::new("unable to capture screen", message)
    }

    pub(crate) fn unable_to_set_cookie(message: impl Into<String>) -> Self {
        Self::new("unable to set cookie", message)
    }

    pub(crate) fn unknown_command(message: impl Into<String>) -> Self {
        Self::new("unknown command", message)
    }

    pub(crate) fn unknown_error(message: impl Into<String>) -> Self {
        Self::new("unknown error", message)
    }

    pub(crate) fn session_not_created(message: impl Into<String>) -> Self {
        Self::new("session not created", message)
    }
}

pub(crate) type BidiResult = Result<Value, BidiError>;

#[must_use]
pub(crate) fn ok_response(id: u64, result: &Value) -> Value {
    json!({
        "type": "success",
        "id": id,
        "result": result,
    })
}

#[must_use]
pub(crate) fn error_response(id: Option<u64>, err: &BidiError) -> Value {
    json!({
        "type": "error",
        "id": id,
        "error": err.code,
        "message": err.message,
    })
}

#[must_use]
pub(crate) fn event_message(method: &str, params: &Value) -> Value {
    json!({
        "type": "event",
        "method": method,
        "params": params,
    })
}

pub(crate) fn require_object<'a>(
    value: &'a Value,
    name: &str,
) -> Result<&'a serde_json::Map<String, Value>, BidiError> {
    value
        .as_object()
        .ok_or_else(|| BidiError::invalid_argument(format!("{name} must be an object")))
}

pub(crate) fn require_str<'a>(
    map: &'a serde_json::Map<String, Value>,
    key: &str,
) -> Result<&'a str, BidiError> {
    map.get(key)
        .and_then(Value::as_str)
        .ok_or_else(|| BidiError::invalid_argument(format!("{key} must be a string")))
}

pub(crate) fn optional_str<'a>(
    map: &'a serde_json::Map<String, Value>,
    key: &str,
) -> Result<Option<&'a str>, BidiError> {
    match map.get(key) {
        None => Ok(None),
        Some(Value::String(s)) => Ok(Some(s.as_str())),
        Some(_) => Err(BidiError::invalid_argument(format!(
            "{key} must be a string"
        ))),
    }
}

pub(crate) fn optional_bool(
    map: &serde_json::Map<String, Value>,
    key: &str,
) -> Result<Option<bool>, BidiError> {
    match map.get(key) {
        None => Ok(None),
        Some(Value::Bool(b)) => Ok(Some(*b)),
        Some(_) => Err(BidiError::invalid_argument(format!(
            "{key} must be a boolean"
        ))),
    }
}

// https://w3c.github.io/webdriver-bidi/#type-script-RemoteValue
// https://w3c.github.io/webdriver-bidi/#type-script-LocalValue
const BIDI_RUNTIME_JS_TEMPLATE: &str = r"
const __tbBidi = (() => {
  // https://w3c.github.io/webdriver-bidi/#serialize-as-a-remote-value — only intrinsics captured before page script.
  const I = host.__tbIntrinsics;
  const P = I.prototypes;
  const call = (fn, self, ...args) => I.apply(fn, self, args);
  const isA = (value, prototype) => call(I.isPrototypeOf, prototype, value);
  const list = () => I.setPrototypeOf([], null);
  const append = (array, value) => {
    I.defineProperty(array, array.length, {
      __proto__: null, value, writable: true, enumerable: true, configurable: true,
    });
  };
  const mapItems = (source, fn) => {
    const out = list();
    for (let i = 0; i < source.length; i++) append(out, fn(source[i]));
    return out;
  };
  const stringify = value => I.jsonStringify(value);
  // https://w3c.github.io/webdriver-bidi/#type-browsingContext-BrowsingContext
  const ownContextId = () =>
    __TB_CONTEXT_ID_PREFIX__ + host.__tb_tabId + (host.__tb_frameId === 0 ? '' : ':f' + host.__tb_frameId);

  if (!host.__tbBidiState) {
    host.__tbBidiState = {
      __proto__: null,
      nextHandle: 1,
      handles: { __proto__: null },
      attrNodes: new I.WeakMap(),
      attrById: { __proto__: null },
      attrTag: call(I.numberToString, call(I.mathRandom), 36),
      nextAttr: 1,
    };
  }
  const st = host.__tbBidiState;

  function allocHandle(value) {
    const id = 'h-' + (st.nextHandle++);
    st.handles[id] = value;
    return id;
  }

  // https://w3c.github.io/webdriver-bidi/#get-or-create-a-node-reference
  const SHARED_ID_SEPARATOR = '_n_';
  function sharedIdFor(node, contextId) {
    const remote = host.__tb_webdriver_node_reference(node);
    if (remote !== null) return contextId + SHARED_ID_SEPARATOR + remote;
    const existing = call(I.weakMapGet, st.attrNodes, node);
    if (existing) return existing;
    const id = contextId + SHARED_ID_SEPARATOR + 'a' + st.attrTag + '.' + (st.nextAttr++);
    call(I.weakMapSet, st.attrNodes, node, id);
    st.attrById[id] = node;
    return id;
  }

  // https://w3c.github.io/webdriver-bidi/#get-a-node
  function nodeForSharedId(sharedId, contextId) {
    if (typeof sharedId !== 'string') return null;
    const at = call(I.stringLastIndexOf, sharedId, SHARED_ID_SEPARATOR);
    if (at < 0) return null;
    if (typeof contextId === 'string' && call(I.stringSlice, sharedId, 0, at) !== contextId) return null;
    if (sharedId in st.attrById) return st.attrById[sharedId];
    const digits = call(I.stringSlice, sharedId, at + SHARED_ID_SEPARATOR.length);
    if (!call(I.regExpTest, /^[0-9]+$/, digits)) return null;
    return host.__tb_webdriver_node(I.Number(digits));
  }

  function serializeNodeProperties(node, depth, maxDomDepth, includeShadowTree, contextId, seen, internalIds) {
    const props = {
      __proto__: null,
      nodeType: node.nodeType,
      childNodeCount: node.childNodes ? node.childNodes.length : 0,
    };
    if (node.nodeType === 1) {
      props.localName = node.localName || call(I.stringToLowerCase, I.String(node.tagName || ''));
      props.namespaceURI = node.namespaceURI || 'http://www.w3.org/1999/xhtml';
      const attrs = { __proto__: null };
      if (node.attributes) {
        for (let i = 0; i < node.attributes.length; i++) {
          const a = node.attributes[i];
          attrs[a.name] = a.value;
        }
      }
      props.attributes = attrs;
      // https://dom.spec.whatwg.org/#concept-element-shadow-root
      const shadow = host.__tbShadowRootOf(node);
      props.shadowRoot = shadow
        ? serializeNode(shadow, depth, maxDomDepth, includeShadowTree, contextId, 'none', seen, internalIds)
        : null;
    } else if (node.nodeType === 2) {
      props.localName = node.localName || node.name || '';
      props.namespaceURI = node.namespaceURI || null;
      props.nodeValue = node.value !== undefined ? I.String(node.value) : (node.nodeValue || '');
    } else if (node.nodeType === 3 || node.nodeType === 4 || node.nodeType === 7 || node.nodeType === 8) {
      props.nodeValue = node.nodeValue || '';
    } else if (node.nodeType === 10) {
      props.name = node.name || '';
      props.publicId = node.publicId || '';
      props.systemId = node.systemId || '';
    } else if (node.nodeType === 11 && node.host) {
      props.mode = node.mode || 'open';
    }
    const isShadowRoot = node.nodeType === 11 && !!node.host;
    const hidesShadowChildren = isShadowRoot &&
      (includeShadowTree === 'none' || (includeShadowTree === 'open' && node.mode === 'closed'));
    if ((maxDomDepth === null || depth < maxDomDepth) && !hidesShadowChildren && node.childNodes) {
      props.children = mapItems(node.childNodes, child =>
        serializeNode(child, depth + 1, maxDomDepth, includeShadowTree, contextId, 'none', seen, internalIds));
    }
    return props;
  }

  // https://w3c.github.io/webdriver-bidi/#set-internal-ids-if-needed
  function knownValue(prev, internalIds) {
    if (!prev.internalId) prev.internalId = I.String(internalIds.next++);
    const dup = { __proto__: null, type: prev.type, internalId: prev.internalId };
    if (prev.sharedId) dup.sharedId = prev.sharedId;
    return dup;
  }

  function serializeNode(node, depth, maxDomDepth, includeShadowTree, contextId, ownership, seen, internalIds) {
    if (!seen) seen = new I.Map();
    if (!internalIds) internalIds = { __proto__: null, next: 1 };
    const prev = call(I.mapGet, seen, node);
    if (prev) {
      const dup = knownValue(prev, internalIds);
      if (ownership === 'root') dup.handle = prev.handle || allocHandle(node);
      return dup;
    }
    const out = remote('node');
    out.sharedId = sharedIdFor(node, contextId);
    if (ownership === 'root') out.handle = allocHandle(node);
    call(I.mapSet, seen, node, out);
    out.value = serializeNodeProperties(node, depth, maxDomDepth, includeShadowTree, contextId, seen, internalIds);
    return out;
  }

  function remote(type, handle) {
    const out = { __proto__: null, type };
    if (handle) out.handle = handle;
    return out;
  }

  function isSameRealmWindow(value) {
    try {
      return !!value && value.window === value && typeof value.document === 'object';
    } catch (_) {
      return false;
    }
  }

  // https://tc39.es/ecma262/#sec-isarray
  function isArray(value) {
    try { return I.isArray(value); } catch (_) { return false; }
  }

  // https://tc39.es/ecma262/#sec-isproxy
  function isProxy(value) {
    return host.__tbIsProxy(value);
  }

  // https://w3c.github.io/webdriver-bidi/#get-the-navigable
  function contextIdForFrame(frame, contextId) {
    const current = I.String(contextId);
    let end = 0;
    while (end < current.length && current[end] !== ':') end += 1;
    let tab = '';
    for (let index = 0; index < end; index += 1) tab += current[index];
    return frame === 0 ? tab : tab + ':f' + I.String(frame);
  }

  function serialize(value, maxDepth, maxDomDepth, contextId, ownership, seen, internalIds, includeShadowTree) {
    if (includeShadowTree === undefined) includeShadowTree = 'none';
    if (value === undefined) return remote('undefined');
    if (value === null) return remote('null');
    const t = typeof value;
    if (t === 'boolean') return { __proto__: null, type: 'boolean', value };
    if (t === 'string') return { __proto__: null, type: 'string', value };
    if (t === 'bigint') return { __proto__: null, type: 'bigint', value: call(I.bigIntToString, value) };
    if (t === 'number') {
      if (I.numberIsNaN(value)) return { __proto__: null, type: 'number', value: 'NaN' };
      if (I.objectIs(value, -0)) return { __proto__: null, type: 'number', value: '-0' };
      if (value === Infinity) return { __proto__: null, type: 'number', value: 'Infinity' };
      if (value === -Infinity) return { __proto__: null, type: 'number', value: '-Infinity' };
      return { __proto__: null, type: 'number', value };
    }
    if (t === 'symbol') {
      return remote('symbol', ownership === 'root' ? allocHandle(value) : undefined);
    }
    if (!seen) seen = new I.Map();
    if (!internalIds) internalIds = { __proto__: null, next: 1 };
    const prev = call(I.mapGet, seen, value);
    if (prev) {
      const dup = knownValue(prev, internalIds);
      if (ownership === 'root' && prev.handle) dup.handle = prev.handle;
      return dup;
    }
    const handle = ownership === 'root' ? allocHandle(value) : undefined;
    // https://w3c.github.io/webdriver-bidi/#serialize-as-a-remote-value
    const remoteTab = typeof host.__tbRemoteWindowTab === 'function' ? host.__tbRemoteWindowTab(value) : undefined;
    if (remoteTab !== undefined && remoteTab !== null) {
      const out = remote('window', handle);
      out.value = { __proto__: null, context: __TB_CONTEXT_ID_PREFIX__ + remoteTab };
      return out;
    }
    // https://w3c.github.io/webdriver-bidi/#serialize-as-a-remote-value — a worker's globalThis has no document, so it is not a WindowProxy.
    if (value === globalThis && typeof globalThis.document === 'object') {
      const out = remote('window', handle);
      out.value = { __proto__: null, context: contextId };
      return out;
    }
    // https://w3c.github.io/webdriver-bidi/#get-the-navigable
    const frame = typeof host.__tbWindowFrame === 'function' ? host.__tbWindowFrame(value) : undefined;
    if (frame !== undefined && frame !== null) {
      const out = remote('window', handle);
      out.value = { __proto__: null, context: contextIdForFrame(frame, contextId) };
      return out;
    }
    if (isSameRealmWindow(value)) {
      const out = remote('window', handle);
      out.value = { __proto__: null, context: contextId };
      return out;
    }
    // https://w3c.github.io/webdriver-bidi/#serialize-as-a-remote-value — IsArray throws for a revoked Proxy; Chrome and Firefox serialize it as a proxy.
    const arrayValue = isArray(value);
    // https://html.spec.whatwg.org/multipage/window-object.html#the-windowproxy-exotic-object — a WindowProxy is a JS Proxy here, so it is matched above.
    if (!arrayValue && isProxy(value)) return remote('proxy', handle);
    if (t === 'function') return remote('function', handle);
    if (typeof Node !== 'undefined' && value instanceof Node) {
      return serializeNode(value, 0, maxDomDepth, includeShadowTree, contextId, ownership, seen, internalIds);
    }
    const tag = call(I.objectToString, value);
    if (tag === '[object Generator]' || tag === '[object AsyncGenerator]') return remote('generator', handle);
    if (isA(value, P.RegExp)) {
      const out = remote('regexp', handle);
      out.value = { __proto__: null, pattern: call(I.regExpSource, value), flags: call(I.regExpFlags, value) };
      return out;
    }
    if (isA(value, P.Date)) {
      let iso;
      try { iso = call(I.dateToISOString, value); } catch (_) { iso = 'Invalid Date'; }
      const out = remote('date', handle);
      out.value = iso;
      return out;
    }
    if (isA(value, P.Error)) return remote('error', handle);
    if (isA(value, P.Promise)) return remote('promise', handle);
    if (isA(value, P.WeakMap)) return remote('weakmap', handle);
    if (isA(value, P.WeakSet)) return remote('weakset', handle);
    if (isA(value, P.ArrayBuffer)) return remote('arraybuffer', handle);
    if (I.isArrayBufferView(value)) return remote('typedarray', handle);
    const nextDepth = (maxDepth === null || maxDepth === undefined) ? null : maxDepth - 1;
    const expand = maxDepth === null || maxDepth === undefined || maxDepth > 0;
    const child = item => serialize(item, nextDepth, maxDomDepth, contextId, 'none', seen, internalIds, includeShadowTree);
    if (arrayValue) {
      const out = remote('array', handle);
      call(I.mapSet, seen, value, out);
      if (expand) out.value = mapItems(value, child);
      return out;
    }
    if (isA(value, P.Map)) {
      const out = remote('map', handle);
      call(I.mapSet, seen, value, out);
      if (expand) {
        const entries = list();
        const iterator = call(I.mapEntries, value);
        for (let step = call(I.mapIteratorNext, iterator); !step.done; step = call(I.mapIteratorNext, iterator)) {
          const k = step.value[0];
          const pair = list();
          append(pair, typeof k === 'string' ? k : child(k));
          append(pair, child(step.value[1]));
          append(entries, pair);
        }
        out.value = entries;
      }
      return out;
    }
    if (isA(value, P.Set)) {
      const out = remote('set', handle);
      call(I.mapSet, seen, value, out);
      if (expand) {
        const items = list();
        const iterator = call(I.setValues, value);
        for (let step = call(I.setIteratorNext, iterator); !step.done; step = call(I.setIteratorNext, iterator)) {
          append(items, child(step.value));
        }
        out.value = items;
      }
      return out;
    }
    if (typeof NodeList !== 'undefined' && value instanceof NodeList) {
      const out = remote('nodelist', handle);
      call(I.mapSet, seen, value, out);
      if (expand) out.value = mapItems(value, child);
      return out;
    }
    if (typeof HTMLCollection !== 'undefined' && value instanceof HTMLCollection) {
      const out = remote('htmlcollection', handle);
      call(I.mapSet, seen, value, out);
      if (expand) out.value = mapItems(value, child);
      return out;
    }
    const out = remote('object', handle);
    call(I.mapSet, seen, value, out);
    if (expand) {
      const entries = list();
      const keys = I.objectKeys(value);
      for (let i = 0; i < keys.length; i++) {
        const pair = list();
        append(pair, keys[i]);
        append(pair, child(value[keys[i]]));
        append(entries, pair);
      }
      out.value = entries;
    }
    return out;
  }

  // https://w3c.github.io/webdriver-bidi/#deserialize-local-value
  function deserialize(local, contextId, realmId) {
    if (local === null || typeof local !== 'object') {
      throw new Error('__tb_bidi_invalid:local value must be an object');
    }
    if (typeof local.sharedId === 'string') {
      const node = nodeForSharedId(local.sharedId, contextId);
      if (!node) throw new Error('__tb_bidi_no_such_node:unknown sharedId');
      return node;
    }
    if (typeof local.handle === 'string') {
      if (!(local.handle in st.handles)) throw new Error('__tb_bidi_no_such_handle:unknown handle');
      return st.handles[local.handle];
    }
    const item = value => deserialize(value, contextId, realmId);
    const key = value => typeof value === 'string' ? value : item(value);
    switch (local.type) {
      case 'undefined': return undefined;
      case 'null': return null;
      case 'boolean':
        if (typeof local.value !== 'boolean') throw new Error('__tb_bidi_invalid:boolean value');
        return local.value;
      case 'string':
        if (typeof local.value !== 'string') throw new Error('__tb_bidi_invalid:string value');
        return local.value;
      case 'number':
        if (typeof local.value === 'number') return local.value;
        if (local.value === 'NaN') return NaN;
        if (local.value === '-0') return -0;
        if (local.value === 'Infinity') return Infinity;
        if (local.value === '-Infinity') return -Infinity;
        throw new Error('__tb_bidi_invalid:number value');
      case 'bigint':
        if (typeof local.value !== 'string') throw new Error('__tb_bidi_invalid:bigint value');
        return I.BigInt(local.value);
      case 'date':
        if (typeof local.value !== 'string') throw new Error('__tb_bidi_invalid:date value');
        return new I.Date(local.value);
      case 'regexp':
        if (!local.value || typeof local.value.pattern !== 'string') throw new Error('__tb_bidi_invalid:regexp');
        return new I.RegExp(local.value.pattern, local.value.flags || '');
      case 'array': {
        if (!I.isArray(local.value)) throw new Error('__tb_bidi_invalid:array');
        const out = [];
        for (let i = 0; i < local.value.length; i++) append(out, item(local.value[i]));
        return out;
      }
      case 'set': {
        if (!I.isArray(local.value)) throw new Error('__tb_bidi_invalid:set');
        const s = new I.Set();
        for (let i = 0; i < local.value.length; i++) call(I.setAdd, s, item(local.value[i]));
        return s;
      }
      case 'map': {
        if (!I.isArray(local.value)) throw new Error('__tb_bidi_invalid:map');
        const m = new I.Map();
        for (let i = 0; i < local.value.length; i++) {
          const pair = local.value[i];
          if (!I.isArray(pair) || pair.length !== 2) throw new Error('__tb_bidi_invalid:map entry');
          call(I.mapSet, m, key(pair[0]), item(pair[1]));
        }
        return m;
      }
      case 'object': {
        if (!I.isArray(local.value)) throw new Error('__tb_bidi_invalid:object');
        const o = {};
        for (let i = 0; i < local.value.length; i++) {
          const pair = local.value[i];
          if (!I.isArray(pair) || pair.length !== 2) throw new Error('__tb_bidi_invalid:object entry');
          I.defineProperty(o, key(pair[0]), {
            __proto__: null, value: item(pair[1]), writable: true, enumerable: true, configurable: true,
          });
        }
        return o;
      }
      case 'channel': {
        const cfg = local.value || {};
        const channelName = cfg.channel;
        if (typeof channelName !== 'string') throw new Error('__tb_bidi_invalid:channel');
        const opts = cfg.serializationOptions || {};
        const maxObjDepth = opts.maxObjectDepth === undefined ? null : opts.maxObjectDepth;
        const maxDomDepth = opts.maxDomDepth === undefined ? 0 : opts.maxDomDepth;
        const own = cfg.ownership || 'none';
        const includeShadow = opts.includeShadowTree || 'none';
        return function(data) {
          const payload = stringify({
            __proto__: null,
            channel: channelName,
            data: serialize(data, maxObjDepth, maxDomDepth, contextId, own, undefined, undefined, includeShadow),
            realm: realmId,
            preloadSandbox: cfg.__tbPreloadSandbox,
          });
          if (typeof globalThis.__tbBidiChannelEmit === 'function') {
            globalThis.__tbBidiChannelEmit(payload);
          }
        };
      }
      default:
        throw new Error('__tb_bidi_invalid:unknown local value type ' + I.String(local.type));
    }
  }

  function exceptionDetails(err, contextId, ownership) {
    let text;
    try {
      text = err && typeof err === 'object' && err.message !== undefined
        ? (err.name ? I.String(err.name) + ': ' + I.String(err.message) : I.String(err.message))
        : I.String(err);
    } catch (_) {
      text = 'Uncaught';
    }
    let exception;
    try {
      exception = serialize(err, 1, 0, contextId, ownership || 'none');
    } catch (_) {
      exception = remote('error');
    }
    return {
      __proto__: null,
      columnNumber: 0,
      exception,
      lineNumber: 0,
      stackTrace: { __proto__: null, callFrames: list() },
      text,
    };
  }

  // https://tc39.es/ecma262/#sec-ispromise
  // https://tc39.es/ecma262/#await
  function awaitPromise(value, onFulfilled, onRejected) {
    if (value === null || (typeof value !== 'object' && typeof value !== 'function')) return false;
    try {
      call(I.promiseThen, value, onFulfilled, onRejected);
      return true;
    } catch (_) {
      return false;
    }
  }

  return { __proto__: null, st, serialize, deserialize, exceptionDetails, sharedIdFor, nodeForSharedId, stringify, mapItems, awaitPromise, ownContextId };
})();
";

const CONTEXT_ID_PREFIX_PLACEHOLDER: &str = "__TB_CONTEXT_ID_PREFIX__";

// https://w3c.github.io/webdriver-bidi/#type-browsingContext-BrowsingContext
pub(crate) fn runtime_js() -> &'static str {
    static JS: OnceLock<String> = OnceLock::new();
    JS.get_or_init(|| {
        BIDI_RUNTIME_JS_TEMPLATE.replace(
            CONTEXT_ID_PREFIX_PLACEHOLDER,
            &format!("'{}'", crate::session::TAB_HANDLE_PREFIX),
        )
    })
}
