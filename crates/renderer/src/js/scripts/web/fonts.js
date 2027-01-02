import { __tbBrand, __tbIDLTypedArrayTag } from '../bindings.js';
import {
  ArrayBuffer, Map, Object, Promise, Symbol, TypeError, Uint8Array, WeakMap, __tbApply, __tbArray,
  __tbArrayFrom, __tbConstruct, __tbDefineProperty, __tbIteratorSymbol, __tbObjectCreate,
  __tbStringCtor, __tbStringToLowerCase,
} from '../primordials.js';
import { __tbIsArrayBuffer } from './encoding.js';

// https://drafts.csswg.org/css-font-loading/#fontfaceset
const __tbFontFaceSlots = host.slots('tinybrowser.fontface');
const __tbFontSetSlots = new WeakMap();
const __tbCssFontFaces = new WeakMap();
const __tbCssFontFacesById = new Map();
const __tbCssFontFaceRegistry = typeof FinalizationRegistry === 'function'
  ? new FinalizationRegistry(id => { __tbCssFontFacesById.delete(id); })
  : null;
const __tbFontFaceSetToken = Symbol('FontFaceSet');
const __tbFontEvent = globalThis.Event;
const __tbFontEventTarget = globalThis.EventTarget;
const __tbFontDOMException = globalThis.DOMException;
const __tbFontDispatch = __tbFontEventTarget.prototype.dispatchEvent;
const __tbFontAddEventListener = __tbFontEventTarget.prototype.addEventListener;
const __tbFontRemoveEventListener = __tbFontEventTarget.prototype.removeEventListener;

// https://drafts.csswg.org/css-font-loading/#dictdef-fontfacedescriptors
// https://drafts.csswg.org/css-fonts-4/#font-face-rule
const __tbFontDescriptors = [
  { key: 'style', name: 'font-style', initial: 'normal' },
  { key: 'weight', name: 'font-weight', initial: 'normal' },
  { key: 'stretch', name: 'font-width', initial: 'normal' },
  { key: 'unicodeRange', name: 'unicode-range', initial: 'U+0-10FFFF' },
  { key: 'featureSettings', name: 'font-feature-settings', initial: 'normal' },
  { key: 'variationSettings', name: 'font-variation-settings', initial: 'normal' },
  { key: 'display', name: 'font-display', initial: 'auto' },
  { key: 'ascentOverride', name: 'ascent-override', initial: 'normal' },
  { key: 'descentOverride', name: 'descent-override', initial: 'normal' },
  { key: 'lineGapOverride', name: 'line-gap-override', initial: 'normal' },
  { key: 'sizeAdjust', name: 'size-adjust', initial: '100%' },
];

function __tbFontError(message, name) {
  return new __tbFontDOMException(message, name);
}

// https://drafts.csswg.org/css-font-loading/#fontface-interface
function __tbFontParseDescriptor(name, value) {
  const css = host.__tbFontDescriptor(name, __tbStringCtor(value));
  if (css === undefined || css === null) {
    throw __tbFontError(`invalid ${name}`, 'SyntaxError');
  }
  return css;
}

function __tbFontSetDescriptor(face, key, name, value) {
  const state = __tbFontFaceState(face);
  state[key] = __tbFontParseDescriptor(name, value);
  __tbFontFaceRefresh(face);
}

// https://webidl.spec.whatwg.org/#BufferSource
function __tbFontSourceBytes(source) {
  if (__tbIsArrayBuffer(source)) {
    return source.byteLength === 0 ? new Uint8Array(0) : new Uint8Array(source);
  }
  if (!ArrayBuffer.isView(source)) return null;
  if (__tbApply(__tbIDLTypedArrayTag, source, []) === 'Uint8Array') return source;
  return source.byteLength === 0
    ? new Uint8Array(0)
    : new Uint8Array(source.buffer, source.byteOffset, source.byteLength);
}

function __tbFontFaceInit(family, source, sources) {
  const state = {
    familyName: family[0],
    family: family[1],
    source,
    data: null,
    sources,
    status: 'unloaded',
    loadPromise: null,
    ruleId: 0,
    token: 0,
    attached: false,
    cssConnected: false,
  };
  for (let index = 0; index < __tbFontDescriptors.length; index++) {
    state[__tbFontDescriptors[index].key] = __tbFontDescriptors[index].initial;
  }
  state.loadedPromise = new Promise((resolve, reject) => {
    state.resolveLoaded = resolve;
    state.rejectLoaded = reject;
  });
  state.loadedPromise.catch(() => {});
  return state;
}

function __tbFontFaceState(face) {
  const state = __tbBrand(face, __tbFontFaceSlots);
  return state;
}

// https://drafts.csswg.org/css-font-loading/#font-face-load
function __tbFontDecode(state, source) {
  const data = host.__tbDecodeFont(source);
  if (data === undefined) return false;
  state.data = data;
  state.source = null;
  return true;
}

function __tbFontRegister(state) {
  return host.__tbRegisterFont(
    state.familyName, state.data, state.weight, state.style, state.stretch, state.unicodeRange,
  );
}

function __tbFontFaceRefresh(face) {
  const state = __tbFontFaceState(face);
  if (!state.attached || state.token === 0) return;
  face._unregister();
  face._register();
}

// https://drafts.csswg.org/css-font-loading/#fontface-interface
class FontFace {
  constructor(family, source, descriptors) {
    if (arguments.length < 2) {
      throw new TypeError('FontFace needs a family and a source');
    }
    const bytes = __tbFontSourceBytes(source);
    const text = bytes === null ? __tbStringCtor(source) : null;
    const init = descriptors === undefined || descriptors === null ? {} : descriptors;
    const state = __tbFontFaceInit(host.__tbFontScriptFamily(__tbStringCtor(family)), bytes, []);
    __tbFontFaceSlots.set(this, state);
    // https://drafts.csswg.org/css-font-loading/#font-face-constructor
    try {
      for (let index = 0; index < __tbFontDescriptors.length; index++) {
        const { key, name } = __tbFontDescriptors[index];
        // https://drafts.csswg.org/css-fonts-4/#font-width-prop
        const value = key === 'stretch' && init.width !== undefined ? init.width : init[key];
        if (value !== undefined) state[key] = __tbFontParseDescriptor(name, value);
      }
      if (text !== null) {
        state.sources = host.__tbFontSources(text, null);
        if (state.sources === null) throw __tbFontError('invalid src', 'SyntaxError');
      }
    } catch (error) {
      state.status = 'error';
      state.rejectLoaded(error);
    }
  }

  get family() { return __tbFontFaceState(this).family; }
  set family(value) {
    const state = __tbFontFaceState(this);
    const family = host.__tbFontScriptFamily(__tbStringCtor(value));
    state.familyName = family[0];
    state.family = family[1];
    __tbFontFaceRefresh(this);
  }

  get status() {
    return __tbFontFaceState(this).status;
  }

  get loaded() { return __tbFontFaceState(this).loadedPromise; }

  get weight() { return __tbFontFaceState(this).weight; }
  set weight(value) { __tbFontSetDescriptor(this, 'weight', 'font-weight', value); }

  get style() { return __tbFontFaceState(this).style; }
  set style(value) { __tbFontSetDescriptor(this, 'style', 'font-style', value); }

  get stretch() { return __tbFontFaceState(this).stretch; }
  set stretch(value) { __tbFontSetDescriptor(this, 'stretch', 'font-width', value); }

  get width() { return __tbFontFaceState(this).stretch; }
  set width(value) { __tbFontSetDescriptor(this, 'stretch', 'font-width', value); }

  get unicodeRange() { return __tbFontFaceState(this).unicodeRange; }
  set unicodeRange(value) { __tbFontSetDescriptor(this, 'unicodeRange', 'unicode-range', value); }

  get featureSettings() { return __tbFontFaceState(this).featureSettings; }
  set featureSettings(value) { __tbFontSetDescriptor(this, 'featureSettings', 'font-feature-settings', value); }

  get variationSettings() { return __tbFontFaceState(this).variationSettings; }
  set variationSettings(value) { __tbFontSetDescriptor(this, 'variationSettings', 'font-variation-settings', value); }

  get display() { return __tbFontFaceState(this).display; }
  set display(value) { __tbFontSetDescriptor(this, 'display', 'font-display', value); }

  get ascentOverride() { return __tbFontFaceState(this).ascentOverride; }
  set ascentOverride(value) { __tbFontSetDescriptor(this, 'ascentOverride', 'ascent-override', value); }

  get descentOverride() { return __tbFontFaceState(this).descentOverride; }
  set descentOverride(value) { __tbFontSetDescriptor(this, 'descentOverride', 'descent-override', value); }

  get lineGapOverride() { return __tbFontFaceState(this).lineGapOverride; }
  set lineGapOverride(value) { __tbFontSetDescriptor(this, 'lineGapOverride', 'line-gap-override', value); }

  get sizeAdjust() { return __tbFontFaceState(this).sizeAdjust; }
  set sizeAdjust(value) { __tbFontSetDescriptor(this, 'sizeAdjust', 'size-adjust', value); }

  load() {
    const state = __tbFontFaceState(this);
    if (state.loadPromise !== null) return state.loadPromise;
    if (state.status === 'loaded' || state.status === 'error') {
      return state.loadedPromise;
    }
    state.status = 'loading';
    // https://drafts.csswg.org/css-font-loading/#dom-fontfaceset-onloading
    __tbFontSetTrack(__tbFontFaceSet);
    if (state.source !== null) {
      if (!__tbFontDecode(state, state.source)) {
        this._fail(__tbFontError('invalid font data', 'SyntaxError'));
      } else {
        this._complete();
      }
      state.loadPromise = state.loadedPromise;
      return state.loadPromise;
    }
    // https://drafts.csswg.org/css-font-loading/#font-face-css-connection
    if (state.ruleId !== 0 && host.__tbFontFaceLoad(state.ruleId)) {
      state.loadPromise = state.loadedPromise;
      return state.loadPromise;
    }
    // https://drafts.csswg.org/css-fonts-4/#src-desc
    let chain = Promise.resolve(false);
    for (let index = 0; index < state.sources.length; index++) {
      const source = state.sources[index];
      chain = chain.then(done => {
        if (done) return true;
        if (source.local) {
          if (!host.__tbFontFamilyAvailable(source.value)) return false;
          this._complete();
          return state.status !== 'error';
        }
        return fetch(source.value, source.request)
          .then(response => {
            if (!response.ok) return false;
            return response.arrayBuffer();
          })
          .then(buffer => {
            if (buffer === false) return false;
            if (!__tbFontDecode(state, new Uint8Array(buffer))) return false;
            this._complete();
            return state.status !== 'error';
          }, () => false);
      });
    }
    state.loadPromise = chain.then(done => {
      if (!done) {
        throw __tbFontError('font source failed to load', 'NetworkError');
      }
      return this;
    }).catch(error => {
      this._fail(error);
      throw error;
    });
    return state.loadPromise;
  }

  _complete() {
    const state = __tbFontFaceState(this);
    if (state.status === 'error') return;
    if (state.attached && state.data !== null && state.token === 0) {
      const token = __tbFontRegister(state);
      if (token === 0) {
        this._fail(__tbFontError('font registration failed', 'NetworkError'));
        return;
      }
      state.token = token;
    }
    state.status = 'loaded';
    state.resolveLoaded(this);
    __tbFontSetTrack(__tbFontFaceSet);
  }

  _fail(error) {
    const state = __tbFontFaceState(this);
    if (state.status === 'error') return;
    state.status = 'error';
    state.rejectLoaded(error);
    __tbFontSetTrack(__tbFontFaceSet);
  }

  _register() {
    const state = __tbFontFaceState(this);
    if (!state.attached || state.token !== 0 || state.data === null) return;
    state.token = __tbFontRegister(state);
  }

  _unregister() {
    const state = __tbFontFaceState(this);
    if (state.token !== 0) {
      host.__tbUnregisterFont(state.token);
      state.token = 0;
    }
  }

  _attach() {
    const state = __tbFontFaceState(this);
    state.attached = true;
    this.load().then(
      () => this._register(),
      () => {},
    );
  }

  _detach() {
    const state = __tbFontFaceState(this);
    state.attached = false;
    this._unregister();
  }
}

globalThis.FontFace = FontFace;

// https://drafts.csswg.org/css-font-loading/#fontfacesetloadevent
class FontFaceSetLoadEvent extends __tbFontEvent {
  constructor(type, init) {
    if (arguments.length < 1) {
      throw new TypeError("Failed to construct 'FontFaceSetLoadEvent': 1 argument required, but only 0 present.");
    }
    init = init || {};
    const event = __tbConstruct(__tbFontEvent, [type, init], new.target);
    const faces = init.fontfaces === undefined ? [] : __tbArrayFrom(init.fontfaces);
    __tbDefineProperty(event, 'fontfaces', {
      value: faces, writable: false, enumerable: true, configurable: true,
    });
    return event;
  }
}
__tbDefineProperty(FontFaceSetLoadEvent.prototype, Symbol.toStringTag, {
  value: 'FontFaceSetLoadEvent', writable: false, enumerable: false, configurable: true,
});
globalThis.FontFaceSetLoadEvent = FontFaceSetLoadEvent;

function __tbFontFire(set, type, faces) {
  if (set === undefined) return;
  __tbApply(__tbFontDispatch, set, [new FontFaceSetLoadEvent(type, { fontfaces: faces })]);
}

function __tbFontCollectRules(list, output) {
  if (list === undefined || list === null) return;
  const length = list.length;
  for (let index = 0; index < length; index++) {
    const rule = list.item(index);
    if (rule === null || rule === undefined) continue;
    if (rule.type === 5 || (rule.constructor && rule.constructor.name === 'CSSFontFaceRule')) {
      output.push(rule);
      continue;
    }
    try {
      __tbFontCollectRules(rule.cssRules, output);
    } catch (error) {
    }
  }
}

// https://drafts.csswg.org/css-font-loading/#dom-fontface-status
function __tbFontSyncCss(face) {
  const state = __tbFontFaceState(face);
  if (!state.cssConnected || state.ruleId === 0 || state.status === 'loaded' || state.status === 'error') return;
  const status = host.__tbFontFaceStatus(state.ruleId);
  if (status === 'loading') {
    state.status = 'loading';
  } else if (status === 'loaded') {
    face._complete();
  } else if (status === 'error') {
    face._fail(__tbFontError('font source failed to load', 'NetworkError'));
  }
}

function __tbFontCssFaces() {
  const document = globalThis.document;
  if (document === undefined || document.styleSheets === undefined) return [];
  // https://drafts.csswg.org/css-font-loading/#fontfaceset-iteration
  const generation = host.__tb_sheet_generation();
  if (generation !== null && __tbFontFacesWalk.generation === generation) {
    const cached = __tbFontFacesWalk.faces;
    for (let index = 0; index < cached.length; index++) {
      __tbFontSyncCss(cached[index]);
    }
    return cached;
  }
  const output = [];
  const sheets = document.styleSheets;
  for (let index = 0; index < sheets.length; index++) {
    const sheet = sheets[index];
    if (sheet === null) continue;
    try {
      __tbFontCollectRules(sheet.cssRules, output);
    } catch (error) {
    }
  }
  const faces = [];
  for (let index = 0; index < output.length; index++) {
    const rule = output[index];
    let face = __tbCssFontFaces.get(rule);
    if (face === undefined) {
      face = __tbFontFromRule(rule);
    } else {
      __tbFontSyncCss(face);
    }
    faces.push(face);
  }
  __tbFontFacesWalk = { generation, faces };
  return faces;
}

let __tbFontFacesWalk = { generation: null, faces: [] };

// https://drafts.csswg.org/css-font-loading/#font-face-css-connection
function __tbFontFromRule(rule) {
  const read = name => __tbStringCtor(rule.style.getPropertyValue(name));
  const base = rule.parentStyleSheet === null ? null : rule.parentStyleSheet.href;
  const sources = host.__tbFontSources(read('src'), base);
  const family = host.__tbFontRuleFamily(read('font-family'));
  const state = __tbFontFaceInit(family || ['', ''], null, sources === null ? [] : sources);
  for (let index = 0; index < __tbFontDescriptors.length; index++) {
    const { key, name } = __tbFontDescriptors[index];
    const value = read(name);
    if (value !== '') state[key] = value;
  }
  state.cssConnected = true;
  const face = __tbObjectCreate(FontFace.prototype);
  __tbFontFaceSlots.set(face, state);
  __tbCssFontFaces.set(rule, face);
  // https://drafts.csswg.org/css-font-loading/#font-face-constructor
  // https://drafts.csswg.org/css-font-loading/#dom-fontface-status
  const address = host.__tbCssomRuleAddress(rule);
  if (address !== null) {
    const id = host.__tbFontFaceRuleId(address.sheetId, address.path);
    if (id >= 1) {
      state.ruleId = id;
      __tbCssFontFacesById.set(id, typeof WeakRef === 'function'
        ? new WeakRef(face)
        : { deref: () => face });
      if (__tbCssFontFaceRegistry !== null) __tbCssFontFaceRegistry.register(face, id);
      const status = host.__tbFontFaceStatus(id);
      if (status === 'loading') {
        state.status = 'loading';
      } else if (status === 'loaded') {
        face._complete();
      } else if (status === 'error') {
        face._fail(__tbFontError('font source failed to load', 'NetworkError'));
      }
    }
  }
  return face;
}

// https://drafts.csswg.org/css-fonts-4/#src-desc
// https://drafts.csswg.org/css-font-loading/#dom-fontface-status
host.__tbFontFaceSettled = function (id, loaded) {
  const reference = __tbCssFontFacesById.get(id);
  const face = reference === undefined ? undefined : reference.deref();
  if (face === undefined) {
    __tbCssFontFacesById.delete(id);
    return;
  }
  const state = __tbFontFaceState(face);
  if (state.status === 'loaded' || state.status === 'error') return;
  if (loaded) {
    face._complete();
  } else {
    face._fail(__tbFontError('font source failed to load', 'NetworkError'));
  }
  __tbFontSetTrack(__tbFontFaceSet);
};

// https://drafts.csswg.org/css-font-loading/#fontfaceset-pending-on-the-environment
host.__tbFontFaceRecheck = function () {
  const state = __tbFontSetState(__tbFontFaceSet);
  if (state.phase === 'idle') return;
  __tbFontSetTrack(__tbFontFaceSet);
};

function __tbFontSetState(set) {
  const state = __tbBrand(set, __tbFontSetSlots);
  return state;
}

function __tbFontSetAll(set) {
  const state = __tbFontSetState(set);
  const css = __tbFontCssFaces();
  const all = [];
  for (let index = 0; index < css.length; index++) all.push(css[index]);
  for (let index = 0; index < state.faces.length; index++) all.push(state.faces[index]);
  return all;
}

// https://drafts.csswg.org/css-font-loading/#fontfaceset-pending-on-the-environment
function __tbFontPending() {
  return typeof host.__tbFontFacePending === 'function'
    ? host.__tbFontFacePending()
    : false;
}

// https://drafts.csswg.org/css-font-loading/#fontfaceset-pending-on-the-environment
function __tbFontLayout() {
  if (typeof host.__tbFontFaceLayout === 'function') {
    host.__tbFontFaceLayout();
  }
}

function __tbFontSetNewReady(state) {
  state.ready = new Promise(resolve => { state.resolveReady = resolve; });
  state.readyPending = true;
}

function __tbFontSetFinish(set, state) {
  const failed = __tbArray.filter(
    state.loadingFaces, face => __tbFontFaceState(face).status === 'error');
  const done = __tbArray.filter(
    state.loadingFaces, face => __tbFontFaceState(face).status === 'loaded');
  if (failed.length !== 0) {
    __tbFontFire(set, 'loadingerror', failed);
  } else if (done.length !== 0) {
    __tbFontFire(set, 'loadingdone', done);
  }
  state.loadingFaces = [];
  if (state.readyPending) {
    const resolve = state.resolveReady;
    state.readyPending = false;
    state.resolveReady = null;
    resolve(set);
  }
}

// https://drafts.csswg.org/css-font-loading/#font-face-set-ready
// https://drafts.csswg.org/css-font-loading/#dom-fontfaceset-onloading
// https://drafts.csswg.org/css-font-loading/#fontfaceset-pending-on-the-environment
function __tbFontSetTrack(set) {
  const state = __tbFontSetState(set);
  const all = __tbFontSetAll(set);
  const loading = [];
  for (let index = 0; index < all.length; index++) {
    if (__tbFontFaceState(all[index]).status === 'loading') {
      loading.push(all[index]);
    }
  }
  if (loading.length !== 0) {
    const entering = state.phase !== 'loading';
    const fireLoading = entering
      && !(state.phase === 'stuck' && state.loadingFaces.length !== 0);
    state.phase = 'loading';
    for (let index = 0; index < loading.length; index++) {
      if (__tbArray.indexOf(state.loadingFaces, loading[index]) === -1) {
        state.loadingFaces.push(loading[index]);
      }
    }
    if (!state.readyPending) __tbFontSetNewReady(state);
    if (fireLoading) {
      __tbFontFire(set, 'loading', state.loadingFaces.slice());
    }
    return;
  }
  if (state.phase === 'idle') {
    if (__tbFontPending()) {
      state.phase = 'stuck';
      state.loadingFaces = [];
      if (!state.readyPending) __tbFontSetNewReady(state);
    }
    return;
  }
  if (__tbFontPending()) {
    state.phase = 'stuck';
    return;
  }
  state.phase = 'idle';
  __tbFontSetFinish(set, state);
}

// https://drafts.csswg.org/css-font-loading/#find-the-matching-font-faces
function __tbFontFamilies(font) {
  const families = host.__tbFontRequestedFamilies(__tbStringCtor(font));
  if (families === null) throw __tbFontError('invalid font', 'SyntaxError');
  return families;
}

// https://drafts.csswg.org/css-fonts-4/#font-family-casing
function __tbFontMatches(face, families) {
  const name = __tbApply(__tbStringToLowerCase, __tbFontFaceState(face).familyName, []);
  return __tbArray.some(families, family => !family.generic
    && __tbApply(__tbStringToLowerCase, family.name, []) === name);
}

// https://drafts.csswg.org/css-font-loading/#fontfaceset
class FontFaceSet extends __tbFontEventTarget {
  constructor(token) {
    if (token !== __tbFontFaceSetToken) {
      throw new TypeError('Illegal constructor');
    }
    super();
    __tbFontSetSlots.set(this, {
      faces: [],
      phase: 'idle',
      ready: Promise.resolve(this),
      readyPending: false,
      resolveReady: null,
      loadingFaces: [],
    });
  }

  get size() {
    return __tbFontSetAll(this).length;
  }

  get status() {
    __tbFontLayout();
    const all = __tbFontSetAll(this);
    for (let index = 0; index < all.length; index++) {
      if (all[index].status === 'loading') return 'loading';
    }
    return 'loaded';
  }

  get ready() {
    const state = __tbFontSetState(this);
    __tbFontLayout();
    __tbFontSetTrack(this);
    return state.ready;
  }

  has(face) {
    __tbFontFaceState(face);
    const state = __tbFontSetState(this);
    if (__tbArray.indexOf(state.faces, face) !== -1) return true;
    return __tbArray.indexOf(__tbFontCssFaces(), face) !== -1;
  }

  add(face) {
    const faceState = __tbFontFaceState(face);
    const state = __tbFontSetState(this);
    if (faceState.cssConnected) return this;
    if (__tbArray.indexOf(state.faces, face) !== -1) return this;
    state.faces.push(face);
    face._attach();
    __tbFontSetTrack(this);
    return this;
  }

  delete(face) {
    __tbFontFaceState(face);
    const state = __tbFontSetState(this);
    const index = __tbArray.indexOf(state.faces, face);
    if (index === -1) return false;
    __tbArray.remove(state.faces, index);
    face._detach();
    __tbFontSetTrack(this);
    return true;
  }

  clear() {
    const state = __tbFontSetState(this);
    const faces = state.faces;
    state.faces = [];
    for (let index = 0; index < faces.length; index++) faces[index]._detach();
    __tbFontSetTrack(this);
  }

  forEach(callback, thisArg) {
    if (typeof callback !== 'function') throw new TypeError('callback is not a function');
    const all = __tbFontSetAll(this);
    for (let index = 0; index < all.length; index++) {
      __tbApply(callback, thisArg, [all[index], all[index], this]);
    }
  }

  keys() {
    return this.values();
  }

  values() {
    const all = __tbFontSetAll(this);
    let index = 0;
    return {
      next() {
        if (index >= all.length) return { value: undefined, done: true };
        return { value: all[index++], done: false };
      },
      [__tbIteratorSymbol]() { return this; },
    };
  }

  entries() {
    const all = __tbFontSetAll(this);
    let index = 0;
    return {
      next() {
        if (index >= all.length) return { value: undefined, done: true };
        const face = all[index++];
        return { value: [face, face], done: false };
      },
      [__tbIteratorSymbol]() { return this; },
    };
  }

  [__tbIteratorSymbol]() {
    return this.values();
  }

  // https://drafts.csswg.org/css-font-loading/#font-face-set-check
  check(font, _text) {
    const families = __tbFontFamilies(font);
    return !__tbArray.some(
      __tbFontSetAll(this),
      face => __tbFontMatches(face, families) && face.status !== 'loaded',
    );
  }

  load(font, _text) {
    return new Promise((resolve, reject) => {
      let families;
      try {
        families = __tbFontFamilies(font);
      } catch (error) {
        reject(error);
        return;
      }
      const all = __tbFontSetAll(this);
      const matched = [];
      for (let index = 0; index < all.length; index++) {
        if (!__tbFontMatches(all[index], families)) continue;
        if (__tbArray.indexOf(matched, all[index]) === -1) matched.push(all[index]);
      }
      if (matched.length === 0) {
        resolve([]);
        return;
      }
      Promise.all(__tbArray.map(matched, face => face.load())).then(
        () => resolve(matched),
        error => reject(error),
      );
    });
  }
}
__tbDefineProperty(FontFaceSet.prototype, Symbol.toStringTag, {
  value: 'FontFaceSet', writable: false, enumerable: false, configurable: true,
});
globalThis.FontFaceSet = FontFaceSet;

const __tbFontFaceSet = new FontFaceSet(__tbFontFaceSetToken);

function __tbFontSetOnEvent(name) {
  __tbDefineProperty(FontFaceSet.prototype, name, {
    get() {
      const state = __tbFontSetState(this);
      return state[name] || null;
    },
    set(value) {
      const state = __tbFontSetState(this);
      if (value !== null && typeof value !== 'function') {
        throw new TypeError('event handler must be a function');
      }
      const type = name.slice(2);
      if (state[name]) {
        __tbApply(__tbFontRemoveEventListener, this, [type, state[name]]);
      }
      state[name] = value;
      if (value) {
        __tbApply(__tbFontAddEventListener, this, [type, value]);
      }
    },
    enumerable: true,
    configurable: true,
  });
}
__tbFontSetOnEvent('onloading');
__tbFontSetOnEvent('onloadingdone');
__tbFontSetOnEvent('onloadingerror');

if (globalThis.Document !== undefined) {
  // https://drafts.csswg.org/css-font-loading/#font-source
  Object.defineProperty(globalThis.Document.prototype, 'fonts', {
    configurable: true,
    enumerable: true,
    get() {
      return __tbFontFaceSet;
    },
  });
}
