import {
  __tbBrand, __tbDefineEnumerableMembers, __tbDefineInterface, __tbDefineMember, __tbDefineMethod,
  __tbHasBrand, __tbIDLDictionary, __tbIDLDouble, __tbIDLEnum, __tbIDLRestrictedDouble,
  __tbIDLSequence, __tbIDLString,
} from '../bindings.js';
import {
  Boolean, Object, Promise, Symbol, TypeError, __tbApply, __tbArray, __tbAsciiLower,
  __tbDefineProperty, __tbFreeze, __tbGetOwnPropertyDescriptor, __tbMath, __tbMathFloor, __tbMaxSafeInteger, __tbNumberIsNaN,
  __tbObjectCreate, __tbObjectKeys, __tbPrivateArray, __tbPrivateSet, __tbPromiseThen,
  __tbStringIncludes, __tbStringStartsWith,
} from '../primordials.js';
import {
  Document, Element, Node, ShadowRoot, __tbDOMException, __tbEventConstructor,
  __tbEventTargetConstructor,
} from './constructors.js';
import { __tbSetTimeout } from './timers.js';

// https://drafts.csswg.org/web-animations-1/
const timelines = host.slots('tinybrowser.AnimationTimeline');
const documentTimelines = host.slots('tinybrowser.Document.timeline');
const animations = host.slots('tinybrowser.Animation');
const effects = host.slots('tinybrowser.AnimationEffect');
const playbackEvents = host.slots('tinybrowser.AnimationPlaybackEvent');
// https://drafts.csswg.org/web-animations-1/#associated-with-a-target — the slots are shared between realms, so a document also finds the animations another window started on its elements.
const animationsOfTarget = host.slots('tinybrowser.Element.animations');

const illegalConstructor = () => {
  throw new TypeError('Illegal constructor');
};
const requireArguments = (count, needed, name) => {
  if (count < needed) throw new TypeError(`${name} requires ${needed} argument(s)`);
};
const invalidState = message => new __tbDOMException(message, 'InvalidStateError');
const describe = (constructor, name) => {
  __tbDefineEnumerableMembers(constructor.prototype);
  __tbDefineProperty(constructor.prototype, Symbol.toStringTag, {
    __proto__: null, value: name, configurable: true,
  });
};
// https://tc39.es/ecma262/#sec-speciesconstructor — an own `constructor` keeps the page's Promise.prototype.constructor out.
const settled = __tbDefineProperty(new Promise(resolve => resolve()), 'constructor', {
  __proto__: null, value: undefined,
});
const queueMicrotask = steps => {
  __tbApply(__tbPromiseThen, settled, [steps]);
};
const nodeType = __tbGetOwnPropertyDescriptor(Node.prototype, 'nodeType').get;
const getRootNode = Node.prototype.getRootNode;
const ownerDocument = __tbGetOwnPropertyDescriptor(Node.prototype, 'ownerDocument').get;
const contains = Node.prototype.contains;
const setAttribute = Element.prototype.setAttribute;
const toElement = value => {
  if (__tbApply(nodeType, value, []) !== 1) throw new TypeError('value is not an Element');
  return value;
};
const toNullable = convert => value =>
  (value === null || value === undefined ? null : convert(value));

// https://drafts.csswg.org/web-animations-1/#timelines
const toNullableTime = toNullable(__tbIDLRestrictedDouble);
const timelineTime = timeline =>
  (timeline === null || !timelines.get(timeline).active ? null : timelines.get(timeline).now());

class AnimationTimeline {
  constructor() { illegalConstructor(); }
  // https://drafts.csswg.org/web-animations-1/#dom-animationtimeline-currenttime
  get currentTime() {
    const timeline = __tbBrand(this, timelines);
    if (!timeline.active) return null;
    host.__tb_request_animation_update();
    return timeline.now();
  }
}

// https://drafts.csswg.org/web-animations-1/#document-timelines
const initializeTimeline = (timeline, originTime, active) => {
  timelines.set(timeline, {
    __proto__: null, active, originTime, now: () => host.__tb_animation_frame_time() - originTime,
  });
  return timeline;
};
class DocumentTimeline extends AnimationTimeline {
  constructor(options = undefined) {
    const { originTime = 0 } = __tbIDLDictionary(options, [['originTime', __tbIDLRestrictedDouble]]);
    const timeline = __tbObjectCreate(new.target.prototype);
    return initializeTimeline(timeline, originTime, true);
  }
}
// https://drafts.csswg.org/web-animations-1/#dom-document-timeline — a document without a browsing context has an inactive timeline.
const timelineOf = document => {
  let timeline = documentTimelines.get(document);
  if (timeline === undefined) {
    timeline = initializeTimeline(
      __tbObjectCreate(DocumentTimeline.prototype), 0, document === host.__tb_associated_document(),
    );
    documentTimelines.set(document, timeline);
  }
  return timeline;
};
const toTimeline = value => {
  if (!__tbHasBrand(value, timelines)) throw new TypeError('value is not an AnimationTimeline');
  return value;
};

// https://drafts.csswg.org/web-animations-1/#the-effecttiming-dictionaries
const FILL_MODES = ['none', 'forwards', 'backwards', 'both', 'auto'];
const DIRECTIONS = ['normal', 'reverse', 'alternate', 'alternate-reverse'];
const COMPOSITES = ['replace', 'add', 'accumulate'];
// https://drafts.csswg.org/web-animations-2/#the-iterationcompositeoperation-enumeration
const ITERATION_COMPOSITES = ['replace', 'accumulate'];
const KEYFRAME_COMPOSITES = ['replace', 'add', 'accumulate', 'auto'];
const toComposite = value => __tbIDLEnum(value, COMPOSITES);
const toIterationComposite = value => __tbIDLEnum(value, ITERATION_COMPOSITES);
const toKeyframeComposite = value => __tbIDLEnum(value, KEYFRAME_COMPOSITES);
const TIMING_MEMBERS = [
  ['delay', __tbIDLRestrictedDouble],
  ['direction', value => __tbIDLEnum(value, DIRECTIONS)],
  ['duration', value => (typeof value === 'number' ? value : __tbIDLString(value))],
  ['easing', __tbIDLString],
  ['endDelay', __tbIDLRestrictedDouble],
  ['fill', value => __tbIDLEnum(value, FILL_MODES)],
  ['iterationStart', __tbIDLRestrictedDouble],
  ['iterations', __tbIDLDouble],
];
const toPseudoElement = toNullable(__tbIDLString);
const EFFECT_MEMBERS = __tbArray.concat(
  TIMING_MEMBERS,
  [
    ['composite', toComposite],
    ['iterationComposite', toIterationComposite],
    ['pseudoElement', toPseudoElement],
  ],
);
// https://drafts.csswg.org/scroll-animations-1/#dictdef-timelinerangeoffset — no CSSNumericValue exists without CSS Typed OM, so no value can be an offset.
const RANGE_OFFSET_MEMBERS = [
  ['offset', () => { throw new TypeError('offset is not a CSSNumericValue'); }],
  ['rangeName', toNullable(__tbIDLString)],
];
// https://drafts.csswg.org/scroll-animations-1/#dom-keyframeanimationoptions-rangestart — a range has no effect on the monotonic timelines that exist here.
const toAnimationRange = value => {
  let range;
  if (value === null || typeof value === 'object' || typeof value === 'function') {
    const { rangeName = null } = __tbIDLDictionary(value, RANGE_OFFSET_MEMBERS);
    if (rangeName === null) return value;
    range = `${rangeName} 0px`;
  } else {
    range = __tbIDLString(value);
  }
  if (!host.__tb_is_animation_range(range)) throw new TypeError(`Invalid animation range: ${range}`);
  return value;
};
const ANIMATE_MEMBERS = __tbArray.concat(
  EFFECT_MEMBERS,
  [
    ['id', __tbIDLString],
    ['rangeEnd', toAnimationRange],
    ['rangeStart', toAnimationRange],
    ['timeline', toNullable(toTimeline)],
  ],
);
const toEffectOptions = (value, members) => {
  if (value === undefined || value === null || typeof value === 'object' || typeof value === 'function') {
    return __tbIDLDictionary(value, members);
  }
  return { __proto__: null, duration: __tbIDLDouble(value) };
};

// https://drafts.csswg.org/css-easing-2/#serialization — a control point outside the float range serializes to a value that does not parse again, so the author's text stays for the calculation.
const parseEasing = source => {
  const css = host.__tb_parse_easing(source);
  if (css === null || css === undefined) throw new TypeError(`Invalid easing: ${source}`);
  return __tbFreeze({ __proto__: null, css, source });
};
const LINEAR = __tbFreeze({ __proto__: null, css: 'linear', source: 'linear' });
// https://drafts.csswg.org/web-animations-1/#updating-animationeffect-timing
const updateTiming = (timing, input) => {
  if (input.iterationStart < 0) throw new TypeError('iterationStart must not be negative');
  if (__tbNumberIsNaN(input.iterations) || input.iterations < 0) {
    throw new TypeError('iterations must not be negative or NaN');
  }
  const { duration } = input;
  if (typeof duration === 'number' ? __tbNumberIsNaN(duration) || duration < 0
    : duration !== undefined && duration !== 'auto') {
    throw new TypeError('duration must be "auto" or a non-negative number');
  }
  const easing = input.easing === undefined ? undefined : parseEasing(input.easing);
  for (let index = 0; index < TIMING_MEMBERS.length; index++) {
    const name = TIMING_MEMBERS[index][0];
    if (input[name] !== undefined) timing[name] = input[name];
  }
  if (easing !== undefined) timing.easing = easing;
};
const defaultTiming = () => ({
  __proto__: null,
  delay: 0,
  direction: 'normal',
  duration: 'auto',
  easing: LINEAR,
  endDelay: 0,
  fill: 'auto',
  iterationStart: 0,
  iterations: 1,
});

const max = (left, right) => (left > right ? left : right);
const min = (left, right) => (left < right ? left : right);
const fraction = value => value - __tbMathFloor(value);

// https://drafts.csswg.org/web-animations-1/#timing-model
const iterationDuration = timing => (timing.duration === 'auto' ? 0 : timing.duration);
// https://drafts.csswg.org/web-animations-1/#calculating-the-active-duration
const activeDuration = timing => {
  const duration = iterationDuration(timing);
  return duration === 0 || timing.iterations === 0 ? 0 : duration * timing.iterations;
};
// https://drafts.csswg.org/web-animations-1/#end-time
const endTime = timing => max(timing.delay + activeDuration(timing) + timing.endDelay, 0);

// https://drafts.csswg.org/web-animations-1/#animation-effect-phases-and-states
const beforeActiveBoundary = timing => max(min(timing.delay, endTime(timing)), 0);
const activeAfterBoundary = timing =>
  max(min(timing.delay + activeDuration(timing), endTime(timing)), 0);
const phaseOf = (timing, localTime, backwards) => {
  if (localTime === null) return 'idle';
  const beforeActive = beforeActiveBoundary(timing);
  if (localTime < beforeActive || (backwards && localTime === beforeActive)) return 'before';
  const activeAfter = activeAfterBoundary(timing);
  if (localTime > activeAfter || (!backwards && localTime === activeAfter)) return 'after';
  return 'active';
};
// https://drafts.csswg.org/web-animations-1/#calculating-the-active-time
const activeTime = (timing, localTime, phase) => {
  const { fill } = timing;
  if (phase === 'before') {
    return fill === 'backwards' || fill === 'both' ? max(localTime - timing.delay, 0) : null;
  }
  if (phase === 'active') return localTime - timing.delay;
  if (phase === 'after') {
    return fill === 'forwards' || fill === 'both'
      ? max(min(localTime - timing.delay, activeDuration(timing)), 0)
      : null;
  }
  return null;
};
// https://drafts.csswg.org/web-animations-1/#core-animation-effect-calculations
const NOT_IN_EFFECT = {
  __proto__: null, progress: null, currentIteration: null, before: false,
};
const computeProgress = (timing, localTime, backwards) => {
  const phase = phaseOf(timing, localTime, backwards);
  const active = activeTime(timing, localTime, phase);
  if (active === null) return NOT_IN_EFFECT;
  const duration = iterationDuration(timing);
  // https://drafts.csswg.org/web-animations-1/#calculating-the-overall-progress
  let overall = timing.iterationStart;
  if (duration !== 0) overall += active / duration;
  else if (phase !== 'before') overall += timing.iterations;
  // https://drafts.csswg.org/web-animations-1/#calculating-the-simple-iteration-progress
  let simple = fraction(overall === Infinity ? timing.iterationStart : overall);
  if (simple === 0 && phase !== 'before' && active === activeDuration(timing) &&
      timing.iterations !== 0) {
    simple = 1;
  }
  // https://drafts.csswg.org/web-animations-1/#calculating-the-current-iteration
  let currentIteration = __tbMathFloor(overall);
  if (phase === 'after' && timing.iterations === Infinity) currentIteration = Infinity;
  else if (simple === 1) currentIteration -= 1;
  // https://drafts.csswg.org/web-animations-1/#calculating-the-directed-progress
  let forwards = timing.direction === 'normal';
  if (timing.direction !== 'normal' && timing.direction !== 'reverse') {
    const iteration = currentIteration + (timing.direction === 'alternate-reverse' ? 1 : 0);
    forwards = iteration === Infinity || iteration % 2 === 0;
  }
  const directed = forwards ? simple : 1 - simple;
  // https://drafts.csswg.org/web-animations-1/#calculating-the-transformed-progress
  const before = (phase === 'before' && forwards) || (phase === 'after' && !forwards);
  const progress = timing.easing.css === 'linear'
    ? directed
    : host.__tb_ease(timing.easing.source, directed, before);
  return { __proto__: null, progress, currentIteration, before };
};

// https://drafts.csswg.org/web-animations-1/#the-animationeffect-interface
const localTimeOf = effect =>
  (effect.animation === null ? null : currentTimeOf(effect.animation));
const isBackwards = effect => effect.animation !== null && effect.animation.playbackRate < 0;
const effectProgress = effect =>
  computeProgress(effect.timing, localTimeOf(effect), isBackwards(effect));
const effectChanged = effect => {
  if (effect.animation === null) return;
  updateFinishedState(effect.animation, false, false);
  synchronize(effect.animation);
};

class AnimationEffect {
  constructor() { illegalConstructor(); }
  // https://drafts.csswg.org/web-animations-1/#dom-animationeffect-gettiming
  getTiming() {
    const { timing } = __tbBrand(this, effects);
    return {
      delay: timing.delay,
      direction: timing.direction,
      duration: timing.duration,
      easing: timing.easing.css,
      endDelay: timing.endDelay,
      fill: timing.fill,
      iterationStart: timing.iterationStart,
      iterations: timing.iterations,
    };
  }
  // https://drafts.csswg.org/web-animations-1/#dom-animationeffect-getcomputedtiming
  // https://drafts.csswg.org/web-animations-2/#start-time — an effect without a parent group starts at zero.
  getComputedTiming() {
    const effect = __tbBrand(this, effects);
    const { timing } = effect;
    const { progress, currentIteration } = effectProgress(effect);
    return {
      delay: timing.delay,
      direction: timing.direction,
      duration: iterationDuration(timing),
      easing: timing.easing.css,
      endDelay: timing.endDelay,
      fill: timing.fill === 'auto' ? 'none' : timing.fill,
      iterationStart: timing.iterationStart,
      iterations: timing.iterations,
      startTime: 0,
      activeDuration: activeDuration(timing),
      currentIteration,
      endTime: endTime(timing),
      localTime: localTimeOf(effect),
      progress,
    };
  }
  // https://drafts.csswg.org/web-animations-1/#dom-animationeffect-updatetiming
  updateTiming(timing = undefined) {
    const effect = __tbBrand(this, effects);
    updateTiming(effect.timing, __tbIDLDictionary(timing, TIMING_MEMBERS));
    effectChanged(effect);
  }
}

// https://drafts.csswg.org/web-animations-1/#idl-attribute-name-to-animation-property-name
const startsWith = (string, prefix) => __tbApply(__tbStringStartsWith, string, [prefix]);
const animationProperty = attribute => {
  if (startsWith(attribute, '--')) return attribute;
  if (attribute === 'cssFloat') return 'float';
  if (attribute === 'cssOffset') return 'offset';
  if (attribute === 'float' || attribute === 'offset') return null;
  let property = '';
  for (let index = 0; index < attribute.length; index++) {
    const letter = attribute[index];
    if (letter === '-') return null;
    property += letter >= 'A' && letter <= 'Z' ? '-' + __tbAsciiLower(letter) : letter;
  }
  return startsWith(property, 'webkit-') ? '-' + property : property;
};
const byCodeUnits = (left, right) => (left < right ? -1 : left > right ? 1 : 0);
// https://drafts.csswg.org/web-animations-1/#process-a-keyframe-like-object
const isIterable = value =>
  value !== null && typeof value === 'object' && value[Symbol.iterator] !== undefined &&
  value[Symbol.iterator] !== null;
const toOneOrList = convert => value =>
  (isIterable(value) ? __tbIDLSequence(value, convert) : [convert(value)]);
const toKeyframeOffset = toNullable(__tbIDLRestrictedDouble);
const KEYFRAME_MEMBERS = [
  ['composite', toKeyframeComposite], ['easing', __tbIDLString], ['offset', toKeyframeOffset],
];
const LIST_MEMBERS = [
  ['composite', toOneOrList(toKeyframeComposite)],
  ['easing', toOneOrList(__tbIDLString)],
  ['offset', toOneOrList(toKeyframeOffset)],
];
const readKeyframe = (input, members, convert) => {
  const base = __tbIDLDictionary(input, members);
  const attributes = [];
  const names = __tbObjectKeys(Object(input));
  for (let index = 0; index < names.length; index++) {
    const property = animationProperty(names[index]);
    if (property !== null && host.__tb_property_animatable(property)) {
      __tbArray.push(attributes, { __proto__: null, attribute: names[index], property });
    }
  }
  __tbArray.sort(attributes, (left, right) => byCodeUnits(left.attribute, right.attribute));
  const properties = [];
  for (let index = 0; index < attributes.length; index++) {
    const { attribute, property } = attributes[index];
    __tbArray.push(properties, {
      __proto__: null, attribute, property, value: convert(input[attribute]),
    });
  }
  return { __proto__: null, base, properties };
};

// https://drafts.csswg.org/web-animations-1/#compute-missing-keyframe-offsets
const computeOffsets = keyframes => {
  const last = keyframes.length - 1;
  if (last < 0) return;
  for (let index = 0; index <= last; index++) {
    keyframes[index].computedOffset = keyframes[index].offset;
  }
  if (last > 0 && keyframes[0].computedOffset === null) keyframes[0].computedOffset = 0;
  if (keyframes[last].computedOffset === null) keyframes[last].computedOffset = 1;
  let previous = 0;
  for (let index = 1; index <= last; index++) {
    const end = keyframes[index].computedOffset;
    if (end === null) continue;
    const start = keyframes[previous].computedOffset;
    const step = (end - start) / (index - previous);
    for (let missing = previous + 1; missing < index; missing++) {
      keyframes[missing].computedOffset = start + step * (missing - previous);
    }
    previous = index;
  }
};
const makeKeyframe = (offset, easing, composite, properties) => ({
  __proto__: null, offset, computedOffset: null, easing, composite, properties,
});

// https://drafts.csswg.org/web-animations-1/#processing-a-keyframes-argument
const sequencedKeyframes = input => __tbIDLSequence(input, item => {
  if (item !== undefined && item !== null && typeof item !== 'object' && typeof item !== 'function') {
    throw new TypeError('a keyframe must be an object');
  }
  const { base, properties } = readKeyframe(item ?? {}, KEYFRAME_MEMBERS, __tbIDLString);
  const { offset = null, easing = 'linear', composite = 'auto' } = base;
  return makeKeyframe(offset, easing, composite, properties);
});
const indexedKeyframes = input => {
  const { base, properties } = readKeyframe(input, LIST_MEMBERS, toOneOrList(__tbIDLString));
  const keyframes = [];
  for (let index = 0; index < properties.length; index++) {
    const { attribute, property, value: values } = properties[index];
    for (let step = 0; step < values.length; step++) {
      const offset = values.length === 1 ? 1 : step / (values.length - 1);
      let keyframe;
      for (let other = 0; other < keyframes.length; other++) {
        if (keyframes[other].computedOffset === offset) keyframe = keyframes[other];
      }
      if (keyframe === undefined) {
        keyframe = makeKeyframe(null, 'linear', 'auto', []);
        keyframe.computedOffset = offset;
        __tbArray.push(keyframes, keyframe);
      }
      __tbArray.push(keyframe.properties, {
        __proto__: null, attribute, property, value: values[step],
      });
    }
  }
  __tbArray.sort(keyframes, (left, right) => left.computedOffset - right.computedOffset);
  const { offset: offsets = [], easing: easings = [], composite: composites = [] } = base;
  for (let index = 0; index < keyframes.length; index++) {
    const keyframe = keyframes[index];
    if (index < offsets.length) keyframe.offset = offsets[index];
    if (easings.length > 0) keyframe.easing = easings[index % easings.length];
    if (composites.length > 0) keyframe.composite = composites[index % composites.length];
  }
  for (let index = keyframes.length; index < easings.length; index++) parseEasing(easings[index]);
  return keyframes;
};
const processKeyframes = input => {
  if (input === null || input === undefined) return [];
  if (typeof input !== 'object' && typeof input !== 'function') {
    throw new TypeError('the keyframes must be an object');
  }
  const method = input[Symbol.iterator];
  const keyframes = method === undefined || method === null
    ? indexedKeyframes(input)
    : sequencedKeyframes(input);
  let previous = 0;
  for (let index = 0; index < keyframes.length; index++) {
    const { offset } = keyframes[index];
    if (offset === null) continue;
    if (!(offset >= 0 && offset <= 1)) throw new TypeError('an offset must be between 0 and 1');
    if (offset < previous) throw new TypeError('the offsets must be in order');
    previous = offset;
  }
  for (let index = 0; index < keyframes.length; index++) {
    const keyframe = keyframes[index];
    keyframe.easing = parseEasing(keyframe.easing);
    const parsed = [];
    for (let step = 0; step < keyframe.properties.length; step++) {
      const entry = keyframe.properties[step];
      const value = host.__tb_keyframe_value(entry.property, entry.value);
      if (value === null || value === undefined) continue;
      entry.value = value;
      __tbArray.push(parsed, entry);
    }
    keyframe.properties = parsed;
  }
  computeOffsets(keyframes);
  return keyframes;
};

// https://drafts.csswg.org/web-animations-1/#dom-keyframeeffect-pseudoelement
const LEGACY_PSEUDOS = [':before', ':after', ':first-letter', ':first-line'];
const parsePseudoElement = value => {
  if (value === null) return null;
  if (__tbArray.indexOf(LEGACY_PSEUDOS, value) !== -1) return ':' + value;
  if (!startsWith(value, '::') || host.__tb_parse_pseudo_element(value) === -1) {
    throw new __tbDOMException(`'${value}' is not a valid pseudo-element`, 'SyntaxError');
  }
  // https://drafts.csswg.org/selectors-4/#pseudo-element-syntax — names ignore case, the arguments of a functional one do not.
  return __tbApply(__tbStringIncludes, value, ['(']) ? value : __tbAsciiLower(value);
};

// https://drafts.csswg.org/web-animations-1/#the-keyframeeffect-interface
const makeEffect = (object, target, keyframes, options) => {
  const timing = defaultTiming();
  updateTiming(timing, options);
  const effect = {
    __proto__: null,
    object,
    target,
    pseudoElement: parsePseudoElement(options.pseudoElement ?? null),
    composite: options.composite ?? 'replace',
    iterationComposite: options.iterationComposite ?? 'replace',
    keyframes: processKeyframes(keyframes),
    timing,
    animation: null,
    revision: 0,
  };
  effects.set(object, effect);
  return effect;
};
const effectMutated = effect => {
  effect.revision += 1;
  effectChanged(effect);
};
class KeyframeEffect extends AnimationEffect {
  // https://drafts.csswg.org/web-animations-1/#dom-keyframeeffect-keyframeeffect-source — the overload with one argument makes the length 1.
  constructor(target, keyframes = undefined, options = undefined) {
    requireArguments(arguments.length, 1, 'KeyframeEffect');
    const object = __tbObjectCreate(new.target.prototype);
    if (arguments.length === 1) {
      const source = __tbBrand(target, effects);
      const effect = makeEffect(object, source.target, null, {});
      effect.timing = { __proto__: null, ...source.timing };
      effect.pseudoElement = source.pseudoElement;
      effect.composite = source.composite;
      effect.iterationComposite = source.iterationComposite;
      effect.keyframes = __tbArray.concat(source.keyframes);
      return object;
    }
    const element = toNullable(toElement)(target);
    makeEffect(object, element, keyframes, toEffectOptions(options, EFFECT_MEMBERS));
    return object;
  }
  get target() { return __tbBrand(this, effects).target; }
  set target(value) {
    const effect = __tbBrand(this, effects);
    const target = toNullable(toElement)(value);
    if (effect.animation !== null) withdraw(effect.animation);
    effect.target = target;
    effectMutated(effect);
  }
  get pseudoElement() { return __tbBrand(this, effects).pseudoElement; }
  set pseudoElement(value) {
    const effect = __tbBrand(this, effects);
    effect.pseudoElement = parsePseudoElement(toPseudoElement(value));
    effectMutated(effect);
  }
  get composite() { return __tbBrand(this, effects).composite; }
  set composite(value) {
    const effect = __tbBrand(this, effects);
    const composite = __tbIDLString(value);
    // https://webidl.spec.whatwg.org/#es-attributes — an attribute ignores a string its enumeration does not have.
    if (__tbArray.indexOf(COMPOSITES, composite) === -1) return;
    effect.composite = composite;
    effectMutated(effect);
  }
  // https://drafts.csswg.org/web-animations-2/#dom-keyframeeffect-iterationcomposite
  get iterationComposite() { return __tbBrand(this, effects).iterationComposite; }
  set iterationComposite(value) {
    const effect = __tbBrand(this, effects);
    const composite = __tbIDLString(value);
    if (__tbArray.indexOf(ITERATION_COMPOSITES, composite) === -1) return;
    effect.iterationComposite = composite;
    effectMutated(effect);
  }
  // https://drafts.csswg.org/web-animations-1/#dom-keyframeeffect-getkeyframes
  getKeyframes() {
    const { keyframes } = __tbBrand(this, effects);
    const result = [];
    for (let index = 0; index < keyframes.length; index++) {
      const { offset, computedOffset, easing, composite, properties } = keyframes[index];
      const output = { offset, computedOffset, easing: easing.css, composite };
      for (let step = 0; step < properties.length; step++) {
        __tbDefineProperty(output, properties[step].attribute, {
          __proto__: null,
          value: properties[step].value, writable: true, enumerable: true, configurable: true,
        });
      }
      __tbArray.push(result, output);
    }
    return result;
  }
  // https://drafts.csswg.org/web-animations-1/#dom-keyframeeffect-setkeyframes
  setKeyframes(keyframes) {
    const effect = __tbBrand(this, effects);
    requireArguments(arguments.length, 1, 'setKeyframes');
    effect.keyframes = processKeyframes(keyframes);
    effectMutated(effect);
  }
}
const toEffect = value => {
  if (!__tbHasBrand(value, effects)) throw new TypeError('value is not an AnimationEffect');
  return value;
};

// https://drafts.csswg.org/web-animations-1/#animations
const makePromise = animation => {
  const entry = { __proto__: null, promise: null, resolve: null, reject: null, resolved: false };
  entry.promise = new Promise((resolve, reject) => {
    entry.resolve = () => {
      entry.resolved = true;
      resolve(animation.object);
    };
    entry.reject = reject;
  });
  return entry;
};
const rejectAborted = entry => {
  __tbApply(__tbPromiseThen, entry.promise, [undefined, () => {}]);
  entry.reject(new __tbDOMException('The animation was aborted', 'AbortError'));
};
// https://drafts.csswg.org/web-animations-1/#animation-current-time
const unheldTime = animation => {
  const time = timelineTime(animation.timeline);
  return time === null || animation.startTime === null
    ? null
    : (time - animation.startTime) * animation.playbackRate;
};
const currentTimeOf = animation =>
  (animation.holdTime === null ? unheldTime(animation) : animation.holdTime);
const effectEnd = animation =>
  (animation.effect === null ? 0 : endTime(animation.effect.timing));
const effectiveRate = animation => animation.pendingPlaybackRate ?? animation.playbackRate;
const applyPendingRate = animation => {
  if (animation.pendingPlaybackRate === null) return;
  animation.playbackRate = animation.pendingPlaybackRate;
  animation.pendingPlaybackRate = null;
};
// https://drafts.csswg.org/web-animations-1/#play-states
const playStateOf = animation => {
  const time = currentTimeOf(animation);
  if (time === null && animation.startTime === null && animation.pending === null) return 'idle';
  if (animation.pending === 'pause' ||
      (animation.startTime === null && animation.pending !== 'play')) {
    return 'paused';
  }
  if (time !== null) {
    const rate = effectiveRate(animation);
    if ((rate > 0 && time >= effectEnd(animation)) || (rate < 0 && time <= 0)) return 'finished';
  }
  return 'running';
};

// https://drafts.csswg.org/web-animations-1/#pending-animation-event-queue
const pendingEvents = [];
const queueEvent = (animation, type, currentTime, scheduled) => {
  const time = timelineTime(animation.timeline);
  const event = new AnimationPlaybackEvent(type, {
    __proto__: null, currentTime, timelineTime: time,
  });
  // https://drafts.csswg.org/web-animations-1/#precision-of-time-values
  const micros = scheduled === null ? null : __tbMath.round(scheduled * 1000);
  if (time === null) {
    __tbSetTimeout(() => host.__tbDispatchTargetTrusted(animation.object, event), 0);
    return;
  }
  __tbArray.push(pendingEvents, {
    __proto__: null, animation, event, scheduled: micros, index: pendingEvents.length,
  });
  host.__tb_request_animation_update();
};

// https://drafts.csswg.org/web-animations-1/#updating-the-finished-state
const finishNotification = animation => {
  if (playStateOf(animation) !== 'finished') return;
  animation.finished.resolve();
  const { startTime, playbackRate } = animation;
  const end = playbackRate < 0 ? 0 : effectEnd(animation);
  const scheduled = startTime === null || playbackRate === 0
    ? null
    : startTime + end / playbackRate;
  queueEvent(animation, 'finish', currentTimeOf(animation), scheduled);
};
const updateFinishedState = (animation, didSeek, synchronously) => {
  const time = didSeek ? currentTimeOf(animation) : unheldTime(animation);
  if (time !== null && animation.startTime !== null && animation.pending === null) {
    const rate = animation.playbackRate;
    const end = effectEnd(animation);
    const previous = animation.previousCurrentTime;
    if (rate > 0 && time >= end) {
      if (didSeek) animation.holdTime = time;
      else animation.holdTime = previous === null ? end : max(previous, end);
    } else if (rate < 0 && time <= 0) {
      if (didSeek) animation.holdTime = time;
      else animation.holdTime = previous === null ? 0 : min(previous, 0);
    } else if (rate !== 0) {
      if (didSeek && animation.holdTime !== null) {
        animation.startTime = timelineTime(animation.timeline) - animation.holdTime / rate;
      }
      animation.holdTime = null;
    }
  }
  animation.previousCurrentTime = currentTimeOf(animation);
  if (playStateOf(animation) !== 'finished') {
    if (animation.finished.resolved) animation.finished = makePromise(animation);
    return;
  }
  if (animation.finished.resolved) return;
  if (synchronously) {
    animation.finishQueued = false;
    finishNotification(animation);
  } else if (!animation.finishQueued) {
    animation.finishQueued = true;
    queueMicrotask(() => {
      if (!animation.finishQueued) return;
      animation.finishQueued = false;
      if (!animation.finished.resolved) finishNotification(animation);
    });
  }
};

// https://drafts.csswg.org/web-animations-1/#silently-set-the-current-time
const silentlySetCurrentTime = (animation, seek) => {
  if (seek === null) {
    if (currentTimeOf(animation) !== null) {
      throw new TypeError('The current time cannot be unset');
    }
    return;
  }
  const time = timelineTime(animation.timeline);
  if (animation.holdTime !== null || animation.startTime === null || time === null ||
      animation.playbackRate === 0) {
    animation.holdTime = seek;
  } else {
    animation.startTime = time - seek / animation.playbackRate;
  }
  if (time === null) animation.startTime = null;
  animation.previousCurrentTime = null;
};
// https://drafts.csswg.org/web-animations-1/#setting-the-current-time-of-an-animation
const setCurrentTime = (animation, seek) => {
  silentlySetCurrentTime(animation, seek);
  if (seek !== null && animation.pending === 'pause') {
    animation.holdTime = seek;
    applyPendingRate(animation);
    animation.startTime = null;
    animation.pending = null;
    animation.ready.resolve();
  }
  updateFinishedState(animation, true, false);
};
// https://drafts.csswg.org/web-animations-1/#setting-the-start-time-of-an-animation
const setStartTime = (animation, startTime) => {
  if (timelineTime(animation.timeline) === null && startTime !== null) animation.holdTime = null;
  const previous = currentTimeOf(animation);
  applyPendingRate(animation);
  animation.startTime = startTime;
  if (startTime === null) animation.holdTime = previous;
  else if (animation.playbackRate !== 0) animation.holdTime = null;
  if (animation.pending !== null) {
    animation.pending = null;
    animation.ready.resolve();
  }
  updateFinishedState(animation, true, false);
};

const rewindTime = animation => {
  const end = effectEnd(animation);
  if (end === Infinity) throw invalidState('The animation has no end to play from');
  return end;
};
const schedule = (animation, pending) => {
  if (animation.pending === null) animation.ready = makePromise(animation);
  animation.pending = pending;
};
// https://drafts.csswg.org/web-animations-1/#playing-an-animation-section
const play = (animation, autoRewind) => {
  const abortedPause = animation.pending === 'pause';
  const rate = effectiveRate(animation);
  const time = currentTimeOf(animation);
  const end = effectEnd(animation);
  if (rate > 0 && autoRewind && (time === null || time < 0 || time >= end)) {
    animation.holdTime = 0;
  } else if (rate < 0 && autoRewind && (time === null || time <= 0 || time > end)) {
    animation.holdTime = rewindTime(animation);
  } else if (rate === 0 && time === null) {
    animation.holdTime = 0;
  }
  if (animation.holdTime === null && !abortedPause && animation.pendingPlaybackRate === null) {
    return;
  }
  if (animation.holdTime !== null) animation.startTime = null;
  schedule(animation, 'play');
  updateFinishedState(animation, false, false);
};
const finishPlayTask = (animation, readyTime) => {
  animation.pending = null;
  if (animation.holdTime !== null) {
    applyPendingRate(animation);
    const rate = animation.playbackRate;
    animation.startTime = rate === 0 ? readyTime : readyTime - animation.holdTime / rate;
    if (rate !== 0) animation.holdTime = null;
  } else if (animation.startTime !== null && animation.pendingPlaybackRate !== null) {
    const match = (readyTime - animation.startTime) * animation.playbackRate;
    applyPendingRate(animation);
    const rate = animation.playbackRate;
    if (rate === 0) animation.holdTime = match;
    animation.startTime = rate === 0 ? readyTime : readyTime - match / rate;
  }
  animation.ready.resolve();
  updateFinishedState(animation, false, false);
};
// https://drafts.csswg.org/web-animations-1/#pausing-an-animation-section
const pause = animation => {
  if (animation.pending === 'pause' || playStateOf(animation) === 'paused') return;
  if (currentTimeOf(animation) === null) {
    animation.holdTime = animation.playbackRate >= 0 ? 0 : rewindTime(animation);
  }
  schedule(animation, 'pause');
  updateFinishedState(animation, false, false);
};
const finishPauseTask = (animation, readyTime) => {
  animation.pending = null;
  if (animation.startTime !== null && animation.holdTime === null) {
    animation.holdTime = (readyTime - animation.startTime) * animation.playbackRate;
  }
  applyPendingRate(animation);
  animation.startTime = null;
  animation.ready.resolve();
  updateFinishedState(animation, false, false);
};
// https://drafts.csswg.org/web-animations-1/#canceling-an-animation-section
const cancel = animation => {
  if (playStateOf(animation) !== 'idle') {
    // https://drafts.csswg.org/web-animations-1/#reset-an-animations-pending-tasks
    if (animation.pending !== null) {
      animation.pending = null;
      applyPendingRate(animation);
      rejectAborted(animation.ready);
      animation.ready = makePromise(animation);
      animation.ready.resolve();
    }
    rejectAborted(animation.finished);
    animation.finished = makePromise(animation);
    animation.finishQueued = false;
    queueEvent(animation, 'cancel', null, timelineTime(animation.timeline));
  }
  animation.holdTime = null;
  animation.startTime = null;
};
// https://drafts.csswg.org/web-animations-1/#finishing-an-animation-section
const finish = animation => {
  const rate = effectiveRate(animation);
  const end = effectEnd(animation);
  if (rate === 0 || (rate > 0 && end === Infinity)) {
    throw invalidState('An animation without an end cannot finish');
  }
  applyPendingRate(animation);
  const limit = rate > 0 ? end : 0;
  silentlySetCurrentTime(animation, limit);
  const time = timelineTime(animation.timeline);
  if (animation.startTime === null && time !== null) {
    animation.startTime = time - limit / animation.playbackRate;
  }
  if (animation.pending !== null && animation.startTime !== null) {
    if (animation.pending === 'pause') animation.holdTime = null;
    animation.pending = null;
    animation.ready.resolve();
  }
  updateFinishedState(animation, true, true);
};
// https://drafts.csswg.org/web-animations-1/#seamlessly-update-the-playback-rate
const updatePlaybackRate = (animation, rate) => {
  const playState = playStateOf(animation);
  animation.pendingPlaybackRate = rate;
  if (animation.pending !== null) return;
  if (playState === 'idle' || playState === 'paused') {
    applyPendingRate(animation);
  } else if (playState === 'finished') {
    const time = unheldTime(animation);
    const now = timelineTime(animation.timeline);
    animation.startTime = now === null || rate === 0 ? now : now - time / rate;
    applyPendingRate(animation);
    updateFinishedState(animation, false, false);
  } else {
    play(animation, false);
  }
};
// https://drafts.csswg.org/web-animations-1/#reversing-an-animation-section
const reverse = animation => {
  if (timelineTime(animation.timeline) === null) {
    throw invalidState('An animation without an active timeline cannot be reversed');
  }
  const original = animation.pendingPlaybackRate;
  animation.pendingPlaybackRate = 0 - effectiveRate(animation);
  try {
    play(animation, true);
  } catch (error) {
    animation.pendingPlaybackRate = original;
    throw error;
  }
};

// https://drafts.csswg.org/web-animations-1/#current
// https://drafts.csswg.org/web-animations-1/#in-effect
const isRelevant = animation => {
  const { effect, replaceState } = animation;
  if (effect === null || replaceState === 'removed') return false;
  const { timing } = effect;
  const backwards = animation.playbackRate < 0;
  const localTime = currentTimeOf(animation);
  const phase = phaseOf(timing, localTime, backwards);
  return activeTime(timing, localTime, phase) !== null || (phase === 'before' && animation.playbackRate > 0) ||
    (phase === 'after' && backwards);
};
const styledPseudo = pseudo => pseudo === null || pseudo === '::before' || pseudo === '::after';

// https://drafts.csswg.org/web-animations-1/#effect-stack — the renderer keeps the effects that are current or in effect.
const define = animation => {
  const { effect } = animation;
  const keyframes = __tbPrivateArray();
  if (styledPseudo(effect.pseudoElement)) {
    for (let index = 0; index < effect.keyframes.length; index++) {
      const { computedOffset, easing, composite, properties } = effect.keyframes[index];
      const declarations = __tbPrivateArray();
      for (let step = 0; step < properties.length; step++) {
        __tbArray.push(declarations, properties[step].property, properties[step].value);
      }
      __tbArray.push(keyframes, {
        __proto__: null,
        offset: computedOffset,
        easing: easing.source,
        composite: composite === 'auto' ? effect.composite : composite,
        declarations,
      });
    }
  }
  const pseudo = styledPseudo(effect.pseudoElement) ? effect.pseudoElement ?? '' : '';
  host.__tb_define_script_animation(animation.order, effect.target, pseudo, keyframes);
  let list = animationsOfTarget.get(effect.target);
  if (list === undefined) {
    list = new __tbPrivateSet();
    animationsOfTarget.set(effect.target, list);
  }
  list.add(animation);
  animation.defined = { __proto__: null, effect, target: effect.target, revision: effect.revision };
};
const withdraw = animation => {
  const { defined } = animation;
  if (defined === null) return;
  animation.defined = null;
  host.__tb_remove_script_animation(animation.order, defined.target);
  animationsOfTarget.get(defined.target)?.delete(animation);
};
const applyProgress = (animation, timing) => {
  const { effect, defined } = animation;
  if (defined !== null && (defined.effect !== effect || defined.target !== effect.target)) {
    withdraw(animation);
  }
  if (animation.defined === null || animation.defined.revision !== effect.revision) {
    define(animation);
  }
  const { progress, currentIteration, before } =
    computeProgress(timing, localTimeOf(effect), isBackwards(effect));
  const repeated = effect.iterationComposite === 'accumulate' && currentIteration !== null
    ? min(currentIteration, __tbMaxSafeInteger)
    : 0;
  host.__tb_set_script_animation_progress(
    animation.order, effect.target, progress, before, repeated,
  );
};
// https://drafts.csswg.org/web-animations-1/#timelines — only these animations change without a call from script.
const ticking = new __tbPrivateSet();
// https://drafts.csswg.org/web-animations-1/#remove-replaced-animations — only a finished animation that changed can replace another one.
const finishedTargets = new __tbPrivateSet();
const synchronize = animation => {
  if (isRelevant(animation) && animation.effect.target !== null) {
    applyProgress(animation, animation.effect.timing);
  } else {
    withdraw(animation);
  }
  const active = timelineTime(animation.timeline) !== null;
  if (active && (animation.pending !== null || playStateOf(animation) === 'running')) {
    ticking.add(animation);
    host.__tb_request_animation_update();
  } else {
    ticking.delete(animation);
  }
  if (active && animation.defined !== null && playStateOf(animation) === 'finished') {
    finishedTargets.add(animation.defined.target);
    host.__tb_request_animation_update();
  }
};
const change = (animation, steps) => {
  try {
    steps();
  } finally {
    synchronize(animation);
  }
};

// https://drafts.csswg.org/web-animations-1/#setting-the-associated-effect
const setEffect = (animation, effect) => {
  if (animation.effect === effect) return;
  const previous = animation.effect;
  if (previous !== null) previous.animation = null;
  if (effect !== null) {
    if (effect.animation !== null) setEffect(effect.animation, null);
    effect.animation = animation;
  }
  animation.effect = effect;
  updateFinishedState(animation, false, false);
  synchronize(animation);
};
// https://drafts.csswg.org/web-animations-1/#setting-the-timeline
const setTimeline = (animation, timeline) => {
  if (animation.timeline === timeline) return;
  animation.timeline = timeline;
  if (animation.startTime !== null) animation.holdTime = null;
  updateFinishedState(animation, false, false);
  synchronize(animation);
};

// https://webidl.spec.whatwg.org/#LegacyTreatNonObjectAsNull
const toHandler = value =>
  (typeof value === 'function' || (typeof value === 'object' && value !== null) ? value : null);

// https://webidl.spec.whatwg.org/#dfn-attribute-getter — the getter of a promise attribute rejects instead of throwing.
const promiseAttribute = (value, name) => {
  try {
    return __tbBrand(value, animations)[name].promise;
  } catch (error) {
    return new Promise((_, reject) => reject(error));
  }
};
// https://drafts.csswg.org/web-animations-1/#the-animation-interface
class Animation extends __tbEventTargetConstructor {
  constructor(effect = null, timeline = undefined) {
    const source = toNullable(toEffect)(effect);
    const chosen = timeline === undefined ? timelineOf(host.__tb_associated_document()) : toNullable(toTimeline)(timeline);
    super();
    const animation = {
      __proto__: null,
      object: this,
      order: host.__tb_next_animation_order(),
      id: '',
      effect: null,
      timeline: chosen,
      startTime: null,
      holdTime: null,
      previousCurrentTime: null,
      playbackRate: 1,
      pendingPlaybackRate: null,
      pending: null,
      ready: null,
      finished: null,
      finishQueued: false,
      replaceState: 'active',
      defined: null,
      onfinish: null,
      oncancel: null,
      onremove: null,
    };
    animation.ready = makePromise(animation);
    animation.ready.resolve();
    animation.finished = makePromise(animation);
    animations.set(this, animation);
    if (source !== null) setEffect(animation, effects.get(source));
  }
  get id() { return __tbBrand(this, animations).id; }
  set id(value) { __tbBrand(this, animations).id = __tbIDLString(value); }
  get effect() { return __tbBrand(this, animations).effect?.object ?? null; }
  set effect(value) {
    const animation = __tbBrand(this, animations);
    const effect = toNullable(toEffect)(value);
    setEffect(animation, effect === null ? null : effects.get(effect));
  }
  get timeline() { return __tbBrand(this, animations).timeline; }
  set timeline(value) {
    setTimeline(__tbBrand(this, animations), toNullable(toTimeline)(value));
  }
  get startTime() { return __tbBrand(this, animations).startTime; }
  set startTime(value) {
    const animation = __tbBrand(this, animations);
    const time = toNullableTime(value);
    change(animation, () => setStartTime(animation, time));
  }
  get currentTime() { return currentTimeOf(__tbBrand(this, animations)); }
  set currentTime(value) {
    const animation = __tbBrand(this, animations);
    const time = toNullableTime(value);
    change(animation, () => setCurrentTime(animation, time));
  }
  get playbackRate() { return __tbBrand(this, animations).playbackRate; }
  // https://drafts.csswg.org/web-animations-1/#setting-the-playback-rate-of-an-animation
  set playbackRate(value) {
    const animation = __tbBrand(this, animations);
    const rate = __tbIDLRestrictedDouble(value);
    change(animation, () => {
      animation.pendingPlaybackRate = null;
      const previous = currentTimeOf(animation);
      animation.playbackRate = rate;
      if (previous !== null) setCurrentTime(animation, previous);
    });
  }
  get playState() { return playStateOf(__tbBrand(this, animations)); }
  get replaceState() { return __tbBrand(this, animations).replaceState; }
  get pending() { return __tbBrand(this, animations).pending !== null; }
  get ready() { return promiseAttribute(this, 'ready'); }
  get finished() { return promiseAttribute(this, 'finished'); }
  // https://drafts.csswg.org/web-animations-2/#dom-animation-overallprogress
  get overallProgress() {
    const animation = __tbBrand(this, animations);
    const time = currentTimeOf(animation);
    if (animation.effect === null || time === null) return null;
    const end = effectEnd(animation);
    if (end === 0) return time < 0 ? 0 : 1;
    if (end === Infinity) return 0;
    return min(max(time / end, 0), 1);
  }
  get onfinish() { return __tbBrand(this, animations).onfinish; }
  set onfinish(value) { __tbBrand(this, animations).onfinish = toHandler(value); }
  get oncancel() { return __tbBrand(this, animations).oncancel; }
  set oncancel(value) { __tbBrand(this, animations).oncancel = toHandler(value); }
  get onremove() { return __tbBrand(this, animations).onremove; }
  set onremove(value) { __tbBrand(this, animations).onremove = toHandler(value); }
  cancel() {
    const animation = __tbBrand(this, animations);
    change(animation, () => cancel(animation));
  }
  finish() {
    const animation = __tbBrand(this, animations);
    change(animation, () => finish(animation));
  }
  play() {
    const animation = __tbBrand(this, animations);
    change(animation, () => play(animation, true));
  }
  pause() {
    const animation = __tbBrand(this, animations);
    change(animation, () => pause(animation));
  }
  updatePlaybackRate(playbackRate) {
    const animation = __tbBrand(this, animations);
    requireArguments(arguments.length, 1, 'updatePlaybackRate');
    const rate = __tbIDLRestrictedDouble(playbackRate);
    change(animation, () => updatePlaybackRate(animation, rate));
  }
  reverse() {
    const animation = __tbBrand(this, animations);
    change(animation, () => reverse(animation));
  }
  // https://drafts.csswg.org/web-animations-1/#dom-animation-persist
  persist() {
    const animation = __tbBrand(this, animations);
    if (animation.replaceState === 'persisted') return;
    animation.replaceState = 'persisted';
    synchronize(animation);
  }
  // https://drafts.csswg.org/web-animations-1/#dom-animation-commitstyles
  commitStyles() {
    const animation = __tbBrand(this, animations);
    const { effect } = animation;
    if (effect === null || effect.target === null) return;
    const { target } = effect;
    if (effect.pseudoElement !== null || !('style' in target)) {
      throw new __tbDOMException(
        'The target has no style attribute', 'NoModificationAllowedError',
      );
    }
    if (!host.__tb_is_being_rendered(target)) throw invalidState('The target is not rendered');
    // https://drafts.csswg.org/web-animations-1/#dom-animation-commitstyles — both ends of the active interval count as inside it.
    const { timing } = effect;
    const localTime = localTimeOf(effect);
    const atEndpoint =
      localTime === beforeActiveBoundary(timing) || localTime === activeAfterBoundary(timing);
    applyProgress(animation, atEndpoint ? { __proto__: null, ...timing, fill: 'both' } : timing);
    const values = host.__tb_commit_script_animation(animation.order, target);
    synchronize(animation);
    let text = null;
    for (let index = 0; index < values.length; index += 2) {
      text = host.__tb_inline_style_set_property(target, values[index], values[index + 1], false) ??
        text;
    }
    // https://drafts.csswg.org/cssom/#update-style-attribute-for
    if (text !== null) __tbApply(setAttribute, target, ['style', text]);
  }
}

// https://drafts.csswg.org/web-animations-1/#the-animationplaybackevent-interface
class AnimationPlaybackEvent extends __tbEventConstructor {
  constructor(type, init = undefined) {
    requireArguments(arguments.length, 1, 'AnimationPlaybackEvent');
    const { currentTime = null, timelineTime: time = null } = __tbIDLDictionary(init, [
      ['currentTime', toNullableTime], ['timelineTime', toNullableTime],
    ]);
    super(type, init);
    playbackEvents.set(this, { __proto__: null, currentTime, timelineTime: time });
  }
  get currentTime() { return __tbBrand(this, playbackEvents).currentTime; }
  get timelineTime() { return __tbBrand(this, playbackEvents).timelineTime; }
}

// https://drafts.csswg.org/web-animations-1/#replacing-animations
const isReplaceable = animation =>
  animation.effect !== null && animation.effect.target !== null &&
  animation.replaceState !== 'removed' && animation.defined !== null &&
  timelineTime(animation.timeline) !== null && playStateOf(animation) === 'finished' &&
  effectProgress(animation.effect).progress !== null;
const byOrder = (left, right) => left.order - right.order;
const listAnimations = target => {
  const result = [];
  const known = animationsOfTarget.get(target);
  if (known !== undefined) for (const animation of known) __tbArray.push(result, animation);
  return __tbArray.sort(result, byOrder);
};
const removeReplacedAnimations = target => {
  const list = listAnimations(target);
  const covered = __tbObjectCreate(null);
  for (let index = list.length - 1; index >= 0; index--) {
    const animation = list[index];
    if (!isReplaceable(animation)) continue;
    const pseudo = animation.effect.pseudoElement ?? '';
    const higher = covered[pseudo] ??= new __tbPrivateSet();
    const properties = host.__tb_script_animation_properties(animation.order, target);
    let replaced = higher.size > 0 && properties.length > 0;
    for (let step = 0; step < properties.length; step++) {
      if (!higher.has(properties[step])) {
        replaced = false;
        higher.add(properties[step]);
      }
    }
    if (!replaced || animation.replaceState !== 'active') continue;
    animation.replaceState = 'removed';
    queueEvent(
      animation, 'remove', currentTimeOf(animation), timelineTime(animation.timeline),
    );
    synchronize(animation);
  }
};

// https://drafts.csswg.org/web-animations-1/#ready
const startPendingAnimations = () => {
  for (const animation of ticking) {
    if (animation.pending === null) continue;
    const readyTime = timelineTime(animation.timeline);
    if (animation.pending === 'play') finishPlayTask(animation, readyTime);
    else finishPauseTask(animation, readyTime);
    synchronize(animation);
  }
};
// https://drafts.csswg.org/web-animations-1/#update-animations-and-send-events
host.__tbUpdateAnimations = () => {
  startPendingAnimations();
  for (const animation of ticking) {
    updateFinishedState(animation, false, false);
    synchronize(animation);
  }
  for (const target of finishedTargets) removeReplacedAnimations(target);
  finishedTargets.clear();
};
// https://drafts.csswg.org/web-animations-1/#waiting-for-the-associated-effect — browsers start an animation that an animation frame callback made at the time of that same frame.
host.__tbStartPendingAnimations = startPendingAnimations;
// https://drafts.csswg.org/web-animations-1/#update-animations-and-send-events — unresolved event times sort before every other time.
const byScheduledTime = (left, right) => {
  if (left.scheduled !== right.scheduled) {
    if (left.scheduled === null) return -1;
    if (right.scheduled === null) return 1;
    return left.scheduled - right.scheduled;
  }
  return left.animation.order - right.animation.order || left.index - right.index;
};
host.__tbSendAnimationEvents = () => {
  if (pendingEvents.length === 0) return;
  const events = __tbArray.sort(__tbArray.concat(pendingEvents), byScheduledTime);
  pendingEvents.length = 0;
  for (let index = 0; index < events.length; index++) {
    host.__tbDispatchTargetTrusted(events[index].animation.object, events[index].event);
  }
};

// https://drafts.csswg.org/web-animations-1/#dom-animatable-animate
const animate = {
  animate(keyframes, options = undefined) {
    const target = toElement(this);
    requireArguments(arguments.length, 1, 'animate');
    const converted = toEffectOptions(options, ANIMATE_MEMBERS);
    const object = __tbObjectCreate(KeyframeEffect.prototype);
    makeEffect(object, target, keyframes, converted);
    const { timeline = timelineOf(__tbApply(ownerDocument, target, [])), id = '' } = converted;
    const animation = animations.get(new Animation(object, timeline));
    animation.id = id;
    change(animation, () => play(animation, true));
    return animation.object;
  },
}.animate;
// https://drafts.csswg.org/web-animations-1/#dom-animatable-getanimations
const GET_ANIMATIONS_MEMBERS = [['pseudoElement', toPseudoElement], ['subtree', Boolean]];
const objectsOf = list => {
  const result = [];
  for (let index = 0; index < list.length; index++) __tbArray.push(result, list[index].object);
  return result;
};
const collectAnimations = (root, isIncluded) => {
  const result = [];
  const targets = host.__tb_script_animation_targets(root);
  const seen = new __tbPrivateSet();
  for (let index = 0; index < targets.length; index++) {
    const target = targets[index];
    if (seen.has(target) || !isIncluded(target)) continue;
    seen.add(target);
    const list = listAnimations(target);
    for (let step = 0; step < list.length; step++) __tbArray.push(result, list[step]);
  }
  return objectsOf(__tbArray.sort(result, byOrder));
};
const getAnimations = {
  getAnimations(options = undefined) {
    const target = toElement(this);
    const { pseudoElement = null, subtree = false } =
      __tbIDLDictionary(options, GET_ANIMATIONS_MEMBERS);
    const pseudo = parsePseudoElement(pseudoElement);
    if (subtree && pseudo === null) {
      return collectAnimations(target, node => __tbApply(contains, target, [node]));
    }
    const list = listAnimations(target);
    const matching = [];
    for (let index = 0; index < list.length; index++) {
      if (list[index].effect.pseudoElement === pseudo) __tbArray.push(matching, list[index]);
    }
    return objectsOf(matching);
  },
}.getAnimations;
// https://drafts.csswg.org/web-animations-1/#dom-documentorshadowroot-getanimations
const getTreeAnimations = {
  getAnimations() {
    const type = __tbApply(nodeType, this, []);
    if (type !== 9 && type !== 11) throw new TypeError('Illegal invocation');
    return collectAnimations(this, node => __tbApply(getRootNode, node, []) === this);
  },
}.getAnimations;

describe(AnimationTimeline, 'AnimationTimeline');
describe(DocumentTimeline, 'DocumentTimeline');
describe(AnimationEffect, 'AnimationEffect');
describe(KeyframeEffect, 'KeyframeEffect');
describe(Animation, 'Animation');
describe(AnimationPlaybackEvent, 'AnimationPlaybackEvent');
__tbDefineInterface('AnimationTimeline', AnimationTimeline);
__tbDefineInterface('DocumentTimeline', DocumentTimeline);
__tbDefineInterface('AnimationEffect', AnimationEffect);
__tbDefineInterface('KeyframeEffect', KeyframeEffect);
__tbDefineInterface('Animation', Animation);
__tbDefineInterface('AnimationPlaybackEvent', AnimationPlaybackEvent);
__tbDefineMember(Document, 'timeline', {
  get() { return timelineOf(this); },
}.get);
__tbDefineMethod(Element, 'animate', animate);
__tbDefineMethod(Element, 'getAnimations', getAnimations);
__tbDefineMethod(Document, 'getAnimations', getTreeAnimations);
__tbDefineMethod(ShadowRoot, 'getAnimations', getTreeAnimations);
