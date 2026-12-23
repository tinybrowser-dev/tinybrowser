import {
  Array, Boolean, JSON, Map, Object, Promise, Reflect, String, Symbol, TypeError,
} from '../primordials.js';

// https://w3c.github.io/ServiceWorker/

(function() {
  if (host.__tbIsServiceWorker === true) {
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

    let installed = false;
    let activated = false;
    const skipWaitingResolvers = [];
    const swPortData = host.slots('tinybrowser.messageport.data');

    class Client {
      constructor() {
        throw new TypeError('Illegal constructor');
      }
      postMessage(message) {
        const transfer =
          arguments.length > 1 && arguments[1] !== undefined && arguments[1] !== null
            ? arguments[1]
            : [];
        const ports = [];
        for (const item of transfer) {
          const data = swPortData.get(item);
          if (data === undefined) {
            throw new DOMException('Value could not be transferred', 'DataCloneError');
          }
          const token = host.__tbServiceWorkerWorkerPortRegister(
            this.id,
            String(data.id),
          );
          if (token !== null && token !== undefined) {
            item.onmessage = (ev) => {
              host.__tbServiceWorkerPortPost(
                token,
                ev.data === undefined ? '' : JSON.stringify(ev.data),
              );
            };
            item.start();
            ports.push(token);
          }
        }
        host.__tbServiceWorkerPostClientMessage(
          this.id,
          message === undefined ? '' : JSON.stringify(message),
          ports,
        );
      }
    }
    const clientOf = (data) => {
      let value = clientObjects.get(data.id);
      if (value === undefined) {
        value = Object.create(Client.prototype);
        clientObjects.set(data.id, value);
      }
      value.id = data.id;
      value.url = data.url;
      value.type = data.type || 'window';
      value.frameType = data.frameType || 'top-level';
      value.visibilityState =
        data.visibilityState === null || data.visibilityState === undefined
          ? undefined
          : data.visibilityState;
      value.focused =
        data.focused === null || data.focused === undefined ? undefined : data.focused;
      return value;
    };

    const client = (data) => clientOf(data);

    // https://html.spec.whatwg.org/multipage/web-messaging.html#messageport — a port transferred from a client is a facade whose posts relay through the browser to that client's port.
    const portFacades = new Map();
    const portFacade = (token) => {
      let facade = portFacades.get(token);
      if (facade === undefined) {
        facade = Object.create(globalThis.MessagePort.prototype);
        Object.defineProperty(facade, 'onmessage', {
          value: null,
          writable: true,
          configurable: true,
        });
        Object.defineProperty(facade, 'onmessageerror', {
          value: null,
          writable: true,
          configurable: true,
        });
        Object.defineProperty(facade, 'postMessage', {
          value: (value) => {
            if (typeof host.__tbEncodeMessage === 'function') {
              host.__tbServiceWorkerPortPost(token, host.__tbEncodeMessage(value).payload);
            } else {
              host.__tbServiceWorkerPortPost(token, JSON.stringify(value));
            }
          },
        });
        Object.defineProperty(facade, 'start', { value: () => {} });
        Object.defineProperty(facade, 'close', { value: () => {} });
        portFacades.set(token, facade);
      }
      return facade;
    };

    const revivePorts = (value) => {
      if (value === null || typeof value !== 'object') {
        return value;
      }
      if (
        typeof value.__tinybrowser_sw_port__ === 'string' &&
        Object.keys(value).length === 1
      ) {
        return portFacade(value.__tinybrowser_sw_port__);
      }
      if (Array.isArray(value)) {
        return value.map(revivePorts);
      }
      const out = {};
      for (const key of Object.keys(value)) {
        out[key] = revivePorts(value[key]);
      }
      return out;
    };

    class Clients {
      constructor() {
        throw new TypeError('Illegal constructor');
      }
      // https://w3c.github.io/ServiceWorker/#clients-matchall
      matchAll(options) {
        const opts = options === undefined || options === null ? {} : Object(options);
        const type = opts.type === undefined ? 'window' : String(opts.type);
        if (
          type !== 'window' &&
          type !== 'all' &&
          type !== 'worker' &&
          type !== 'sharedworker'
        ) {
          return Promise.reject(
            new TypeError(`Failed to execute 'matchAll' on 'Clients': invalid client type '${type}'`),
          );
        }
        const includeUncontrolled = Boolean(opts.includeUncontrolled);
        if (typeof host.__tbServiceWorkerClients !== 'function') {
          return Promise.resolve(Array.from(clientObjects.values()));
        }
        return Promise.resolve(
          host
            .__tbServiceWorkerClients(includeUncontrolled, type === 'all' ? null : type)
            .map((json) => clientOf(JSON.parse(json))),
        );
      }
      // https://w3c.github.io/ServiceWorker/#clients-claim-algorithm
      claim() {
        if (typeof host.__tbServiceWorkerClaim === 'function') {
          host.__tbServiceWorkerClaim();
        }
        return Promise.resolve();
      }
      get(id) {
        if (typeof host.__tbServiceWorkerClients !== 'function') {
          return Promise.resolve(clientObjects.get(String(id)));
        }
        const found = host
          .__tbServiceWorkerClients(true, null)
          .map((json) => clientOf(JSON.parse(json)))
          .find((candidate) => candidate.id === String(id));
        return Promise.resolve(found);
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
        if (installed && !activated) {
          return new Promise((resolve) => {
            skipWaitingResolvers.push(resolve);
          });
        }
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

    // https://w3c.github.io/ServiceWorker/#serviceworkerglobalscope-interface — the realm installs its own listeners on the global object, so the scope's events are dispatched on a target it owns.
    const target = new EventTarget();
    for (const method of ['addEventListener', 'removeEventListener', 'dispatchEvent']) {
      const dispatch = EventTarget.prototype[method];
      Object.defineProperty(globalThis, method, {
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
        installed = true;
        finish(event, 'install');
        return;
      }
      if (kind === 'Activate') {
        activated = true;
        applyRegistration(payload.registration);
        const event = new ActivateEvent('activate', { cancelable: false, bubbles: false });
        try {
          target.dispatchEvent(event);
        } catch (error) {
          event.__failed = true;
        }
        while (skipWaitingResolvers.length > 0) {
          skipWaitingResolvers.shift()();
        }
        finish(event, 'activate');
        return;
      }
      if (kind === 'Message') {
        const source = client(payload.client);
        const event = new ExtendableMessageEvent('message', {
          data: payload.data === '' ? undefined : revivePorts(JSON.parse(payload.data)),
          origin: new URL(payload.client.url).origin,
          source,
          ports: Object.freeze((payload.ports || []).map(portFacade)),
        });
        try {
          target.dispatchEvent(event);
        } catch (error) {

        }
        finish(event, 'message');
      }
    };
  }

  // https://w3c.github.io/ServiceWorker/#service-worker-client-concept — a dedicated or shared worker is a client from its first script.
  if (host.__tbIsServiceWorker !== true && typeof host.__tbServiceWorkerWorkerClient === 'function') {
    try {
      host.__tbServiceWorkerWorkerClient(
        host.__tbIsSharedWorker === true ? 'sharedworker' : 'worker',
        globalThis.location && globalThis.location.href
          ? globalThis.location.href
          : host.__tbWorkerURL,
      );
    } catch (error) {}
  }
})();
