import { __tbBrand } from '../bindings.js';
import {
  Boolean, Date, Map, Number, Object, Set, Symbol, TypeError, __tbApply, __tbDefineProperty,
} from '../primordials.js';

// https://w3c.github.io/geolocation/
{
  const navigatorObject = globalThis.navigator;
  const NavigatorCtor = globalThis.Navigator;
  const setTimeoutTask = globalThis.setTimeout;
  const dateNow = Date.now;
  const secureContext = host.__tbSecureContext === true;
  const geolocationBrand = host.slots('tinybrowser.Geolocation');
  const positionBrand = host.slots('tinybrowser.GeolocationPosition');
  const coordinatesBrand = host.slots('tinybrowser.GeolocationCoordinates');
  const errorBrand = host.slots('tinybrowser.GeolocationPositionError');
  const PERMISSION_DENIED = 1;
  const POSITION_UNAVAILABLE = 2;
  const TIMEOUT = 3;
  const UNSIGNED_LONG_MAX = 0xFFFFFFFF;

  const slotOf = (slot, receiver) => {
    const value = __tbBrand(receiver, slot);
    return value;
  };
  const illegalConstructor = () => {
    throw new TypeError('Illegal constructor');
  };
  const defineInterface = (name, ctor, members) => {
    ctor.prototype = Object.create(Object.prototype, {
      constructor: { value: ctor, writable: true, configurable: true },
    });
    for (const [member, descriptor] of members) {
      __tbDefineProperty(ctor.prototype, member, {
        ...descriptor, enumerable: true, configurable: true,
      });
    }
    __tbDefineProperty(ctor.prototype, Symbol.toStringTag, {
      value: name, writable: false, enumerable: false, configurable: true,
    });
  };
  const getter = (slot, key) => ({
    get() { return slotOf(slot, this)[key]; },
  });
  const method = (fn) => ({ value: fn, writable: true });

  // https://w3c.github.io/geolocation/#coordinates-interface
  function GeolocationCoordinates() { illegalConstructor(); }
  const coordinateFields = [
    'accuracy', 'latitude', 'longitude', 'altitude', 'altitudeAccuracy', 'heading', 'speed',
  ];
  defineInterface('GeolocationCoordinates', GeolocationCoordinates, [
    ...coordinateFields.map((field) => [field, getter(coordinatesBrand, field)]),
    // https://webidl.spec.whatwg.org/#default-tojson-steps
    ['toJSON', method(function toJSON() {
      const data = slotOf(coordinatesBrand, this);
      const result = {};
      for (const field of coordinateFields) result[field] = data[field];
      return result;
    })],
  ]);

  // https://w3c.github.io/geolocation/#position_interface
  function GeolocationPosition() { illegalConstructor(); }
  defineInterface('GeolocationPosition', GeolocationPosition, [
    ['coords', getter(positionBrand, 'coords')],
    ['timestamp', getter(positionBrand, 'timestamp')],
    // https://webidl.spec.whatwg.org/#default-tojson-steps
    ['toJSON', method(function toJSON() {
      const data = slotOf(positionBrand, this);
      return { coords: data.coords.toJSON(), timestamp: data.timestamp };
    })],
  ]);

  // https://w3c.github.io/geolocation/#position_error_interface
  function GeolocationPositionError() { illegalConstructor(); }
  defineInterface('GeolocationPositionError', GeolocationPositionError, [
    ['code', getter(errorBrand, 'code')],
    ['message', getter(errorBrand, 'message')],
  ]);
  for (const [name, value] of [
    ['PERMISSION_DENIED', PERMISSION_DENIED],
    ['POSITION_UNAVAILABLE', POSITION_UNAVAILABLE],
    ['TIMEOUT', TIMEOUT],
  ]) {
    __tbDefineProperty(GeolocationPositionError, name, { value, enumerable: true });
    __tbDefineProperty(GeolocationPositionError.prototype, name, { value, enumerable: true });
  }

  // https://w3c.github.io/geolocation/#dfn-a-new-geolocationposition
  const newPosition = (data) => {
    const coords = Object.create(GeolocationCoordinates.prototype);
    coordinatesBrand.set(coords, {
      accuracy: data.accuracy,
      latitude: data.latitude,
      longitude: data.longitude,
      altitude: data.altitude,
      altitudeAccuracy: data.altitudeAccuracy,
      heading: data.heading,
      speed: data.speed,
    });
    const position = Object.create(GeolocationPosition.prototype);
    positionBrand.set(position, { coords, timestamp: dateNow() });
    return position;
  };

  // https://w3c.github.io/geolocation/#dfn-call-back-with-error
  const callBackWithError = (callback, code) => {
    if (callback === null) return;
    setTimeoutTask(() => {
      const error = Object.create(GeolocationPositionError.prototype);
      errorBrand.set(error, { code, message: '' });
      __tbApply(callback, undefined, [error]);
    }, 0);
  };

  // https://webidl.spec.whatwg.org/#es-callback-function
  const callbackArgument = (value, nullable) => {
    if (nullable && value == null) return null;
    if (typeof value !== 'function') throw new TypeError('The callback provided is not a function.');
    return value;
  };
  // https://w3c.github.io/geolocation/#position_options_interface
  const positionOptions = (options) => {
    if (options != null && typeof options !== 'object' && typeof options !== 'function') {
      throw new TypeError('PositionOptions must be an object.');
    }
    const clamp = (value, fallback) => {
      if (value === undefined) return fallback;
      const number = Number(value);
      if (Number.isNaN(number)) return 0;
      return Math.min(Math.max(Math.round(number), 0), UNSIGNED_LONG_MAX);
    };
    return {
      enableHighAccuracy: options == null ? false : Boolean(options.enableHighAccuracy),
      timeout: clamp(options == null ? undefined : options.timeout, UNSIGNED_LONG_MAX),
      maximumAge: clamp(options == null ? undefined : options.maximumAge, 0),
    };
  };

  // https://w3c.github.io/geolocation/#dfn-acquire-a-position
  // https://w3c.github.io/webdriver-bidi/#set-emulated-position-data
  const acquirePosition = (state, successCallback, errorCallback, options, watchId) => {
    const emulated = host.__tbEmulation().geolocation;
    setTimeoutTask(() => {
      if (watchId !== undefined && !state.watchIDs.has(watchId)) return;
      if (emulated === null) {
        // https://w3c.github.io/geolocation/#dfn-acquire-a-position
        callBackWithError(errorCallback, options.timeout === 0 ? TIMEOUT : POSITION_UNAVAILABLE);
        return;
      }
      if (emulated.unavailable === true) {
        callBackWithError(errorCallback, POSITION_UNAVAILABLE);
        return;
      }
      __tbApply(successCallback, undefined, [newPosition(emulated)]);
    }, 0);
  };

  // https://w3c.github.io/geolocation/#dfn-request-a-position
  const requestPosition = (state, successCallback, errorCallback, options, watchId) => {
    // https://w3c.github.io/permissions/#dfn-request-permission-to-use — no permission store exists yet, so it is granted.
    // https://w3c.github.io/geolocation/#dfn-request-a-position
    if (!secureContext) {
      if (watchId !== undefined) state.watchIDs.delete(watchId);
      callBackWithError(errorCallback, PERMISSION_DENIED);
      return;
    }
    acquirePosition(state, successCallback, errorCallback, options, watchId);
    if (watchId === undefined) return;
    state.watchers.set(watchId, { successCallback, errorCallback, options, last: host.__tbEmulation().geolocation });
  };

  const documentFullyActive = host.__tbFullyActive;

  // https://w3c.github.io/geolocation/#geolocation_interface
  function Geolocation() { illegalConstructor(); }
  defineInterface('Geolocation', Geolocation, [
    // https://w3c.github.io/geolocation/#getcurrentposition-method
    ['getCurrentPosition', method(function getCurrentPosition(successCallback, errorCallback = null, options = undefined) {
      const state = slotOf(geolocationBrand, this);
      if (arguments.length < 1) throw new TypeError('getCurrentPosition: insufficient arguments');
      const success = callbackArgument(successCallback, false);
      const error = callbackArgument(errorCallback, true);
      const opts = positionOptions(options);
      if (!documentFullyActive()) {
        callBackWithError(error, POSITION_UNAVAILABLE);
        return;
      }
      requestPosition(state, success, error, opts, undefined);
    })],
    // https://w3c.github.io/geolocation/#watchposition-method
    ['watchPosition', method(function watchPosition(successCallback, errorCallback = null, options = undefined) {
      const state = slotOf(geolocationBrand, this);
      if (arguments.length < 1) throw new TypeError('watchPosition: insufficient arguments');
      const success = callbackArgument(successCallback, false);
      const error = callbackArgument(errorCallback, true);
      const opts = positionOptions(options);
      if (!documentFullyActive()) {
        callBackWithError(error, POSITION_UNAVAILABLE);
        return 0;
      }
      state.nextWatchId += 1;
      const watchId = state.nextWatchId;
      state.watchIDs.add(watchId);
      requestPosition(state, success, error, opts, watchId);
      return watchId;
    })],
    // https://w3c.github.io/geolocation/#clearwatch-method
    ['clearWatch', method(function clearWatch(watchId) {
      const state = slotOf(geolocationBrand, this);
      if (arguments.length < 1) throw new TypeError('clearWatch: insufficient arguments');
      const id = Number(watchId) | 0;
      state.watchIDs.delete(id);
      state.watchers.delete(id);
    })],
  ]);

  const geolocation = Object.create(Geolocation.prototype);
  const geolocationState = { watchIDs: new Set(), watchers: new Map(), nextWatchId: 0 };
  geolocationBrand.set(geolocation, geolocationState);

  const sameEmulation = (left, right) => {
    if (left === null || right === null) return left === right;
    if (left.unavailable === true || right.unavailable === true) {
      return left.unavailable === right.unavailable;
    }
    for (const field of coordinateFields) {
      if (left[field] !== right[field]) return false;
    }
    return true;
  };

  // https://w3c.github.io/geolocation/#dfn-request-a-position
  const previousEmulationChanged = host.__tbEmulationChanged;
  host.__tbEmulationChanged = () => {
    if (previousEmulationChanged !== undefined) previousEmulationChanged();
    const current = host.__tbEmulation().geolocation;
    for (const [watchId, watcher] of geolocationState.watchers) {
      if (sameEmulation(watcher.last, current)) continue;
      watcher.last = current;
      acquirePosition(geolocationState, watcher.successCallback, watcher.errorCallback, watcher.options, watchId);
    }
  };

  const geolocationGetter = function() {
    if (this !== navigatorObject) throw new TypeError('Illegal invocation');
    return geolocation;
  };
  __tbDefineProperty(geolocationGetter, 'name', {
    __proto__: null, value: 'get geolocation', configurable: true,
  });
  __tbDefineProperty(NavigatorCtor.prototype, 'geolocation', {
    __proto__: null, get: geolocationGetter, enumerable: true, configurable: true,
  });

  __tbDefineProperty(globalThis, 'Geolocation', {
    value: Geolocation, writable: true, configurable: true,
  });
  __tbDefineProperty(globalThis, 'GeolocationPositionError', {
    value: GeolocationPositionError, writable: true, configurable: true,
  });
  if (secureContext) {
    __tbDefineProperty(globalThis, 'GeolocationPosition', {
      value: GeolocationPosition, writable: true, configurable: true,
    });
    __tbDefineProperty(globalThis, 'GeolocationCoordinates', {
      value: GeolocationCoordinates, writable: true, configurable: true,
    });
  }
}
