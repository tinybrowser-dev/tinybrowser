import { __tbDefineInterface, __tbDefineMember } from '../bindings.js';
import {
  Array, JSON, Map, Object, Promise, Set, String, Symbol, TypeError, __tbConstruct,
  __tbDefineProperty,
} from '../primordials.js';
import {
  __tbDOMException, __tbEventConstructor, __tbEventTargetConstructor,
} from './constructors.js';
import { __tbMessageChannelConstructor, __tbMessageEventConstructor } from './messaging.js';
import { Navigator } from './navigator.js';
import { __tbURLConstructor } from './url.js';

// https://w3c.github.io/ServiceWorker/
{
  const errorFor = (code) => {
    // https://w3c.github.io/ServiceWorker/#register-algorithm
    if (code === 'security') {
      return new __tbDOMException('The origin is not allowed to register this service worker', 'SecurityError');
    }
    return new TypeError('The service worker script or scope is invalid');
  };

  const slots = host.slots('ServiceWorker');
  const clientURL = () => globalThis.location.href;
  const registrations = new Map();
  const workers = new Map();
  const jobs = new Map();
  const portTokens = new Map();
  const pendingUpdateFound = [];

  const state = (value) => {
    let slot = slots.get(value);
    if (slot === undefined) {
      slot = {};
      slots.set(value, slot);
    }
    return slot;
  };

  const workerFor = (snapshot) => {
    let worker = workers.get(snapshot.id);
    if (worker === undefined) {
      worker = __tbConstruct(__tbEventTargetConstructor, [], ServiceWorker);
      slots.set(worker, {
        id: snapshot.id,
        scriptURL: snapshot.scriptURL,
        type: snapshot.type,
        state: 'parsed',
        scope: '',
        reported: 'parsed',
      });
      workers.set(snapshot.id, worker);
    }
    const slot = state(worker);
    slot.scriptURL = snapshot.scriptURL;
    slot.type = snapshot.type;
    if (slot.state !== snapshot.state) {
      slot.state = snapshot.state;
      Promise.resolve().then(() => {
        if (slot.state === snapshot.state) {
          worker.dispatchEvent(new __tbEventConstructor('statechange'));
        }
      });
    }
    return worker;
  };

  const registrationFor = (snapshot) => {
    let registration = registrations.get(snapshot.scope);
    const created = registration === undefined;
    if (created) {
      registration = __tbConstruct(__tbEventTargetConstructor, [], ServiceWorkerRegistration);
      slots.set(registration, {
        scope: snapshot.scope,
        updateViaCache: snapshot.updateViaCache,
        installing: null,
        waiting: null,
        active: null,
      });
      registrations.set(snapshot.scope, registration);
    }
    applyRegistration(registration, snapshot);
    return registration;
  };

  const applyRegistration = (registration, snapshot) => {
    const slot = state(registration);
    slot.updateViaCache = snapshot.updateViaCache;
    const previous = [slot.installing, slot.waiting, slot.active];
    let updatefound = false;
    for (const name of ['installing', 'waiting', 'active']) {
      const value = snapshot[name];
      if (value === null || value === undefined) {
        slot[name] = null;
        continue;
      }
      const worker = workerFor(value);
      state(worker).scope = snapshot.scope;
      if (name === 'installing' && slot.installing === null) {
        updatefound = true;
      }
      slot[name] = worker;
    }
    // https://w3c.github.io/ServiceWorker/#update-a-service-worker-registration-state — a worker that moved between slots stays alive; every other worker becomes redundant.
    const current = new Set(
      [slot.installing, slot.waiting, slot.active]
        .filter((worker) => worker !== null)
        .map((worker) => state(worker).id));
    for (const worker of previous) {
      if (worker === null || current.has(state(worker).id)) {
        continue;
      }
      const workerSlot = state(worker);
      if (workerSlot.state !== 'redundant') {
        workerSlot.state = 'redundant';
        worker.dispatchEvent(new __tbEventConstructor('statechange'));
      }
    }
    if (updatefound) {
      // https://w3c.github.io/ServiceWorker/#updatefound-event — flush right after the current notice's microtask checkpoint so register().then(...) listeners attach before updatefound fires, without racing subsequent state transitions.
      pendingUpdateFound.push(registration);
    }
    if (slot.active !== null) {
      container.resolveReady(registration);
    }
  };

  class ServiceWorker extends __tbEventTargetConstructor {
    constructor() {
      throw new TypeError('Illegal constructor');
    }
    get scriptURL() {
      return state(this).scriptURL;
    }
    get state() {
      return state(this).state;
    }
    get onstatechange() {
      return state(this).onstatechange || null;
    }
    set onstatechange(handler) {
      state(this).onstatechange = handler;
    }
    // https://w3c.github.io/ServiceWorker/#service-worker-postmessage
    postMessage(message) {
      if (arguments.length < 1) {
        throw new TypeError("Failed to execute 'postMessage' on 'ServiceWorker': 1 argument required, but only 0 present.");
      }
      const slot = state(this);
      if (slot.state === 'redundant') {
        return;
      }
      // https://html.spec.whatwg.org/multipage/web-messaging.html#messageport — a transferred port crosses renderers by a browser token bound to this client; the port itself stays here.
      const tokens = new Map();
      const tokenFor = (port) => {
        let token = tokens.get(port);
        if (token === undefined) {
          const data = portData.get(port);
          token = host.__tbServiceWorkerPortRegister(
            data === undefined ? null : String(data.id),
          );
          tokens.set(port, token);
          portTokens.set(token, { port, relay: false });
        }
        return token;
      };
      const portData = host.slots('tinybrowser.messageport.data');
      const encode = (value) => {
        if (value === null || typeof value !== 'object') {
          return value;
        }
        if (portData.get(value) !== undefined) {
          return { '__tinybrowser_sw_port__': tokenFor(value) };
        }
        if (Array.isArray(value)) {
          return value.map(encode);
        }
        const out = {};
        for (const key of Object.keys(value)) {
          out[key] = encode(value[key]);
        }
        return out;
      };
      const ports = [];
      const transfer =
        arguments.length > 1 && arguments[1] !== undefined && arguments[1] !== null
          ? arguments[1]
          : [];
      for (const item of transfer) {
        if (portData.get(item) === undefined) {
          throw new __tbDOMException('Value could not be transferred', 'DataCloneError');
        }
        ports.push(tokenFor(item));
      }
      const encoded = encode(message);
      host.__tbServiceWorkerPostMessage(
        slot.scope,
        encoded === undefined ? '' : JSON.stringify(encoded),
        ports,
        slot.id,
      );
    }
  }
  __tbDefineProperty(ServiceWorker.prototype, Symbol.toStringTag, {
    value: 'ServiceWorker', writable: false, enumerable: false, configurable: true,
  });
  __tbDefineInterface('ServiceWorker', ServiceWorker);

  class ServiceWorkerRegistration extends __tbEventTargetConstructor {
    constructor() {
      throw new TypeError('Illegal constructor');
    }
    get scope() {
      return state(this).scope;
    }
    get installing() {
      return state(this).installing;
    }
    get waiting() {
      return state(this).waiting;
    }
    get active() {
      return state(this).active;
    }
    get updateViaCache() {
      return state(this).updateViaCache;
    }
    get onupdatefound() {
      return state(this).onupdatefound || null;
    }
    set onupdatefound(handler) {
      state(this).onupdatefound = handler;
    }
    // https://w3c.github.io/ServiceWorker/#navigator-service-worker-update
    update() {
      return jobReply(host.__tbServiceWorkerUpdate(state(this).scope, clientURL()), 'update');
    }
    // https://w3c.github.io/ServiceWorker/#navigator-service-worker-unregister
    unregister() {
      return jobReply(host.__tbServiceWorkerUnregister(state(this).scope, clientURL()), 'unregister');
    }
  }
  __tbDefineProperty(ServiceWorkerRegistration.prototype, Symbol.toStringTag, {
    value: 'ServiceWorkerRegistration', writable: false, enumerable: false, configurable: true,
  });
  __tbDefineInterface('ServiceWorkerRegistration', ServiceWorkerRegistration);

  class ServiceWorkerContainer extends __tbEventTargetConstructor {
    constructor() {
      throw new TypeError('Illegal constructor');
    }
    // https://w3c.github.io/ServiceWorker/#service-worker-container-controller
    get controller() {
      return state(container).controllerWorker || null;
    }
    get ready() {
      return container.readyPromise();
    }
    get oncontrollerchange() {
      return state(this).oncontrollerchange || null;
    }
    set oncontrollerchange(handler) {
      state(this).oncontrollerchange = handler;
    }
    get onmessage() {
      return state(this).onmessage || null;
    }
    set onmessage(handler) {
      state(this).onmessage = handler;
    }
    get onmessageerror() {
      return state(this).onmessageerror || null;
    }
    set onmessageerror(handler) {
      state(this).onmessageerror = handler;
    }
    // https://w3c.github.io/ServiceWorker/#navigator-service-worker-register
    register(scriptURL, options) {
      if (arguments.length < 1) {
        return Promise.reject(new TypeError("Failed to execute 'register' on 'ServiceWorkerContainer': 1 argument required, but only 0 present."));
      }
      let parsed;
      try {
        parsed = new __tbURLConstructor(String(scriptURL), clientURL());
      } catch (error) {
        return Promise.reject(new TypeError('Invalid service worker script URL'));
      }
      const dictionary = options === undefined || options === null ? {} : Object(options);
      const scope = dictionary.scope === undefined
        ? undefined
        : new __tbURLConstructor(String(dictionary.scope), clientURL()).href.replace(/#.*$/, '');
      const type = dictionary.type === undefined ? 'classic' : String(dictionary.type);
      if (type !== 'classic' && type !== 'module') {
        return Promise.reject(new TypeError("ServiceWorker type must be 'classic' or 'module'"));
      }
      const update = dictionary.updateViaCache === undefined
        ? 'imports'
        : String(dictionary.updateViaCache);
      if (update !== 'imports' && update !== 'all' && update !== 'none') {
        return Promise.reject(new TypeError("updateViaCache must be 'imports', 'all', or 'none'"));
      }
      const reply = JSON.parse(host.__tbServiceWorkerRegister(
        parsed.href.replace(/#.*$/, ''), scope, type, update, clientURL()));
      if (reply.error !== undefined) {
        return Promise.reject(errorFor(reply.error));
      }
      if (reply.registration !== undefined) {
        return Promise.resolve(registrationFor(reply.registration));
      }
      return new Promise((resolve, reject) => {
        jobs.set(reply.job, { resolve, reject, kind: 'register' });
      });
    }
    // https://w3c.github.io/ServiceWorker/#navigator-service-worker-getRegistration
    getRegistration(clientURLValue) {
      const url = clientURLValue === undefined ? clientURL() : new __tbURLConstructor(String(clientURLValue), clientURL()).href;
      const snapshot = JSON.parse(host.__tbServiceWorkerGetRegistration(url) || 'null');
      return Promise.resolve(snapshot === null ? undefined : registrationFor(snapshot));
    }
    // https://w3c.github.io/ServiceWorker/#navigator-service-worker-getRegistrations
    getRegistrations() {
      return Promise.resolve(host.__tbServiceWorkerGetRegistrations(clientURL()).map((snapshot) => registrationFor(JSON.parse(snapshot))));
    }
    // https://w3c.github.io/ServiceWorker/#dom-serviceworkercontainer-postmessage
    postMessage(message) {
      if (arguments.length < 1) {
        throw new TypeError("Failed to execute 'postMessage' on 'ServiceWorkerContainer': 1 argument required, but only 0 present.");
      }
      const snapshot = JSON.parse(host.__tbServiceWorkerGetRegistration(clientURL()) || 'null');
      if (snapshot === null) {
        return;
      }
      host.__tbServiceWorkerPostMessage(
        snapshot.scope,
        message === undefined ? '' : JSON.stringify(message),
        [],
        null,
      );
    }
  }
  __tbDefineProperty(ServiceWorkerContainer.prototype, Symbol.toStringTag, {
    value: 'ServiceWorkerContainer', writable: false, enumerable: false, configurable: true,
  });
  __tbDefineInterface('ServiceWorkerContainer', ServiceWorkerContainer);

  const jobReply = (json, kind) => {
    const reply = JSON.parse(json);
    if (reply.error !== undefined) {
      return Promise.reject(errorFor(reply.error));
    }
    return new Promise((resolve, reject) => {
      jobs.set(reply.job, { resolve, reject, kind });
    });
  };

  const container = __tbConstruct(__tbEventTargetConstructor, [], ServiceWorkerContainer);
  slots.set(container, {
    readyPromise: null,
    readyResolve: null,
    onmessage: null,
    onmessageerror: null,
    controllerWorker: null,
  });
  // https://w3c.github.io/ServiceWorker/#service-worker-container-controller — runs again when a new document takes over the window
  host.__tbServiceWorkerAdoptClient = () => {
    const created = JSON.parse(host.__tbServiceWorkerClient() || 'null');
    if (created === null || created.controller === null || created.controller === undefined) {
      state(container).controllerWorker = null;
      return;
    }
    const worker = workerFor(created.controller);
    if (created.scope) {
      state(worker).scope = created.scope;
    }
    state(container).controllerWorker = worker;
  };
  host.__tbServiceWorkerAdoptClient();
  // https://w3c.github.io/ServiceWorker/#navigator-service-worker-ready — `ready` resolves with the registration whose scope most specifically matches the client.
  const readyMatches = (registration) => {
    const slot = state(registration);
    return slot.active !== null && clientURL().startsWith(slot.scope);
  };
  container.resolveReady = (registration) => {
    const slot = state(container);
    if (slot.readyPromise !== null && slot.readyResolve !== null && readyMatches(registration)) {
      slot.readyResolve(registration);
    }
  };

  __tbDefineMember(Navigator, 'serviceWorker', () => container);

  host.__tbServiceWorkerNotice = function(json) {
    const notice = JSON.parse(json);
    const kind = Object.keys(notice)[0];
    const payload = notice[kind];
    if (kind === 'Changed') {
      registrationFor(payload.registration);
      return;
    }
    if (kind === 'Gone') {
      const registration = registrations.get(payload.scope);
      registrations.delete(payload.scope);
      if (registration !== undefined) {
        const slot = state(registration);
        for (const name of ['installing', 'waiting', 'active']) {
          const worker = slot[name];
          slot[name] = null;
          if (worker !== null && state(worker).state !== 'redundant') {
            state(worker).state = 'redundant';
            worker.dispatchEvent(new __tbEventConstructor('statechange'));
          }
        }
      }
      const containerSlot = state(container);
      if (
        containerSlot.controllerWorker !== null &&
        state(containerSlot.controllerWorker).scope === payload.scope
      ) {
        containerSlot.controllerWorker = null;
      }
      return;
    }
    if (kind === 'Resolved') {
      const registration = registrationFor(payload.registration);
      const job = jobs.get(payload.job);
      if (job !== undefined) {
        jobs.delete(payload.job);
        job.resolve(job.kind === 'unregister' ? true : registration);
      }
      return;
    }
    if (kind === 'Rejected') {
      const job = jobs.get(payload.job);
      if (job !== undefined) {
        jobs.delete(payload.job);
        job.reject(errorFor(payload.error));
      }
      return;
    }
    if (kind === 'Unregistered') {
      const job = jobs.get(payload.job);
      if (job !== undefined) {
        jobs.delete(payload.job);
        job.resolve(payload.removed);
      }
      return;
    }
    if (kind === 'PortMessage') {
      const entry = portTokens.get(payload.token);
      if (entry !== undefined) {
        const decoded = payload.data === '' ? undefined : JSON.parse(payload.data);
        if (entry.relay) {
          const { port } = entry; port.postMessage(decoded);
        } else {
          host.__tbDispatchTargetTrusted(
            entry.port,
            new __tbMessageEventConstructor('message', { data: decoded }),
          );
        }
      }
      return;
    }
    if (kind === 'FlushUpdateFound') {
      if (jobs.size > 0) {
        return;
      }
      while (pendingUpdateFound.length > 0) {
        const registration = pendingUpdateFound.shift();
        registration.dispatchEvent(new __tbEventConstructor('updatefound'));
      }
      return;
    }
    if (kind === 'ControllerSet') {
      state(container).controllerWorker =
        payload.worker === null || payload.worker === undefined
          ? null
          : workerFor(payload.worker);
      return;
    }
    if (kind === 'ControllerChanged') {
      state(container).controllerWorker =
        payload.worker === null || payload.worker === undefined
          ? null
          : workerFor(payload.worker);
      container.dispatchEvent(new __tbEventConstructor('controllerchange'));
      return;
    }
    if (kind === 'ClientMessage') {
      const receivedPorts = (payload.ports || []).map((token) => {
        const channel = new __tbMessageChannelConstructor();
        portTokens.set(token, { port: channel.port2, relay: true });
        channel.port2.onmessage = (ev) => {
          const serialized =
            typeof host.__tbEncodeMessage === 'function'
              ? host.__tbEncodeMessage(ev.data).payload
              : ev.data === undefined
                ? ''
                : JSON.stringify(ev.data);
          host.__tbServiceWorkerPortPost(token, serialized);
        };
        channel.port2.start();
        return channel.port1;
      });
      container.dispatchEvent(new __tbMessageEventConstructor('message', {
        data: payload.data === '' ? undefined : JSON.parse(payload.data),
        source: null,
        ports: Object.freeze(receivedPorts),
      }));
    }
  };

  container.readyPromise = () => {
    const slot = state(container);
    if (slot.readyPromise === null) {
      slot.readyPromise = new Promise((resolve) => { slot.readyResolve = resolve; });
      for (const registration of registrations.values()) {
        if (readyMatches(registration)) {
          slot.readyResolve(registration);
          break;
        }
      }
    }
    return slot.readyPromise;
  };
}
