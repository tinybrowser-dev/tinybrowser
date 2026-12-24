import {
  Array, ArrayBuffer, Date, Error, JSON, Map, Number, Object, Promise, RegExp, Set, String,
  TypeError, Uint8Array,
} from './primordials.js';

// https://developer.chrome.com/docs/extensions/reference/api
(function () {
  'use strict';
  if (host.__tbExtensionOrigin !== true) {
    return;
  }
  const userActivationActive = host.__tbUserActivationActive;
  // https://developer.chrome.com/docs/extensions/develop/concepts/content-scripts#understand-content-script-capabilities — a content script sees a smaller chrome.* surface than an extension page.
  const contentScript = host.__tbContentScript === true;

  const kNoSignature = (namespace, method) =>
    new TypeError(`Error in invocation of chrome.${namespace}.${method}(...): No matching signature.`);

  // https://chromium.googlesource.com/chromium/src/+/main/extensions/docs/events.md — every extension context reports its listeners so the browser routes runtime.connect and runtime.sendMessage only to a context that can receive them.
  const reportsListeners = host.__tbIsServiceWorker === true || contentScript !== true;
  function ChromeEvent(name) {
    this._listeners = [];
    this._name = name || null;
  }
  ChromeEvent.prototype.addListener = function (listener) {
    if (typeof listener !== 'function') {
      throw new TypeError('listener must be a function');
    }
    if (this._listeners.indexOf(listener) === -1) {
      this._listeners.push(listener);
      if (this._name !== null && reportsListeners) {
        call('runtime', 'listenerRegistered', [this._name, true]);
      }
    }
  };
  ChromeEvent.prototype.removeListener = function (listener) {
    const index = this._listeners.indexOf(listener);
    if (index !== -1) {
      this._listeners.splice(index, 1);
      if (this._name !== null && reportsListeners) {
        call('runtime', 'listenerRegistered', [this._name, false]);
      }
    }
  };
  ChromeEvent.prototype.hasListener = function (listener) {
    return this._listeners.indexOf(listener) !== -1;
  };
  ChromeEvent.prototype.hasListeners = function () {
    return this._listeners.length !== 0;
  };
  function dispatch(event, args) {
    const listeners = event._listeners.slice();
    for (const listener of listeners) {
      try {
        listener.apply(undefined, args);
      } catch (error) {
        setTimeout(() => { throw error; }, 0);
      }
    }
  }

  function withoutEvent(value) {
    const copy = Object.assign({}, value);
    delete copy.event;
    return copy;
  }

  let lastError = null;
  const pending = new Map();

  function call(namespace, method, args) {
    return JSON.parse(host.__tbExtensionCall(namespace, method, JSON.stringify(args)));
  }

  function finish(callback, promise, error, value) {
    if (callback === undefined) {
      if (error !== null) {
        return Promise.reject(new Error(error));
      }
      return Promise.resolve(value);
    }
    if (typeof callback !== 'function') {
      throw new TypeError('callback must be a function');
    }
    lastError = error === null ? null : { message: error };
    setTimeout(() => {
      try {
        callback(value);
      } finally {
        lastError = null;
      }
    }, 0);
    return undefined;
  }

  function deliver(promise, callback, result) {
    if (result.status === 'value') {
      return finish(callback, promise, null, result.value);
    }
    if (result.status === 'error') {
      return finish(callback, promise, result.message, undefined);
    }
    const id = result.id;
    const entry = { callback, resolve: null, reject: null };
    const promiseValue = new Promise((resolve, reject) => {
      entry.resolve = resolve;
      entry.reject = reject;
    });
    pending.set(id, entry);
    if (callback !== undefined && typeof callback !== 'function') {
      pending.delete(id);
      throw new TypeError('callback must be a function');
    }
    if (callback === undefined) {
      return promiseValue;
    }
    return undefined;
  }

  function invoke(namespace, method, args, callback) {
    return deliver(null, callback, call(namespace, method, args));
  }

  function fail(callback, message) {
    return finish(null, null, message, undefined);
  }

  function resolvePending(id, error, value) {
    const entry = pending.get(id);
    if (entry === undefined) {
      return;
    }
    pending.delete(id);
    if (entry.callback === undefined) {
      if (error !== null) {
        entry.reject(new Error(error));
      } else {
        entry.resolve(value);
      }
      return;
    }
    lastError = error === null ? null : { message: error };
    setTimeout(() => {
      try {
        entry.callback(value);
      } finally {
        lastError = null;
      }
    }, 0);
  }

  const runtime = {
    id: (typeof host.__tbExtensionId === 'string' && host.__tbExtensionId !== '')
      ? host.__tbExtensionId
      : location.host,
    get lastError() {
      return lastError === null ? undefined : lastError;
    },
    onInstalled: new ChromeEvent('runtime.onInstalled'),
    onStartup: new ChromeEvent('runtime.onStartup'),
    onConnect: new ChromeEvent('runtime.onConnect'),
    onMessage: new ChromeEvent('runtime.onMessage'),
    getManifest() {
      return call('runtime', 'getManifest', []).value;
    },
    getURL(path) {
      if (typeof path !== 'string') {
        throw kNoSignature('runtime', 'getURL');
      }
      return call('runtime', 'getURL', [path]).value;
    },
    getPlatformInfo(callback) {
      return invoke('runtime', 'getPlatformInfo', [], callback);
    },
    setUninstallURL(url, callback) {
      if (url !== null && url !== undefined && typeof url !== 'string') {
        throw kNoSignature('runtime', 'setUninstallURL');
      }
      return invoke('runtime', 'setUninstallURL', [url === undefined ? null : url], callback);
    },
    openOptionsPage(callback) {
      return invoke('runtime', 'openOptionsPage', [], callback);
    },
    reload() {
      call('runtime', 'reload', []);
    },
    sendMessage(...args) {
      let callback;
      if (typeof args[args.length - 1] === 'function') {
        callback = args.pop();
      }
      let extensionId;
      if (args.length >= 2 && typeof args[0] === 'string') {
        extensionId = args.shift();
      }
      const message = args.shift();
      if (message === undefined) {
        throw kNoSignature('runtime', 'sendMessage');
      }
      if (args.length > 0) {
        const options = args.shift();
        if (typeof options !== 'object' || options === null || Array.isArray(options)) {
          throw kNoSignature('runtime', 'sendMessage');
        }
      }
      if (args.length !== 0) {
        throw kNoSignature('runtime', 'sendMessage');
      }
      if (extensionId !== undefined && extensionId !== runtime.id) {
        return fail(callback, 'Could not establish connection. Receiving end does not exist.');
      }
      return invoke('runtime', 'sendMessage', [message], callback);
    },
    connect(...args) {
      let extensionId;
      if (args.length >= 2 && typeof args[0] === 'string') {
        extensionId = args.shift();
      }
      const info = args[0] === undefined || args[0] === null ? {} : args[0];
      if (typeof info !== 'object' || Array.isArray(info)) {
        throw kNoSignature('runtime', 'connect');
      }
      const name = info.name === undefined ? null : info.name;
      if (name !== null && typeof name !== 'string') {
        throw kNoSignature('runtime', 'connect');
      }
      if (args.length > 1) {
        throw kNoSignature('runtime', 'connect');
      }
      const port = new Port(0, name, undefined);
      if (extensionId !== undefined && extensionId !== runtime.id) {
        disconnectLater(port, 'Could not establish connection. Receiving end does not exist.');
        return port;
      }
      const result = call('runtime', 'connect', [name]);
      if (result.status === 'error') {
        disconnectLater(port, result.message);
        return port;
      }
      port._attach(result.value);
      return port;
    },
  };

  const ports = new Map();
  // https://developer.chrome.com/docs/extensions/reference/api/runtime#type-Port — onDisconnect is an event, so it fires after connect returns and the caller has added its listeners.
  function disconnectLater(port, error) {
    setTimeout(() => port._disconnect(error), 0);
  }
  function Port(endpoint, name, sender) {
    this.name = name;
    this.sender = sender;
    this.onMessage = new ChromeEvent();
    this.onDisconnect = new ChromeEvent();
    this._endpoint = endpoint;
    this._disconnected = false;
    if (endpoint !== 0) {
      ports.set(endpoint, this);
    }
  }
  Port.prototype._attach = function (endpoint) {
    this._endpoint = endpoint;
    if (!this._disconnected) {
      ports.set(endpoint, this);
    }
  };
  Port.prototype._disconnect = function (error) {
    if (this._disconnected) {
      return;
    }
    this._disconnected = true;
    ports.delete(this._endpoint);
    // https://developer.chrome.com/docs/extensions/reference/api/runtime#type-Port — lastError is set while the onDisconnect listeners run.
    const failed = error !== undefined && error !== null;
    if (failed) {
      lastError = { message: error };
    }
    dispatch(this.onDisconnect, [this]);
    if (failed) {
      setTimeout(() => { lastError = null; }, 0);
    }
  };
  Port.prototype.postMessage = function (message) {
    if (this._disconnected) {
      return;
    }
    call('runtime', 'postPortMessage', [this._endpoint, message]);
  };
  Port.prototype.disconnect = function () {
    if (this._disconnected) {
      return;
    }
    this._disconnected = true;
    ports.delete(this._endpoint);
    call('runtime', 'disconnectPort', [this._endpoint]);
  };

  function storageArea(area, readOnly) {
    const object = {
      onChanged: new ChromeEvent(),
      get(keys, callback) {
        if (callback !== undefined && typeof callback !== 'function') {
          throw new TypeError('callback must be a function');
        }
        if (keys !== undefined && keys !== null && typeof keys !== 'string' &&
            typeof keys !== 'object') {
          throw kNoSignature('storage', 'get');
        }
        return invoke('storage', 'get', [area, keys === undefined ? null : keys], callback);
      },
      set(items, callback) {
        if (typeof items !== 'object' || items === null || Array.isArray(items)) {
          throw kNoSignature('storage', 'set');
        }
        if (readOnly) {
          return fail(callback, 'This is not allowed for the managed storage area.');
        }
        return invoke('storage', 'set', [area, items], callback);
      },
      remove(keys, callback) {
        if (typeof keys !== 'string' && !Array.isArray(keys)) {
          throw kNoSignature('storage', 'remove');
        }
        if (readOnly) {
          return fail(callback, 'This is not allowed for the managed storage area.');
        }
        return invoke('storage', 'remove', [area, keys], callback);
      },
      clear(callback) {
        if (readOnly) {
          return fail(callback, 'This is not allowed for the managed storage area.');
        }
        return invoke('storage', 'clear', [area], callback);
      },
      getBytesInUse(keys, callback) {
        if (callback === undefined && typeof keys === 'function') {
          callback = keys;
          keys = null;
        }
        return invoke('storage', 'getBytesInUse', [area, keys === undefined ? null : keys], callback);
      },
      getKeys(callback) {
        return invoke('storage', 'getKeys', [area], callback);
      },
      // https://developer.chrome.com/docs/extensions/reference/api/storage/StorageArea#method-StorageArea-setAccessLevel
      setAccessLevel(accessOptions, callback) {
        if (typeof accessOptions !== 'object' || accessOptions === null ||
            Array.isArray(accessOptions)) {
          throw kNoSignature('storage', 'setAccessLevel');
        }
        const accessLevel = accessOptions.accessLevel;
        if (accessLevel !== 'TRUSTED_CONTEXTS' &&
            accessLevel !== 'TRUSTED_AND_UNTRUSTED_CONTEXTS') {
          throw kNoSignature('storage', 'setAccessLevel');
        }
        return invoke('storage', 'setAccessLevel', [area, accessLevel], callback);
      },
    };
    return object;
  }

  // https://developer.chrome.com/docs/extensions/reference/api/storage
  const local = storageArea('local', false);
  Object.defineProperty(local, 'QUOTA_BYTES', { value: 10485760 });
  const session = storageArea('session', false);
  Object.defineProperty(session, 'QUOTA_BYTES', { value: 10485760 });
  const sync = storageArea('sync', false);
  Object.defineProperties(sync, {
    QUOTA_BYTES: { value: 102400 },
    QUOTA_BYTES_PER_ITEM: { value: 8192 },
    MAX_ITEMS: { value: 512 },
    MAX_WRITE_OPERATIONS_PER_HOUR: { value: 1800 },
    MAX_WRITE_OPERATIONS_PER_MINUTE: { value: 120 },
  });
  const managed = storageArea('managed', true);
  const storage = {
    local,
    session,
    sync,
    managed,
    onChanged: new ChromeEvent('storage.onChanged'),
  };

  // https://developer.chrome.com/docs/extensions/reference/api/i18n
  const i18n = {
    getMessage(name, substitutions) {
      if (typeof name !== 'string') {
        throw kNoSignature('i18n', 'getMessage');
      }
      return call('i18n', 'getMessage', [name, substitutions === undefined ? null : substitutions]).value;
    },
    getUILanguage() {
      return call('i18n', 'getUILanguage', []).value;
    },
    getAcceptLanguages(callback) {
      return invoke('i18n', 'getAcceptLanguages', [], callback);
    },
    detectLanguage(text, callback) {
      if (typeof text !== 'string') {
        throw kNoSignature('i18n', 'detectLanguage');
      }
      return invoke('i18n', 'detectLanguage', [text], callback);
    },
  };

  // https://developer.chrome.com/docs/extensions/reference/api/alarms
  const alarms = {
    onAlarm: new ChromeEvent('alarms.onAlarm'),
    create(...args) {
      let name = '';
      let info;
      if (typeof args[0] === 'string') {
        name = args[0];
        info = args[1];
      } else {
        info = args[0];
      }
      if (typeof info !== 'object' || info === null || Array.isArray(info)) {
        throw kNoSignature('alarms', 'create');
      }
      call('alarms', 'create', [name, info]);
    },
    get(name, callback) {
      if (typeof name === 'function') {
        callback = name;
        name = '';
      }
      if (typeof name !== 'string') {
        throw kNoSignature('alarms', 'get');
      }
      return invoke('alarms', 'get', [name], callback);
    },
    getAll(callback) {
      return invoke('alarms', 'getAll', [], callback);
    },
    clear(name, callback) {
      if (typeof name === 'function') {
        callback = name;
        name = '';
      }
      if (typeof name !== 'string') {
        throw kNoSignature('alarms', 'clear');
      }
      return invoke('alarms', 'clear', [name], callback);
    },
    clearAll(callback) {
      return invoke('alarms', 'clearAll', [], callback);
    },
  };

  // https://developer.chrome.com/docs/extensions/reference/api/permissions
  const permissions = {
    onAdded: new ChromeEvent('permissions.onAdded'),
    onRemoved: new ChromeEvent('permissions.onRemoved'),
    contains(requested, callback) {
      if (typeof requested !== 'object' || requested === null) {
        throw kNoSignature('permissions', 'contains');
      }
      return invoke('permissions', 'contains', [requested], callback);
    },
    getAll(callback) {
      return invoke('permissions', 'getAll', [], callback);
    },
    request(requested, callback) {
      if (typeof requested !== 'object' || requested === null) {
        throw kNoSignature('permissions', 'request');
      }
      const active = typeof userActivationActive === 'function' && userActivationActive() === true;
      return invoke('permissions', 'request', [requested, active], callback);
    },
    remove(requested, callback) {
      if (typeof requested !== 'object' || requested === null) {
        throw kNoSignature('permissions', 'remove');
      }
      return invoke('permissions', 'remove', [requested], callback);
    },
  };

  // https://developer.chrome.com/docs/extensions/reference/api/tabs
  function actionDetails(value, method) {
    if (value === undefined || value === null) {
      return {};
    }
    if (typeof value !== 'object' || Array.isArray(value)) {
      throw kNoSignature('action', method);
    }
    return value;
  }

  function actionTab(details) {
    if (details.tabId === undefined || details.tabId === null) {
      return null;
    }
    if (typeof details.tabId !== 'number') {
      throw kNoSignature('action', 'tabId');
    }
    return details.tabId;
  }

  const tabs = {
    TAB_ID_NONE: -1,
    onCreated: new ChromeEvent('tabs.onCreated'),
    onUpdated: new ChromeEvent('tabs.onUpdated'),
    onRemoved: new ChromeEvent('tabs.onRemoved'),
    onActivated: new ChromeEvent('tabs.onActivated'),
    onReplaced: new ChromeEvent('tabs.onReplaced'),
    onAttached: new ChromeEvent('tabs.onAttached'),
    onDetached: new ChromeEvent('tabs.onDetached'),
    get(tabId, callback) {
      if (typeof tabId !== 'number') {
        throw kNoSignature('tabs', 'get');
      }
      return invoke('tabs', 'get', [tabId], callback);
    },
    getCurrent(callback) {
      if (callback === undefined) {
        return invoke('tabs', 'getCurrent', [])
            .then(value => value === null ? undefined : value);
      }
      if (typeof callback !== 'function') {
        throw new TypeError('callback must be a function');
      }
      return invoke('tabs', 'getCurrent', [],
                    value => callback(value === null ? undefined : value));
    },
    query(queryInfo, callback) {
      if (typeof queryInfo === 'function') {
        callback = queryInfo;
        queryInfo = {};
      }
      if (queryInfo === undefined || queryInfo === null) {
        queryInfo = {};
      }
      if (typeof queryInfo !== 'object' || Array.isArray(queryInfo)) {
        throw kNoSignature('tabs', 'query');
      }
      return invoke('tabs', 'query', [queryInfo], callback);
    },
    create(createProperties, callback) {
      if (typeof createProperties === 'function') {
        callback = createProperties;
        createProperties = {};
      }
      if (createProperties === undefined || createProperties === null) {
        createProperties = {};
      }
      if (typeof createProperties !== 'object' || Array.isArray(createProperties)) {
        throw kNoSignature('tabs', 'create');
      }
      return invoke('tabs', 'create', [createProperties], callback);
    },
    update(...args) {
      let callback;
      if (typeof args[args.length - 1] === 'function') {
        callback = args.pop();
      }
      let tabId = null;
      let updateProperties = args[0];
      if (typeof args[0] === 'number') {
        tabId = args.shift();
        updateProperties = args[0];
      }
      if (updateProperties === undefined || updateProperties === null) {
        updateProperties = {};
      }
      if (typeof updateProperties !== 'object' || Array.isArray(updateProperties)) {
        throw kNoSignature('tabs', 'update');
      }
      return invoke('tabs', 'update', [tabId, updateProperties], callback);
    },
    remove(tabIds, callback) {
      const ids = typeof tabIds === 'number' ? [tabIds] : tabIds;
      if (!Array.isArray(ids) || ids.some(id => typeof id !== 'number')) {
        throw kNoSignature('tabs', 'remove');
      }
      return invoke('tabs', 'remove', [ids], callback);
    },
    reload(...args) {
      let callback;
      if (typeof args[args.length - 1] === 'function') {
        callback = args.pop();
      }
      let tabId = null;
      let reloadProperties = {};
      if (typeof args[0] === 'number') {
        tabId = args[0];
        reloadProperties = args[1] === undefined || args[1] === null ? {} : args[1];
      } else {
        reloadProperties = args[0] === undefined || args[0] === null ? {} : args[0];
      }
      if (typeof reloadProperties !== 'object' || Array.isArray(reloadProperties)) {
        throw kNoSignature('tabs', 'reload');
      }
      return invoke('tabs', 'reload', [tabId, reloadProperties.bypassCache === true], callback);
    },
    sendMessage(tabId, message, options, callback) {
      if (typeof options === 'function') {
        callback = options;
        options = undefined;
      }
      if (typeof tabId !== 'number') {
        throw kNoSignature('tabs', 'sendMessage');
      }
      if (message === undefined) {
        throw kNoSignature('tabs', 'sendMessage');
      }
      if (options !== undefined && options !== null &&
          (typeof options !== 'object' || Array.isArray(options))) {
        throw kNoSignature('tabs', 'sendMessage');
      }
      return invoke('tabs', 'sendMessage', [tabId, message, options === undefined ? null : options], callback);
    },
    connect(tabId, connectInfo) {
      if (typeof tabId !== 'number') {
        throw kNoSignature('tabs', 'connect');
      }
      const info = connectInfo === undefined || connectInfo === null ? {} : connectInfo;
      if (typeof info !== 'object' || Array.isArray(info)) {
        throw kNoSignature('tabs', 'connect');
      }
      const name = info.name === undefined ? null : info.name;
      const frameId = info.frameId === undefined ? null : info.frameId;
      const documentId = info.documentId === undefined ? null : info.documentId;
      const port = new Port(0, name, undefined);
      const result = call('tabs', 'connect', [tabId, name, frameId, documentId]);
      if (result.status === 'error') {
        disconnectLater(port, result.message);
        return port;
      }
      port._attach(result.value);
      return port;
    },
    group(options, callback) {
      if (typeof options !== 'object' || options === null || Array.isArray(options)) {
        throw kNoSignature('tabs', 'group');
      }
      return invoke('tabs', 'group', [options], callback);
    },
    ungroup(tabIds, callback) {
      if (typeof tabIds !== 'number' && !Array.isArray(tabIds)) {
        throw kNoSignature('tabs', 'ungroup');
      }
      return invoke('tabs', 'ungroup', [tabIds], callback);
    },
    move(tabIds, moveProperties, callback) {
      if (typeof tabIds !== 'number' && !Array.isArray(tabIds)) {
        throw kNoSignature('tabs', 'move');
      }
      if (typeof moveProperties !== 'object' || moveProperties === null ||
          Array.isArray(moveProperties) || !Number.isInteger(moveProperties.index)) {
        throw kNoSignature('tabs', 'move');
      }
      // https://developer.chrome.com/docs/extensions/reference/api/tabs#method-move — the IDL bounds index at -1, so a smaller index is rejected before the call.
      if (moveProperties.index < -1) {
        throw new TypeError(
            'Error in invocation of tabs.move([integer|array] tabIds, object moveProperties, ' +
            "optional function callback): Error at parameter 'moveProperties': Error at property " +
            "'index': Value must be at least -1.");
      }
      return invoke('tabs', 'move', [tabIds, moveProperties], callback);
    },
    getZoom(tabId, callback) {
      if (typeof tabId === 'function') {
        callback = tabId;
        tabId = null;
      }
      if (tabId !== undefined && tabId !== null && typeof tabId !== 'number') {
        throw kNoSignature('tabs', 'getZoom');
      }
      return invoke('tabs', 'getZoom', [tabId === undefined ? null : tabId], callback);
    },
    captureVisibleTab(...args) {
      let callback;
      if (typeof args[args.length - 1] === 'function') {
        callback = args.pop();
      }
      let windowId = null;
      if (typeof args[0] === 'number') {
        windowId = args.shift();
      }
      let options = args[0];
      let format = 'png';
      let quality = null;
      if (typeof options === 'string') {
        format = options;
      } else if (options !== undefined && options !== null) {
        if (typeof options !== 'object' || Array.isArray(options)) {
          throw kNoSignature('tabs', 'captureVisibleTab');
        }
        if (options.format !== undefined) {
          format = options.format;
        }
        if (options.quality !== undefined) {
          quality = options.quality;
        }
      }
      if (format !== 'png' && format !== 'jpeg') {
        throw kNoSignature('tabs', 'captureVisibleTab');
      }
      return invoke('tabs', 'captureVisibleTab', [windowId, format, quality], callback);
    },
  };

  // https://developer.chrome.com/docs/extensions/reference/api/windows — the embedder owns one window per user context, and WINDOW_ID_CURRENT is resolved by the browser.
  const windows = {
    WINDOW_ID_NONE: -1,
    WINDOW_ID_CURRENT: -2,
    onFocusChanged: new ChromeEvent('windows.onFocusChanged'),
    onRemoved: new ChromeEvent('windows.onRemoved'),
    get(windowId, getInfo, callback) {
      if (typeof getInfo === 'function') {
        callback = getInfo;
        getInfo = undefined;
      }
      if (typeof windowId !== 'number') {
        throw kNoSignature('windows', 'get');
      }
      const info = windowGetInfo(getInfo, 'get');
      return invoke('windows', 'get', [windowId, info], callback);
    },
    getCurrent(getInfo, callback) {
      if (typeof getInfo === 'function') {
        callback = getInfo;
        getInfo = undefined;
      }
      return invoke('windows', 'getCurrent', [windowGetInfo(getInfo, 'getCurrent')], callback);
    },
    getLastFocused(getInfo, callback) {
      if (typeof getInfo === 'function') {
        callback = getInfo;
        getInfo = undefined;
      }
      return invoke('windows', 'getLastFocused', [windowGetInfo(getInfo, 'getLastFocused')], callback);
    },
    getAll(getInfo, callback) {
      if (typeof getInfo === 'function') {
        callback = getInfo;
        getInfo = undefined;
      }
      const info = windowGetInfo(getInfo, 'getAll');
      if (info.windowTypes !== undefined) {
        if (!Array.isArray(info.windowTypes) ||
            info.windowTypes.some(type => typeof type !== 'string')) {
          throw kNoSignature('windows', 'getAll');
        }
      }
      return invoke('windows', 'getAll', [info], callback);
    },
    create(createData, callback) {
      if (typeof createData === 'function') {
        callback = createData;
        createData = undefined;
      }
      if (createData !== undefined && createData !== null &&
          (typeof createData !== 'object' || Array.isArray(createData))) {
        throw kNoSignature('windows', 'create');
      }
      return invoke('windows', 'create', [createData === undefined ? null : createData], callback);
    },
    update(windowId, updateInfo, callback) {
      if (typeof windowId !== 'number') {
        throw kNoSignature('windows', 'update');
      }
      if (updateInfo === undefined || updateInfo === null ||
          typeof updateInfo !== 'object' || Array.isArray(updateInfo)) {
        throw kNoSignature('windows', 'update');
      }
      return invoke('windows', 'update', [windowId, updateInfo], callback);
    },
    remove(windowId, callback) {
      if (typeof windowId !== 'number') {
        throw kNoSignature('windows', 'remove');
      }
      return invoke('windows', 'remove', [windowId], callback);
    },
  };

  function windowGetInfo(value, method) {
    if (value === undefined || value === null) {
      return {};
    }
    if (typeof value !== 'object' || Array.isArray(value)) {
      throw kNoSignature('windows', method);
    }
    return value;
  }

  // https://developer.chrome.com/docs/extensions/reference/api/commands
  const commands = {
    onCommand: new ChromeEvent('commands.onCommand'),
    getAll(callback) {
      return invoke('commands', 'getAll', [], callback);
    },
  };

  // https://developer.chrome.com/docs/extensions/reference/api/action
  const action = {
    onClicked: new ChromeEvent('action.onClicked'),
    setBadgeText(details, callback) {
      const value = actionDetails(details, 'setBadgeText');
      if (value.text !== undefined && typeof value.text !== 'string') {
        throw kNoSignature('action', 'setBadgeText');
      }
      return invoke('action', 'setBadgeText', [actionTab(value), value.text === undefined ? null : value.text], callback);
    },
    getBadgeText(details, callback) {
      if (typeof details === 'function') {
        callback = details;
        details = {};
      }
      return invoke('action', 'getBadgeText', [actionTab(actionDetails(details, 'getBadgeText'))], callback);
    },
    setBadgeBackgroundColor(details, callback) {
      const value = actionDetails(details, 'setBadgeBackgroundColor');
      if (value.color === undefined) {
        throw kNoSignature('action', 'setBadgeBackgroundColor');
      }
      return invoke('action', 'setBadgeBackgroundColor', [actionTab(value), value.color], callback);
    },
    getBadgeBackgroundColor(details, callback) {
      if (typeof details === 'function') {
        callback = details;
        details = {};
      }
      return invoke('action', 'getBadgeBackgroundColor', [actionTab(actionDetails(details, 'getBadgeBackgroundColor'))], callback);
    },
    setBadgeTextColor(details, callback) {
      const value = actionDetails(details, 'setBadgeTextColor');
      if (value.color === undefined) {
        throw kNoSignature('action', 'setBadgeTextColor');
      }
      return invoke('action', 'setBadgeTextColor', [actionTab(value), value.color], callback);
    },
    getBadgeTextColor(details, callback) {
      if (typeof details === 'function') {
        callback = details;
        details = {};
      }
      return invoke('action', 'getBadgeTextColor', [actionTab(actionDetails(details, 'getBadgeTextColor'))], callback);
    },
    setIcon(details, callback) {
      const value = actionDetails(details, 'setIcon');
      return invoke('action', 'setIcon', [actionTab(value), {
        path: value.path === undefined ? null : value.path,
        imageData: value.imageData === undefined ? null : value.imageData,
      }], callback);
    },
    setTitle(details, callback) {
      const value = actionDetails(details, 'setTitle');
      if (typeof value.title !== 'string') {
        throw kNoSignature('action', 'setTitle');
      }
      return invoke('action', 'setTitle', [actionTab(value), value.title], callback);
    },
    getTitle(details, callback) {
      if (typeof details === 'function') {
        callback = details;
        details = {};
      }
      return invoke('action', 'getTitle', [actionTab(actionDetails(details, 'getTitle'))], callback);
    },
    setPopup(details, callback) {
      const value = actionDetails(details, 'setPopup');
      if (typeof value.popup !== 'string') {
        throw kNoSignature('action', 'setPopup');
      }
      return invoke('action', 'setPopup', [actionTab(value), value.popup], callback);
    },
    getPopup(details, callback) {
      if (typeof details === 'function') {
        callback = details;
        details = {};
      }
      return invoke('action', 'getPopup', [actionTab(actionDetails(details, 'getPopup'))], callback);
    },
    enable(tabId, callback) {
      if (typeof tabId === 'function') {
        callback = tabId;
        tabId = null;
      }
      if (tabId !== undefined && tabId !== null && typeof tabId !== 'number') {
        throw kNoSignature('action', 'enable');
      }
      return invoke('action', 'enable', [tabId === undefined ? null : tabId], callback);
    },
    disable(tabId, callback) {
      if (typeof tabId === 'function') {
        callback = tabId;
        tabId = null;
      }
      if (tabId !== undefined && tabId !== null && typeof tabId !== 'number') {
        throw kNoSignature('action', 'disable');
      }
      return invoke('action', 'disable', [tabId === undefined ? null : tabId], callback);
    },
    isEnabled(tabId, callback) {
      if (typeof tabId === 'function') {
        callback = tabId;
        tabId = null;
      }
      if (tabId !== undefined && tabId !== null && typeof tabId !== 'number') {
        throw kNoSignature('action', 'isEnabled');
      }
      return invoke('action', 'isEnabled', [tabId === undefined ? null : tabId], callback);
    },
    getUserSettings(callback) {
      return invoke('action', 'getUserSettings', [], callback);
    },
    openPopup(options, callback) {
      if (typeof options === 'function') {
        callback = options;
        options = {};
      }
      if (options !== undefined && options !== null &&
          (typeof options !== 'object' || Array.isArray(options))) {
        throw kNoSignature('action', 'openPopup');
      }
      const windowId = options !== undefined && options !== null && typeof options.windowId === 'number'
        ? options.windowId
        : null;
      return invoke('action', 'openPopup', [windowId], callback);
    },
  };

  // https://developer.chrome.com/docs/extensions/reference/api/debugger
  const debuggerApi = {
    onEvent: new ChromeEvent('debugger.onEvent'),
    onDetach: new ChromeEvent('debugger.onDetach'),
    attach(target, requiredVersion, callback) {
      if (typeof requiredVersion === 'function') {
        callback = requiredVersion;
        requiredVersion = '1.3';
      }
      if (typeof target !== 'object' || target === null || Array.isArray(target)) {
        throw kNoSignature('debugger', 'attach');
      }
      if (typeof requiredVersion !== 'string') {
        throw kNoSignature('debugger', 'attach');
      }
      return invoke('debugger', 'attach', [target, requiredVersion], callback);
    },
    detach(target, callback) {
      if (typeof target !== 'object' || target === null || Array.isArray(target)) {
        throw kNoSignature('debugger', 'detach');
      }
      return invoke('debugger', 'detach', [target], callback);
    },
    sendCommand(target, method, commandParams, callback) {
      if (typeof commandParams === 'function') {
        callback = commandParams;
        commandParams = undefined;
      }
      if (typeof target !== 'object' || target === null || Array.isArray(target)) {
        throw kNoSignature('debugger', 'sendCommand');
      }
      if (typeof method !== 'string') {
        throw kNoSignature('debugger', 'sendCommand');
      }
      if (commandParams !== undefined && commandParams !== null &&
          (typeof commandParams !== 'object' || Array.isArray(commandParams))) {
        throw kNoSignature('debugger', 'sendCommand');
      }
      return invoke(
          'debugger', 'sendCommand',
          [target, method, commandParams === undefined ? null : commandParams], callback);
    },
    getTargets(callback) {
      return invoke('debugger', 'getTargets', [], callback);
    },
  };

  // https://developer.chrome.com/docs/extensions/reference/api/webNavigation
  const webNavigation = {
    onBeforeNavigate: new ChromeEvent('webNavigation.onBeforeNavigate'),
    onCommitted: new ChromeEvent('webNavigation.onCommitted'),
    onDOMContentLoaded: new ChromeEvent('webNavigation.onDOMContentLoaded'),
    onCompleted: new ChromeEvent('webNavigation.onCompleted'),
    onErrorOccurred: new ChromeEvent('webNavigation.onErrorOccurred'),
    onHistoryStateUpdated: new ChromeEvent('webNavigation.onHistoryStateUpdated'),
    onReferenceFragmentUpdated: new ChromeEvent('webNavigation.onReferenceFragmentUpdated'),
    onCreatedNavigationTarget: new ChromeEvent('webNavigation.onCreatedNavigationTarget'),
    getFrame(details, callback) {
      if (typeof details !== 'object' || details === null || Array.isArray(details)) {
        throw kNoSignature('webNavigation', 'getFrame');
      }
      return invoke('webNavigation', 'getFrame', [details], callback);
    },
    getAllFrames(details, callback) {
      if (typeof details !== 'object' || details === null || Array.isArray(details)) {
        throw kNoSignature('webNavigation', 'getAllFrames');
      }
      return invoke('webNavigation', 'getAllFrames', [details], callback);
    },
  };

  // https://developer.chrome.com/docs/extensions/reference/api/cookies
  const cookies = {
    onChanged: new ChromeEvent('cookies.onChanged'),
    get(details, callback) {
      if (typeof details !== 'object' || details === null || Array.isArray(details)) {
        throw kNoSignature('cookies', 'get');
      }
      return invoke('cookies', 'get', [details], callback);
    },
    getAll(details, callback) {
      if (typeof details === 'function') {
        callback = details;
        details = undefined;
      }
      if (details !== undefined && details !== null &&
          (typeof details !== 'object' || Array.isArray(details))) {
        throw kNoSignature('cookies', 'getAll');
      }
      return invoke('cookies', 'getAll', [details === undefined ? null : details], callback);
    },
    set(details, callback) {
      if (typeof details !== 'object' || details === null || Array.isArray(details)) {
        throw kNoSignature('cookies', 'set');
      }
      return invoke('cookies', 'set', [details], callback);
    },
    remove(details, callback) {
      if (typeof details !== 'object' || details === null || Array.isArray(details)) {
        throw kNoSignature('cookies', 'remove');
      }
      return invoke('cookies', 'remove', [details], callback);
    },
    getAllCookieStores(callback) {
      return invoke('cookies', 'getAllCookieStores', [], callback);
    },
  };

  // https://developer.chrome.com/docs/extensions/reference/api/tabGroups
  const tabGroups = {
    TAB_GROUP_ID_NONE: -1,
    onCreated: new ChromeEvent('tabGroups.onCreated'),
    onUpdated: new ChromeEvent('tabGroups.onUpdated'),
    onMoved: new ChromeEvent('tabGroups.onMoved'),
    onRemoved: new ChromeEvent('tabGroups.onRemoved'),
    get(groupId, callback) {
      if (typeof groupId !== 'number') {
        throw kNoSignature('tabGroups', 'get');
      }
      return invoke('tabGroups', 'get', [groupId], callback);
    },
    query(queryInfo, callback) {
      if (typeof queryInfo === 'function') {
        callback = queryInfo;
        queryInfo = undefined;
      }
      if (queryInfo !== undefined && queryInfo !== null &&
          (typeof queryInfo !== 'object' || Array.isArray(queryInfo))) {
        throw kNoSignature('tabGroups', 'query');
      }
      return invoke('tabGroups', 'query',
          [queryInfo === undefined ? null : queryInfo], callback);
    },
    update(groupId, updateProperties, callback) {
      if (typeof groupId !== 'number' ||
          typeof updateProperties !== 'object' || updateProperties === null ||
          Array.isArray(updateProperties)) {
        throw kNoSignature('tabGroups', 'update');
      }
      return invoke('tabGroups', 'update', [groupId, updateProperties], callback);
    },
    move(groupId, moveProperties, callback) {
      if (typeof groupId !== 'number' ||
          typeof moveProperties !== 'object' || moveProperties === null ||
          Array.isArray(moveProperties)) {
        throw kNoSignature('tabGroups', 'move');
      }
      return invoke('tabGroups', 'move', [groupId, moveProperties], callback);
    },
  };

  // https://developer.chrome.com/docs/extensions/reference/api/notifications
  const notifications = {
    onClicked: new ChromeEvent('notifications.onClicked'),
    create(...args) {
      let notificationId = null;
      let options;
      let callback;
      if (typeof args[0] === 'string') {
        notificationId = args[0];
        options = args[1];
        if (typeof args[2] === 'function') callback = args[2];
      } else {
        options = args[0];
        if (typeof args[1] === 'function') callback = args[1];
      }
      if (typeof options !== 'object' || options === null || Array.isArray(options)) {
        throw kNoSignature('notifications', 'create');
      }
      return invoke('notifications', 'create', [notificationId, options], callback);
    },
    clear(notificationId, callback) {
      if (typeof notificationId !== 'string') {
        throw kNoSignature('notifications', 'clear');
      }
      return invoke('notifications', 'clear', [notificationId], callback);
    },
    getPermissionLevel(callback) {
      return invoke('notifications', 'getPermissionLevel', [], callback);
    },
  };

  // https://developer.chrome.com/docs/extensions/reference/api/extension
  const extensionNamespace = {
    isAllowedFileSchemeAccess(callback) {
      return invoke('extension', 'isAllowedFileSchemeAccess', [], callback);
    },
    isAllowedIncognitoAccess(callback) {
      return invoke('extension', 'isAllowedIncognitoAccess', [], callback);
    },
  };

  const manifest = call('runtime', 'getManifest', []);
  const declaredPermissions =
      manifest.status === 'value' && Array.isArray(manifest.value.permissions)
        ? manifest.value.permissions
        : [];
  const declares = name => declaredPermissions.indexOf(name) !== -1;

  const chrome = contentScript
    ? { runtime, storage, i18n }
    : { runtime, storage, i18n, alarms, permissions, tabs, windows, commands };

  if (!contentScript) {
    chrome.extension = extensionNamespace;
    if (declares('debugger')) chrome.debugger = debuggerApi;
    if (declares('notifications')) chrome.notifications = notifications;
    if (declares('webNavigation')) chrome.webNavigation = webNavigation;
    if (declares('cookies')) chrome.cookies = cookies;
    if (declares('tabGroups')) chrome.tabGroups = tabGroups;
  }

  if (contentScript) {
    for (const name of [
      'setUninstallURL', 'openOptionsPage', 'reload', 'getPlatformInfo',
      'onInstalled', 'onStartup',
    ]) {
      delete runtime[name];
    }
  }

  // https://developer.chrome.com/docs/extensions/reference/api/declarativeNetRequest
  function dnrObject(value) {
    return typeof value === 'object' && value !== null && !Array.isArray(value);
  }

  const declarativeNetRequest = {
    MAX_NUMBER_OF_DYNAMIC_RULES: 30000,
    MAX_NUMBER_OF_UNSAFE_DYNAMIC_RULES: 5000,
    MAX_NUMBER_OF_SESSION_RULES: 5000,
    MAX_NUMBER_OF_UNSAFE_SESSION_RULES: 5000,
    MAX_NUMBER_OF_REGEX_RULES: 1000,
    GUARANTEED_MINIMUM_STATIC_RULES: 30000,
    MAX_NUMBER_OF_STATIC_RULESETS: 100,
    MAX_NUMBER_OF_ENABLED_STATIC_RULESETS: 50,
    updateDynamicRules(options, callback) {
      if (!dnrObject(options)) {
        throw kNoSignature('declarativeNetRequest', 'updateDynamicRules');
      }
      return invoke('declarativeNetRequest', 'updateDynamicRules', [options], callback);
    },
    getDynamicRules(filter, callback) {
      if (typeof filter === 'function') {
        callback = filter;
        filter = undefined;
      }
      if (filter !== undefined && !dnrObject(filter)) {
        throw kNoSignature('declarativeNetRequest', 'getDynamicRules');
      }
      return invoke('declarativeNetRequest', 'getDynamicRules', [filter === undefined ? null : filter], callback);
    },
    updateSessionRules(options, callback) {
      if (!dnrObject(options)) {
        throw kNoSignature('declarativeNetRequest', 'updateSessionRules');
      }
      return invoke('declarativeNetRequest', 'updateSessionRules', [options], callback);
    },
    getSessionRules(filter, callback) {
      if (typeof filter === 'function') {
        callback = filter;
        filter = undefined;
      }
      if (filter !== undefined && !dnrObject(filter)) {
        throw kNoSignature('declarativeNetRequest', 'getSessionRules');
      }
      return invoke('declarativeNetRequest', 'getSessionRules', [filter === undefined ? null : filter], callback);
    },
    updateEnabledRulesets(options, callback) {
      if (!dnrObject(options)) {
        throw kNoSignature('declarativeNetRequest', 'updateEnabledRulesets');
      }
      return invoke('declarativeNetRequest', 'updateEnabledRulesets', [options], callback);
    },
    getEnabledRulesets(callback) {
      return invoke('declarativeNetRequest', 'getEnabledRulesets', [], callback);
    },
    updateStaticRules(options, callback) {
      if (!dnrObject(options)) {
        throw kNoSignature('declarativeNetRequest', 'updateStaticRules');
      }
      return invoke('declarativeNetRequest', 'updateStaticRules', [options], callback);
    },
    getDisabledRuleIds(options, callback) {
      if (!dnrObject(options)) {
        throw kNoSignature('declarativeNetRequest', 'getDisabledRuleIds');
      }
      return invoke('declarativeNetRequest', 'getDisabledRuleIds', [options], callback);
    },
    getAvailableStaticRuleCount(callback) {
      return invoke('declarativeNetRequest', 'getAvailableStaticRuleCount', [], callback);
    },
    isRegexSupported(options, callback) {
      if (!dnrObject(options)) {
        throw kNoSignature('declarativeNetRequest', 'isRegexSupported');
      }
      return invoke('declarativeNetRequest', 'isRegexSupported', [options], callback);
    },
    testMatchOutcome(options, callback) {
      if (!dnrObject(options)) {
        throw kNoSignature('declarativeNetRequest', 'testMatchOutcome');
      }
      return invoke('declarativeNetRequest', 'testMatchOutcome', [options], callback);
    },
    setExtensionActionOptions(options, callback) {
      if (!dnrObject(options)) {
        throw kNoSignature('declarativeNetRequest', 'setExtensionActionOptions');
      }
      return invoke('declarativeNetRequest', 'setExtensionActionOptions', [options], callback);
    },
  };

  // https://developer.chrome.com/docs/extensions/reference/api/declarativeNetRequest — the namespace is exposed only when the manifest declares one of the DNR permissions; the browser re-checks the grant on every call, and a content script never sees the namespace
  if (!contentScript &&
      (declares('declarativeNetRequest') ||
       declares('declarativeNetRequestWithHostAccess'))) {
    chrome.declarativeNetRequest = declarativeNetRequest;
  }

  // https://source.chromium.org/chromium/chromium/src/+/main:extensions/common/api/_api_features.json — the action namespace exists only for an extension whose manifest declares an action.
  if (!contentScript &&
      manifest.status === 'value' &&
      manifest.value.action !== undefined &&
      manifest.value.action !== null) {
    chrome.action = action;
  }

  // https://developer.chrome.com/docs/extensions/reference/api/scripting
  function injectionTarget(target) {
    if (typeof target !== 'object' || target === null || Array.isArray(target)) {
      throw new TypeError('Error in invocation of chrome.scripting: No matching signature.');
    }
    if (typeof target.tabId !== 'number') {
      throw new TypeError('Error in invocation of chrome.scripting: No matching signature.');
    }
    return {
      tabId: target.tabId,
      allFrames: target.allFrames === true,
      frameIds: target.frameIds === undefined ? null : target.frameIds,
      documentIds: target.documentIds === undefined ? null : target.documentIds,
    };
  }
  function functionSource(value, namespace) {
    if (value === undefined || value === null) {
      return null;
    }
    if (typeof value !== 'function') {
      throw new TypeError(`Error in invocation of chrome.${namespace}: No matching signature.`);
    }
    return value.toString();
  }
  function scriptInjection(injection) {
    if (typeof injection !== 'object' || injection === null || Array.isArray(injection)) {
      throw new TypeError('Error in invocation of chrome.scripting.executeScript: No matching signature.');
    }
    return {
      target: injectionTarget(injection.target),
      files: injection.files === undefined ? null : injection.files,
      func: functionSource(injection.func, 'scripting.executeScript'),
      function: functionSource(injection.function, 'scripting.executeScript'),
      args: injection.args === undefined ? null : injection.args,
      world: injection.world === undefined ? null : injection.world,
      injectImmediately: injection.injectImmediately === true,
    };
  }
  function cssInjection(injection) {
    if (typeof injection !== 'object' || injection === null || Array.isArray(injection)) {
      throw new TypeError('Error in invocation of chrome.scripting: No matching signature.');
    }
    return {
      target: injectionTarget(injection.target),
      css: injection.css === undefined ? null : injection.css,
      files: injection.files === undefined ? null : injection.files,
      origin: injection.origin === undefined ? null : injection.origin,
    };
  }
  const scripting = {
    ExecutionWorld: { ISOLATED: 'ISOLATED', MAIN: 'MAIN' },
    StyleOrigin: { AUTHOR: 'AUTHOR', USER: 'USER' },
    executeScript(injection, callback) {
      return invoke('scripting', 'executeScript', [scriptInjection(injection)], callback);
    },
    insertCSS(injection, callback) {
      return invoke('scripting', 'insertCSS', [cssInjection(injection)], callback);
    },
    removeCSS(injection, callback) {
      return invoke('scripting', 'removeCSS', [cssInjection(injection)], callback);
    },
    registerContentScripts(scripts, callback) {
      return invoke('scripting', 'registerContentScripts', [scripts], callback);
    },
    getRegisteredContentScripts(filter, callback) {
      if (typeof filter === 'function') {
        callback = filter;
        filter = undefined;
      }
      return invoke('scripting', 'getRegisteredContentScripts',
          [filter === undefined ? null : filter], callback);
    },
    updateContentScripts(scripts, callback) {
      return invoke('scripting', 'updateContentScripts', [scripts], callback);
    },
    unregisterContentScripts(filter, callback) {
      if (typeof filter === 'function') {
        callback = filter;
        filter = undefined;
      }
      return invoke('scripting', 'unregisterContentScripts',
          [filter === undefined ? null : filter], callback);
    },
  };

  // https://developer.chrome.com/docs/extensions/reference/api/userScripts
  const userScripts = {
    ExecutionWorld: { MAIN: 'MAIN', USER_SCRIPT: 'USER_SCRIPT' },
    register(scripts, callback) {
      return invoke('userScripts', 'register', [scripts], callback);
    },
    getScripts(filter, callback) {
      if (typeof filter === 'function') {
        callback = filter;
        filter = undefined;
      }
      return invoke('userScripts', 'getScripts', [filter === undefined ? null : filter], callback);
    },
    unregister(filter, callback) {
      if (typeof filter === 'function') {
        callback = filter;
        filter = undefined;
      }
      return invoke('userScripts', 'unregister', [filter === undefined ? null : filter], callback);
    },
    update(scripts, callback) {
      return invoke('userScripts', 'update', [scripts], callback);
    },
    configureWorld(properties, callback) {
      return invoke('userScripts', 'configureWorld', [properties], callback);
    },
    getWorldConfigurations(callback) {
      return invoke('userScripts', 'getWorldConfigurations', [], callback);
    },
    resetWorldConfiguration(worldId, callback) {
      if (typeof worldId === 'function') {
        callback = worldId;
        worldId = undefined;
      }
      return invoke('userScripts', 'resetWorldConfiguration',
          [worldId === undefined ? null : worldId], callback);
    },
    execute(injection, callback) {
      if (typeof injection !== 'object' || injection === null || Array.isArray(injection)) {
        throw new TypeError('Error in invocation of chrome.userScripts.execute: No matching signature.');
      }
      const value = {
        target: injectionTarget(injection.target),
        js: injection.js,
        worldId: injection.worldId === undefined ? null : injection.worldId,
      };
      return invoke('userScripts', 'execute', [value], callback);
    },
  };

  // https://developer.chrome.com/docs/extensions/reference/api/offscreen
  const offscreen = {
    createDocument(options, callback) {
      return invoke('offscreen', 'createDocument', [options], callback);
    },
    closeDocument(callback) {
      return invoke('offscreen', 'closeDocument', [], callback);
    },
    hasDocument(callback) {
      return invoke('offscreen', 'hasDocument', [], callback);
    },
  };

  if (!contentScript) {
    if (declaredPermissions.indexOf('scripting') !== -1) {
      chrome.scripting = scripting;
    }
    if (declaredPermissions.indexOf('userScripts') !== -1) {
      chrome.userScripts = userScripts;
    }
    if (declaredPermissions.indexOf('offscreen') !== -1) {
      chrome.offscreen = offscreen;
    }
  }

  function testApiEnabled() {
    try {
      const result = call('test', 'isEnabled', []);
      return result.status === 'value' && result.value === true;
    } catch (error) {
      return false;
    }
  }

  function createTestApi() {
    // https://source.chromium.org/chromium/chromium/src/+/main:extensions/renderer/resources/test_custom_bindings.js
    const kFailureException = {};
    const onMessage = new ChromeEvent('test.onMessage');
    const onTestStarted = new ChromeEvent();
    const onTestFinished = new ChromeEvent();
    let tests = [];
    let currentTest = null;
    let testsFailed = 0;
    let testCount = 0;
    let pendingCallbacks = 0;
    let pendingPromiseRejections = 0;
    let running = false;
    let resolveRun = null;
    let rejectRun = null;

    function testName(test) {
      return (test && (test.name || test.generatedName)) || '(no test)';
    }

    function notify(passed, message) {
      if (passed) {
        call('test', 'notifyPass', [message === undefined ? null : message]);
      } else {
        call('test', 'notifyFail', [message === undefined ? '' : String(message)]);
      }
    }

    function failInternal(message) {
      testsFailed++;
      const description = String(message || 'Assertion FAIL');
      call('test', 'log', [`(  FAILED  ) ${testName(currentTest)}`]);
      call('test', 'notifyTestFinished', [
        testName(currentTest), false, tests.length, description,
        `${description} \n ${new Error().stack}`,
      ]);
      dispatch(onTestFinished, [{
        testName: testName(currentTest),
        result: false,
        remainingTests: tests.length,
        assertionDescription: description,
        message: `${description} \n ${new Error().stack}`,
      }]);
      setTimeout(runNextTest, 0);
      throw kFailureException;
    }

    function succeedInternal() {
      if (pendingPromiseRejections !== 0) {
        failInternal(
            'Test had pending promise rejections. This is likely the result of ' +
            'not waiting for the promise returned by assertPromiseRejects().');
        return;
      }
      call('test', 'notifyTestFinished', [
        testName(currentTest), true, tests.length, `${testName(currentTest)} PASS`, '',
      ]);
      dispatch(onTestFinished, [{
        testName: testName(currentTest),
        result: true,
        remainingTests: tests.length,
        assertionDescription: `${testName(currentTest)} PASS`,
      }]);
      setTimeout(runNextTest, 0);
    }

    function allTestsDone() {
      running = false;
      if (testsFailed > 0) {
        notify(false, `Failed ${testsFailed} of ${testCount} tests`);
        if (rejectRun !== null) rejectRun(new Error(`Failed ${testsFailed} of ${testCount} tests`));
      } else {
        notify(true);
        if (resolveRun !== null) resolveRun();
      }
      resolveRun = null;
      rejectRun = null;
      currentTest = null;
      testsFailed = 0;
      testCount = 0;
      pendingCallbacks = 0;
      pendingPromiseRejections = 0;
    }

    function runNextTest() {
      pendingCallbacks = 0;
      pendingPromiseRejections = 0;
      currentTest = tests.shift();
      if (!currentTest) {
        allTestsDone();
        return;
      }
      try {
        call('test', 'log', [`( RUN      ) ${testName(currentTest)}`]);
        call('test', 'notifyTestStarted', [testName(currentTest)]);
        dispatch(onTestStarted, [{ testName: testName(currentTest) }]);
        const result = currentTest();
        if (result instanceof Promise) {
          result.catch((error) => {
            if (error !== kFailureException) {
              failInternal(`Exception running ${testName(currentTest)}: ${error && error.message ? error.message : error}`);
            }
          });
        }
      } catch (error) {
        if (error !== kFailureException) {
          failInternal(`Exception running ${testName(currentTest)}: ${error && error.message ? error.message : error}`);
        }
      }
    }

    function assertBool(value, expected, message) {
      if (typeof value !== 'boolean') {
        failInternal(
            `API Test Error in ${testName(currentTest)}: ` +
            'assertTrue and assertFalse require a boolean condition.');
        return;
      }
      if (value !== expected) {
        failInternal(message);
      }
    }

    function checkCollectionEq(expected, actual, isMap) {
      if (expected.size !== actual.size) {
        return false;
      }
      const actualItems = Array.from(isMap ? actual.entries() : actual.values());
      const matched = new Set();
      for (const expectedItem of (isMap ? expected.entries() : expected.values())) {
        let found = false;
        for (let index = 0; index < actualItems.length; index++) {
          if (matched.has(index)) continue;
          const actualItem = actualItems[index];
          const equal = isMap
            ? checkEq(expectedItem[0], actualItem[0]) && checkEq(expectedItem[1], actualItem[1])
            : checkEq(expectedItem, actualItem);
          if (equal) {
            matched.add(index);
            found = true;
            break;
          }
        }
        if (!found) return false;
      }
      return true;
    }

    function checkEq(expected, actual) {
      if ((expected === null) !== (actual === null)) return false;
      if (expected === actual) return true;
      if (Number.isNaN(expected) && Number.isNaN(actual)) return true;
      if (typeof expected !== typeof actual) return false;
      if (typeof expected !== 'object' && typeof expected !== 'function') return false;
      if (typeof expected === 'function') return expected.toString() === actual.toString();
      if (Array.isArray(expected) !== Array.isArray(actual)) return false;
      if (Array.isArray(expected)) {
        if (expected.length !== actual.length) return false;
        for (let index = 0; index < expected.length; index++) {
          if (!checkEq(expected[index], actual[index])) return false;
        }
        return true;
      }
      if ((actual instanceof ArrayBuffer) !== (expected instanceof ArrayBuffer)) return false;
      if (expected instanceof ArrayBuffer) {
        if (expected.byteLength !== actual.byteLength) return false;
        const expectedView = new Uint8Array(expected);
        const actualView = new Uint8Array(actual);
        for (let index = 0; index < expectedView.length; index++) {
          if (expectedView[index] !== actualView[index]) return false;
        }
        return true;
      }
      if (expected instanceof Date) {
        if (!(actual instanceof Date)) return false;
        return expected.getTime() === actual.getTime() ||
            (Number.isNaN(expected.getTime()) && Number.isNaN(actual.getTime()));
      }
      if (expected instanceof Map) {
        return actual instanceof Map && checkCollectionEq(expected, actual, true);
      }
      if (expected instanceof Set) {
        return actual instanceof Set && checkCollectionEq(expected, actual, false);
      }
      const expectedKeys = Object.keys(expected);
      const actualKeys = Object.keys(actual);
      if (expectedKeys.length !== actualKeys.length) return false;
      for (const key of expectedKeys) {
        if (!Object.prototype.hasOwnProperty.call(actual, key)) return false;
        if (!checkEq(expected[key], actual[key])) return false;
      }
      return true;
    }

    function callbackAdded() {
      pendingCallbacks++;
      let called = false;
      return function () {
        if (called) {
          failInternal('Callback has already been run.');
          return;
        }
        called = true;
        pendingCallbacks--;
        if (pendingCallbacks === 0) {
          succeedInternal();
        }
      };
    }

    const api = {
      onMessage,
      onTestStarted,
      onTestFinished,
      callbackAdded,
      runTests(testsToRun) {
        if (running) throw new Error('chrome.test.runTests is already running.');
        if (!Array.isArray(testsToRun)) throw new TypeError('tests must be an array');
        running = true;
        tests = testsToRun.slice();
        testCount = tests.length;
        const promise = new Promise((resolve, reject) => {
          resolveRun = resolve;
          rejectRun = reject;
        });
        promise.catch(() => {});
        runNextTest();
        return promise;
      },
      succeed() {
        succeedInternal();
      },
      fail(message) {
        failInternal(message);
      },
      log(message) {
        call('test', 'log', [String(message)]);
      },
      notifyPass(message) {
        notify(true, message);
      },
      notifyFail(message) {
        notify(false, message);
      },
      getConfig(callback) {
        return invoke('test', 'getConfig', [], callback);
      },
      sendMessage(message, callback) {
        if (typeof message !== 'string') {
          throw kNoSignature('test', 'sendMessage');
        }
        return invoke('test', 'sendMessage', [message], callback);
      },
      sendScriptResult(result, callback) {
        return invoke('test', 'sendScriptResult', [result], callback);
      },
      assertTrue(value, message) {
        assertBool(value, true, message);
      },
      assertFalse(value, message) {
        assertBool(value, false, message);
      },
      checkDeepEq(expected, actual) {
        return checkEq(expected, actual);
      },
      assertEq(expected, actual, message) {
        if (checkEq(expected, actual)) return;
        let errorMessage = `API Test Error in ${testName(currentTest)}`;
        if (message) errorMessage += `: ${message}`;
        if (typeof expected === 'object' || typeof actual === 'object') {
          errorMessage += `\n${JSON.stringify(expected)} did not deep-equal ${JSON.stringify(actual)}`;
        } else {
          errorMessage += `\n${expected} did not deep-equal ${actual}`;
        }
        failInternal(errorMessage);
      },
      assertNe(expected, actual, message) {
        if (!checkEq(expected, actual)) return;
        let errorMessage = `API Test Error in ${testName(currentTest)}`;
        if (message) errorMessage += `: ${message}`;
        errorMessage += `\nExpected unequal values, but both are ${JSON.stringify(expected)}`;
        failInternal(errorMessage);
      },
      assertNoLastError() {
        if (runtime.lastError !== undefined) {
          failInternal(`lastError.message == ${runtime.lastError.message}`);
        }
      },
      assertLastError(expectedError) {
        api.assertEq(typeof expectedError, 'string');
        api.assertTrue(runtime.lastError !== undefined,
                       `No lastError, but expected ${expectedError}`);
        api.assertEq(expectedError, runtime.lastError.message);
      },
      assertThrows(fn, expectedError, message) {
        api.assertTrue(typeof fn === 'function');
        let thrown;
        let threw = false;
        try {
          fn();
        } catch (error) {
          thrown = error;
          threw = true;
        }
        if (!threw) {
          failInternal(message ? `${message}\nDid not throw error: ${fn}` : `Did not throw error: ${fn}`);
          return;
        }
        if (expectedError === undefined || expectedError === null) return;
        const actualMessage = thrown && typeof thrown === 'object' && 'message' in thrown
          ? thrown.message
          : String(thrown);
        if (expectedError instanceof RegExp) {
          api.assertTrue(expectedError.test(actualMessage),
                         `${actualMessage} should match ${expectedError}`);
        } else if (actualMessage !== expectedError) {
          failInternal(`Expected error: "${expectedError}", actual: "${actualMessage}"`);
        }
      },
      assertPromiseRejects(promise, expectedMessage) {
        pendingPromiseRejections++;
        return promise.then(
            () => {
              pendingPromiseRejections--;
              failInternal(`Promise did not reject. Expected error: ${expectedMessage}`);
            },
            (error) => {
              pendingPromiseRejections--;
              if (expectedMessage instanceof RegExp) {
                api.assertTrue(expectedMessage.test(error.toString()),
                               `'${error.message}' should match '${expectedMessage}'`);
              } else {
                api.assertEq(expectedMessage, error.toString());
              }
            });
      },
      callback(func, expectedError) {
        if (func) api.assertEq(typeof func, 'function');
        const callbackCompleted = callbackAdded();
        return function () {
          if (expectedError === undefined || expectedError === null) {
            api.assertNoLastError();
          } else {
            api.assertLastError(expectedError);
          }
          let result;
          if (func) result = func.apply(undefined, arguments);
          callbackCompleted();
          return result;
        };
      },
      callbackPass(func) {
        return api.callback(func);
      },
      callbackFail(expectedError, func) {
        return api.callback(func, expectedError);
      },
      listenOnce(event, func) {
        if (func) {
          const callbackCompleted = callbackAdded();
          const listener = function () {
            event.removeListener(listener);
            func.apply(undefined, arguments);
            callbackCompleted();
          };
          event.addListener(listener);
          return undefined;
        }
        return new Promise((resolve) => {
          const listener = function () {
            event.removeListener(listener);
            const args = Array.from(arguments);
            resolve(args.length === 1 ? args[0] : args);
          };
          event.addListener(listener);
        });
      },
      listenForever(event, func) {
        const callbackCompleted = callbackAdded();
        const listener = function () {
          func.apply(undefined, arguments);
        };
        event.addListener(listener);
        return function () {
          event.removeListener(listener);
          callbackCompleted();
        };
      },
      runWithUserGesture(callback) {
        api.assertEq(typeof callback, 'function');
        return callback();
      },
      isProcessingUserGesture() {
        return typeof userActivationActive === 'function' && userActivationActive() === true;
      },
    };
    return api;
  }

  const testApi = testApiEnabled() ? createTestApi() : null;
  if (testApi !== null) {
    chrome.test = testApi;
  }


  function dispatchMessage(event) {
    let responded = false;
    let asynchronous = false;
    const sendResponse = value => {
      if (responded) {
        return;
      }
      responded = true;
      try {
        call('runtime', 'sendResponse', [event.requestId, value === undefined ? null : value, true]);
      } catch (error) {
        setTimeout(() => { throw error; }, 0);
      }
    };
    const listeners = runtime.onMessage._listeners.slice();
    for (const listener of listeners) {
      try {
        if (listener(event.message, event.sender, sendResponse) === true) {
          asynchronous = true;
        }
      } catch (error) {
        setTimeout(() => { throw error; }, 0);
      }
    }
    if (!responded && !asynchronous) {
      try {
        call('runtime', 'sendResponse', [event.requestId, null, false]);
      } catch (error) {
        setTimeout(() => { throw error; }, 0);
      }
    }
  }

  // https://developer.chrome.com/docs/extensions/reference/api/storage#event-onChanged
  host.__tbDeliverExtensionEvent = function (payload) {
    const event = JSON.parse(payload);
    switch (event.event) {
      case 'runtime.startup':
        dispatch(runtime.onStartup, []);
        return;
      case 'runtime.installed':
        dispatch(runtime.onInstalled, [event.details]);
        return;
      case 'runtime.message':
        dispatchMessage(event);
        return;
      case 'runtime.messageResponse':
        resolvePending(event.requestId, event.error, event.response);
        return;
      case 'runtime.portConnect': {
        const port = new Port(event.endpoint, event.name, event.sender);
        dispatch(runtime.onConnect, [port]);
        return;
      }
      case 'runtime.portMessage': {
        const port = ports.get(event.endpoint);
        if (port !== undefined) {
          dispatch(port.onMessage, [event.message]);
        }
        return;
      }
      case 'runtime.portDisconnect': {
        const port = ports.get(event.endpoint);
        if (port !== undefined) {
          port._disconnect(event.error);
        }
        return;
      }
      case 'storage.changed': {
        dispatch(storage.onChanged, [event.changes, event.area]);
        const area = storage[event.area];
        if (area !== undefined) {
          dispatch(area.onChanged, [event.changes]);
        }
        return;
      }
      case 'alarms.alarm':
        dispatch(alarms.onAlarm, [event.alarm]);
        return;
      case 'permissions.added':
        dispatch(permissions.onAdded, [event.permissions]);
        return;
      case 'permissions.removed':
        dispatch(permissions.onRemoved, [event.permissions]);
        return;
      case 'runtime.apiResponse':
        resolvePending(event.requestId, event.error, event.response);
        return;
      // https://developer.chrome.com/docs/extensions/reference/api/tabs#events — the browser redacts each event per extension; a content script has no tabs namespace.
      case 'tabs.created':
        if (chrome.tabs !== undefined) dispatch(tabs.onCreated, [event.tab]);
        return;
      case 'tabs.updated':
        if (chrome.tabs !== undefined) dispatch(tabs.onUpdated, [event.tabId, event.changeInfo, event.tab]);
        return;
      case 'tabs.removed':
        if (chrome.tabs !== undefined) dispatch(tabs.onRemoved, [event.tabId, event.removeInfo]);
        return;
      case 'tabs.activated':
        if (chrome.tabs !== undefined) {
          dispatch(tabs.onActivated, [{
            tabId: event.tabId,
            windowId: event.windowId,
          }]);
        }
        return;
      case 'tabs.replaced':
        if (chrome.tabs !== undefined) dispatch(tabs.onReplaced, [event.addedTabId, event.removedTabId]);
        return;
      case 'tabs.attached':
        if (chrome.tabs !== undefined) dispatch(tabs.onAttached, [event.tabId, event.attachInfo]);
        return;
      case 'tabs.detached':
        if (chrome.tabs !== undefined) dispatch(tabs.onDetached, [event.tabId, event.detachInfo]);
        return;
      case 'windows.focusChanged':
        if (chrome.windows !== undefined) dispatch(windows.onFocusChanged, [event.windowId]);
        return;
      case 'windows.removed':
        if (chrome.windows !== undefined) dispatch(windows.onRemoved, [event.windowId]);
        return;
      case 'action.clicked':
        if (chrome.action !== undefined) dispatch(action.onClicked, [event.tab]);
        return;
      // https://developer.chrome.com/docs/extensions/reference/api/scripting — an async call settles the promise its caller holds by request id.
      case 'api.result':
        resolvePending(event.requestId, event.error, event.value);
        return;
      case 'debugger.event': {
        const source = { tabId: event.target.tabId };
        if (event.target.targetId !== undefined) source.targetId = event.target.targetId;
        if (event.sessionId !== undefined && event.sessionId !== null) {
          source.sessionId = event.sessionId;
        }
        dispatch(debuggerApi.onEvent,
            [source, event.method, event.params === null ? undefined : event.params]);
        return;
      }
      case 'debugger.detach': {
        const source = { tabId: event.target.tabId };
        if (event.target.targetId !== undefined) source.targetId = event.target.targetId;
        dispatch(debuggerApi.onDetach, [source, event.reason]);
        return;
      }
      case 'debugger.commandResult':
        resolvePending(
            event.requestId, event.error,
            event.result === null ? undefined : event.result);
        return;
      case 'cookies.changed':
        dispatch(cookies.onChanged,
            [{ removed: event.removed, cookie: event.cookie, cause: event.cause }]);
        return;
      case 'webNavigation.beforeNavigate':
        dispatch(webNavigation.onBeforeNavigate, [withoutEvent(event)]);
        return;
      case 'webNavigation.committed':
        dispatch(webNavigation.onCommitted, [withoutEvent(event)]);
        return;
      case 'webNavigation.domContentLoaded':
        dispatch(webNavigation.onDOMContentLoaded, [withoutEvent(event)]);
        return;
      case 'webNavigation.completed':
        dispatch(webNavigation.onCompleted, [withoutEvent(event)]);
        return;
      case 'webNavigation.errorOccurred':
        dispatch(webNavigation.onErrorOccurred, [withoutEvent(event)]);
        return;
      case 'webNavigation.historyStateUpdated':
        dispatch(webNavigation.onHistoryStateUpdated, [withoutEvent(event)]);
        return;
      case 'webNavigation.referenceFragmentUpdated':
        dispatch(webNavigation.onReferenceFragmentUpdated, [withoutEvent(event)]);
        return;
      case 'webNavigation.createdNavigationTarget':
        dispatch(webNavigation.onCreatedNavigationTarget, [withoutEvent(event)]);
        return;
      case 'notifications.clicked':
        dispatch(notifications.onClicked, [event.notificationId]);
        return;
      case 'tabGroups.created':
        dispatch(tabGroups.onCreated, [event.group]);
        return;
      case 'tabGroups.updated':
        dispatch(tabGroups.onUpdated, [event.group]);
        return;
      case 'tabGroups.moved':
        dispatch(tabGroups.onMoved, [event.group]);
        return;
      case 'tabGroups.removed':
        dispatch(tabGroups.onRemoved, [event.group]);
        return;
      // https://developer.chrome.com/docs/extensions/reference/api/commands#event-onCommand
      case 'commands.command':
        dispatch(commands.onCommand, [event.command, event.tab === null ? undefined : event.tab]);
        return;
      case 'test.message':
        if (testApi !== null) {
          dispatch(testApi.onMessage, [{ data: event.data, lastMessage: event.lastMessage }]);
        }
        return;
      case 'test.messageResponse':
        resolvePending(event.requestId, event.error, event.response);
        return;
      case 'test.testStarted':
        if (testApi !== null) dispatch(testApi.onTestStarted, [{ testName: event.testName }]);
        return;
      case 'test.testFinished':
        if (testApi !== null) {
          dispatch(testApi.onTestFinished, [{
            testName: event.testName,
            result: event.result,
            remainingTests: event.remainingTests,
            assertionDescription: event.assertionDescription,
            message: event.message,
          }]);
        }
        return;
      default:
    }
  };

  Object.defineProperty(globalThis, 'chrome', {
    value: chrome,
    writable: true,
    enumerable: true,
    configurable: true,
  });
  Object.defineProperty(globalThis, 'browser', {
    value: chrome,
    writable: true,
    enumerable: true,
    configurable: true,
  });

  // https://developer.chrome.com/docs/extensions/reference/api/runtime#event-onStartup — the shim installs before the page scripts, so the event waits one task for the listeners to register.
  if (!contentScript) setTimeout(() => {
    const startup = call('runtime', 'takeStartupEvents', []);
    if (startup.status !== 'value' || !Array.isArray(startup.value)) {
      return;
    }
    for (const event of startup.value) {
      host.__tbDeliverExtensionEvent(JSON.stringify(event));
    }
  }, 0);
})();
