// https://developer.chrome.com/docs/extensions/reference/api
(function () {
  'use strict';
  if (host.__tbExtensionOrigin !== true) {
    return;
  }

  const kNoSignature = (namespace, method) =>
    new TypeError(`Error in invocation of chrome.${namespace}.${method}(...): No matching signature.`);

  function ChromeEvent() {
    this._listeners = [];
  }
  ChromeEvent.prototype.addListener = function (listener) {
    if (typeof listener !== 'function') {
      throw new TypeError('listener must be a function');
    }
    if (this._listeners.indexOf(listener) === -1) {
      this._listeners.push(listener);
    }
  };
  ChromeEvent.prototype.removeListener = function (listener) {
    const index = this._listeners.indexOf(listener);
    if (index !== -1) {
      this._listeners.splice(index, 1);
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
    id: location.host,
    get lastError() {
      return lastError === null ? undefined : lastError;
    },
    onInstalled: new ChromeEvent(),
    onStartup: new ChromeEvent(),
    onConnect: new ChromeEvent(),
    onMessage: new ChromeEvent(),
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
        port._disconnect('Could not establish connection. Receiving end does not exist.');
        return port;
      }
      const result = call('runtime', 'connect', [name]);
      if (result.status === 'error') {
        port._disconnect(result.message);
        return port;
      }
      port._attach(result.value);
      return port;
    },
  };

  const ports = new Map();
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
    dispatch(this.onDisconnect, [this]);
    if (error !== undefined && error !== null) {
      lastError = { message: error };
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
        if (keys !== undefined && typeof keys !== 'string' && !Array.isArray(keys) &&
            (typeof keys !== 'object' || keys === null)) {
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
    onChanged: new ChromeEvent(),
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
    onAlarm: new ChromeEvent(),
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
    onAdded: new ChromeEvent(),
    onRemoved: new ChromeEvent(),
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
      const activation = typeof navigator === 'object' && navigator !== null
        ? navigator.userActivation
        : undefined;
      const active = activation === undefined ? true : Boolean(activation.isActive);
      return invoke('permissions', 'request', [requested, active], callback);
    },
    remove(requested, callback) {
      if (typeof requested !== 'object' || requested === null) {
        throw kNoSignature('permissions', 'remove');
      }
      return invoke('permissions', 'remove', [requested], callback);
    },
  };

  const chrome = { runtime, storage, i18n, alarms, permissions };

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
  setTimeout(() => {
    const startup = call('runtime', 'takeStartupEvents', []);
    if (startup.status !== 'value' || !Array.isArray(startup.value)) {
      return;
    }
    for (const event of startup.value) {
      host.__tbDeliverExtensionEvent(JSON.stringify(event));
    }
  }, 0);
})();
