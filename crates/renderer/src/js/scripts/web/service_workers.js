// https://w3c.github.io/ServiceWorker/

(function() {
  const isWorker = host.__tbIsWorker === true;
  const isServiceWorker = isWorker && host.__tbIsServiceWorker === true;

  const errorFor = (code) => {
    // https://w3c.github.io/ServiceWorker/#register-algorithm
    if (code === 'security') {
      return new DOMException('The origin is not allowed to register this service worker', 'SecurityError');
    }
    return new TypeError('The service worker script or scope is invalid');
  };

  if (!isWorker) {
    const slots = host.slots('ServiceWorker');
    const clientURL = () => globalThis.location.href;
    const registrations = new Map();
    const workers = new Map();
    const jobs = new Map();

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
        worker = Reflect.construct(EventTarget, [], ServiceWorker);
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
            worker.dispatchEvent(new Event('statechange'));
          }
        });
      }
      return worker;
    };

    const registrationFor = (snapshot) => {
      let registration = registrations.get(snapshot.scope);
      const created = registration === undefined;
      if (created) {
        registration = Reflect.construct(EventTarget, [], ServiceWorkerRegistration);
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
          worker.dispatchEvent(new Event('statechange'));
        }
      }
      if (updatefound) {
        // https://w3c.github.io/ServiceWorker/#updatefound-event — queue the event so a listener attached after the register promise resolves still sees it.
        setTimeout(() => registration.dispatchEvent(new Event('updatefound')), 0);
      }
      if (slot.active !== null) {
        container.resolveReady(registration);
      }
    };

    class ServiceWorker extends EventTarget {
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
        host.__tbServiceWorkerPostMessage(slot.scope, JSON.stringify(message));
      }
    }
    Object.defineProperty(ServiceWorker.prototype, Symbol.toStringTag, {
      value: 'ServiceWorker', writable: false, enumerable: false, configurable: true,
    });
    Object.defineProperty(globalThis, 'ServiceWorker', {
      value: ServiceWorker, writable: true, configurable: true,
    });

    class ServiceWorkerRegistration extends EventTarget {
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
    Object.defineProperty(ServiceWorkerRegistration.prototype, Symbol.toStringTag, {
      value: 'ServiceWorkerRegistration', writable: false, enumerable: false, configurable: true,
    });
    Object.defineProperty(globalThis, 'ServiceWorkerRegistration', {
      value: ServiceWorkerRegistration, writable: true, configurable: true,
    });

    class ServiceWorkerContainer extends EventTarget {
      constructor() {
        throw new TypeError('Illegal constructor');
      }
      get controller() {
        return null;
      }
      get ready() {
        return container.readyPromise();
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
          parsed = new URL(String(scriptURL), clientURL());
        } catch (error) {
          return Promise.reject(new TypeError('Invalid service worker script URL'));
        }
        const dictionary = options === undefined || options === null ? {} : Object(options);
        const scope = dictionary.scope === undefined
          ? undefined
          : new URL(String(dictionary.scope), clientURL()).href.replace(/#.*$/, '');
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
        const url = clientURLValue === undefined ? clientURL() : new URL(String(clientURLValue), clientURL()).href;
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
        host.__tbServiceWorkerPostMessage(snapshot.scope, JSON.stringify(message));
      }
    }
    Object.defineProperty(ServiceWorkerContainer.prototype, Symbol.toStringTag, {
      value: 'ServiceWorkerContainer', writable: false, enumerable: false, configurable: true,
    });
    Object.defineProperty(globalThis, 'ServiceWorkerContainer', {
      value: ServiceWorkerContainer, writable: true, configurable: true,
    });

    const jobReply = (json, kind) => {
      const reply = JSON.parse(json);
      if (reply.error !== undefined) {
        return Promise.reject(errorFor(reply.error));
      }
      return new Promise((resolve, reject) => {
        jobs.set(reply.job, { resolve, reject, kind });
      });
    };

    const container = Reflect.construct(EventTarget, [], ServiceWorkerContainer);
    slots.set(container, {
      readyPromise: null,
      readyResolve: null,
      onmessage: null,
      onmessageerror: null,
    });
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

    Object.defineProperty(Navigator.prototype, 'serviceWorker', {
      get() {
        return container;
      },
      enumerable: true,
      configurable: true,
    });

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
              worker.dispatchEvent(new Event('statechange'));
            }
          }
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
      if (kind === 'ClientMessage') {
        container.dispatchEvent(new MessageEvent('message', {
          data: JSON.parse(payload.data),
          source: null,
          ports: Object.freeze([]),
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

  if (isServiceWorker) {
    const scope = host.__tbServiceWorkerScope();
    const workerId = host.__tbServiceWorkerId();
    const registrationSlots = host.slots('ServiceWorker.InternalRegistration');
    const workerSlots = host.slots('ServiceWorker.InternalWorker');
    const clientObjects = new Map();

    const workerObject = (snapshot) => {
      const value = Object.create(InternalServiceWorker.prototype);
      workerSlots.set(value, {
        scriptURL: snapshot.scriptURL,
        type: snapshot.type,
        state: snapshot.state,
      });
      return value;
    };

    class InternalServiceWorker extends EventTarget {
      get scriptURL() {
        return workerSlots.get(this).scriptURL;
      }
      get state() {
        return workerSlots.get(this).state;
      }
      get onstatechange() {
        return workerSlots.get(this).onstatechange || null;
      }
      set onstatechange(handler) {
        workerSlots.get(this).onstatechange = handler;
      }
    }

    const applyRegistration = (snapshot) => {
      const slot = registrationSlots.get(registration) || {
        scope: snapshot.scope,
        updateViaCache: snapshot.updateViaCache,
        installing: null,
        waiting: null,
        active: null,
      };
      for (const name of ['installing', 'waiting', 'active']) {
        slot[name] = snapshot[name] === null || snapshot[name] === undefined
          ? null
          : workerObject(snapshot[name]);
      }
      slot.updateViaCache = snapshot.updateViaCache;
      slot.scope = snapshot.scope;
      registrationSlots.set(registration, slot);
    };

    class ServiceWorkerRegistration extends EventTarget {
      constructor() {
        throw new TypeError('Illegal constructor');
      }
      get scope() {
        return registrationSlots.get(this).scope;
      }
      get installing() {
        return registrationSlots.get(this).installing;
      }
      get waiting() {
        return registrationSlots.get(this).waiting;
      }
      get active() {
        return registrationSlots.get(this).active;
      }
      get updateViaCache() {
        return registrationSlots.get(this).updateViaCache;
      }
      update() {
        return Promise.reject(new TypeError('update() is not available in a service worker'));
      }
      unregister() {
        return Promise.reject(new TypeError('unregister() is not available in a service worker'));
      }
    }
    Object.defineProperty(ServiceWorkerRegistration.prototype, Symbol.toStringTag, {
      value: 'ServiceWorkerRegistration', writable: false, enumerable: false, configurable: true,
    });

    const registration = Reflect.construct(EventTarget, [], ServiceWorkerRegistration);
    registrationSlots.set(registration, {
      scope,
      updateViaCache: 'imports',
      installing: null,
      waiting: null,
      active: null,
    });

    // https://w3c.github.io/ServiceWorker/#extendableevent-interface
    class ExtendableEvent extends Event {
      constructor(type, init) {
        super(type, init);
        this.__pending = 0;
        this.__failed = false;
        this.__reported = false;
        this.__kind = null;
      }
      waitUntil(promise) {
        if (this.__reported) {
          throw new DOMException('The event is no longer active', 'InvalidStateError');
        }
        const settled = Promise.resolve(promise);
        this.__pending += 1;
        settled.then(
          () => this.__settle(false, null),
          () => this.__settle(true, null));
      }
      __settle(failed, end) {
        if (failed) {
          this.__failed = true;
        }
        if (end !== null) {
          this.__reported = true;
          if (end === 'install') {
            host.__tbServiceWorkerInstallFinished(workerId, !this.__failed);
          } else if (end === 'activate') {
            host.__tbServiceWorkerActivateFinished(workerId);
          }
          return;
        }
        this.__pending -= 1;
        this.__maybeFinish();
      }
      __maybeFinish() {
        if (this.__pending > 0 || this.__reported) {
          return;
        }
        if (this.__kind !== null) {
          this.__settle(this.__failed, this.__kind);
        } else {
          this.__reported = true;
        }
      }
    }
    Object.defineProperty(ExtendableEvent.prototype, Symbol.toStringTag, {
      value: 'ExtendableEvent', writable: false, enumerable: false, configurable: true,
    });
    Object.defineProperty(globalThis, 'ExtendableEvent', {
      value: ExtendableEvent, writable: true, configurable: true,
    });

    class InstallEvent extends ExtendableEvent {}
    Object.defineProperty(InstallEvent.prototype, Symbol.toStringTag, {
      value: 'InstallEvent', writable: false, enumerable: false, configurable: true,
    });
    Object.defineProperty(globalThis, 'InstallEvent', {
      value: InstallEvent, writable: true, configurable: true,
    });

    class ActivateEvent extends ExtendableEvent {}
    Object.defineProperty(ActivateEvent.prototype, Symbol.toStringTag, {
      value: 'ActivateEvent', writable: false, enumerable: false, configurable: true,
    });
    Object.defineProperty(globalThis, 'ActivateEvent', {
      value: ActivateEvent, writable: true, configurable: true,
    });

    // https://w3c.github.io/ServiceWorker/#extendablemessageevent-interface
    class ExtendableMessageEvent extends ExtendableEvent {
      constructor(type, init) {
        super(type, init);
        this.data = init === undefined ? null : init.data;
        // https://w3c.github.io/ServiceWorker/#extendablemessageeventinit-source — a message from a client has that client as its source.
        this.source = init === undefined || init.source === undefined ? null : init.source;
        this.origin = init === undefined ? '' : (init.origin || '');
        this.ports = init === undefined || init.ports === undefined ? Object.freeze([]) : init.ports;
        this.lastEventId = '';
      }
    }
    Object.defineProperty(ExtendableMessageEvent.prototype, Symbol.toStringTag, {
      value: 'ExtendableMessageEvent', writable: false, enumerable: false, configurable: true,
    });
    Object.defineProperty(globalThis, 'ExtendableMessageEvent', {
      value: ExtendableMessageEvent, writable: true, configurable: true,
    });
    Object.defineProperty(globalThis, 'ServiceWorkerMessageEvent', {
      value: ExtendableMessageEvent, writable: true, configurable: true,
    });

    class Client {
      constructor() {
        throw new TypeError('Illegal constructor');
      }
      postMessage(message) {
        host.__tbServiceWorkerPostClientMessage(this.id, JSON.stringify(message));
      }
    }
    const client = (data) => {
      let value = clientObjects.get(data.id);
      if (value === undefined) {
        value = Object.create(Client.prototype);
        value.id = data.id;
        value.url = data.url;
        value.type = 'window';
        value.frameType = 'top-level';
        clientObjects.set(data.id, value);
      }
      return value;
    };

    class Clients {
      constructor() {
        throw new TypeError('Illegal constructor');
      }
      matchAll() {
        return Promise.resolve(Array.from(clientObjects.values()));
      }
      claim() {
        return Promise.resolve();
      }
      get() {
        return Promise.resolve(undefined);
      }
      openWindow(_url) {
        return Promise.reject(new TypeError('openWindow is not supported'));
      }
    }

    class ServiceWorkerGlobalScope extends globalThis.WorkerGlobalScope {
      constructor() {
        throw new TypeError('Illegal constructor');
      }
      get registration() {
        return registration;
      }
      get clients() {
        return clients;
      }
      get serviceWorker() {
        return { scriptURL: host.__tbWorkerURL, state: 'activated' };
      }
      // https://w3c.github.io/ServiceWorker/#service-worker-global-scope-skipwaiting
      skipWaiting() {
        host.__tbServiceWorkerSkipWaiting();
        return Promise.resolve();
      }
    }
    Object.defineProperty(ServiceWorkerGlobalScope.prototype, Symbol.toStringTag, {
      value: 'ServiceWorkerGlobalScope', writable: false, enumerable: false, configurable: true,
    });
    Object.defineProperty(globalThis, 'ServiceWorkerGlobalScope', {
      value: ServiceWorkerGlobalScope, writable: true, configurable: true,
    });
    Object.setPrototypeOf(globalThis, ServiceWorkerGlobalScope.prototype);
    globalThis.self = globalThis;

    // https://w3c.github.io/ServiceWorker/#serviceworkerglobalscope-interface — the realm's global object is not a constructed `EventTarget`, so the scope's events are dispatched on one it owns.
    const target = new EventTarget();
    for (const method of ['addEventListener', 'removeEventListener', 'dispatchEvent']) {
      const dispatch = EventTarget.prototype[method];
      Object.defineProperty(ServiceWorkerGlobalScope.prototype, method, {
        value: function(...args) { return dispatch.apply(target, args); },
        writable: true, enumerable: true, configurable: true,
      });
    }
    const handlerSlots = Object.create(null);
    for (const name of ['oninstall', 'onactivate', 'onmessage', 'onmessageerror']) {
      const handler = {
        get() { return handlerSlots[name] === undefined ? null : handlerSlots[name]; },
        set(value) { handlerSlots[name] = typeof value === 'function' ? value : null; },
        enumerable: true,
        configurable: true,
      };
      Object.defineProperty(ServiceWorkerGlobalScope.prototype, name, handler);
      Object.defineProperty(target, name, handler);
    }

    const clients = Object.create(Clients.prototype);

    const finish = (event, kind) => {
      event.__kind = kind;
      Promise.resolve().then(() => event.__maybeFinish());
    };

    host.__tbServiceWorkerEvent = function(json) {
      const notice = JSON.parse(json);
      const kind = Object.keys(notice)[0];
      const payload = notice[kind];
      if (kind === 'Install') {
        applyRegistration(payload.registration);
        const event = new InstallEvent('install', { cancelable: false, bubbles: false });
        let threw = false;
        try {
          target.dispatchEvent(event);
        } catch (error) {
          threw = true;
        }
        if (threw) {
          event.__failed = true;
        }
        finish(event, 'install');
        return;
      }
      if (kind === 'Activate') {
        applyRegistration(payload.registration);
        const event = new ActivateEvent('activate', { cancelable: false, bubbles: false });
        try {
          target.dispatchEvent(event);
        } catch (error) {
          event.__failed = true;
        }
        finish(event, 'activate');
        return;
      }
      if (kind === 'Message') {
        const source = client(payload.client);
        const event = new ExtendableMessageEvent('message', {
          data: JSON.parse(payload.data),
          origin: new URL(payload.client.url).origin,
          source,
          ports: Object.freeze([]),
        });
        try {
          target.dispatchEvent(event);
        } catch (error) {

        }
        finish(event, 'message');
      }
    };
  }
})();
