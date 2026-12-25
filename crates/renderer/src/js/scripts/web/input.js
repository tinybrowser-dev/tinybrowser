import {
  Array, Object, Set, String, TypeError, Uint8Array, __tbAsciiLower, __tbMath, __tbNumberCtor,
  __tbNumberIsFinite, __tbNumberParseFloat, __tbPrivateMap,
  __tbPrivateSet,
} from '../primordials.js';
import { __tbEventConstructor } from './constructors.js';
import { __tbDataTransferConstructor } from './file.js';
import {
  __tbInputEventConstructor, __tbKeyboardEventConstructor, __tbMouseEventConstructor,
  __tbPointerEventConstructor, __tbStaticRange,
  __tbWheelEventConstructor,
} from './ui_events.js';

// https://w3c.github.io/webdriver/#perform-actions
{
  const { atan, cos, sin, tan, round, abs, PI } = __tbMath;
  const uploadPaths = host.slots('input upload paths');
  const pointerStates = new __tbPrivateMap();
  const pointerIds = [];
  const primaryPointers = new __tbPrivateMap();
  const restingPointers = new __tbPrivateMap();
  const preventMouseEvents = new __tbPrivateSet();
  let nextPointerId = 1;
  const pointerState = (id, pointerType) => {
    if (!pointerStates.has(id)) {
      const type = pointerType || 'mouse';
      const pointerId = nextPointerId++;
      const isPrimary = !primaryPointers.has(type);
      if (isPrimary) primaryPointers.set(type, pointerId);
      pointerIds.push(id);
      const { target, path } = restingPointers.get(type) ?? { target: null, path: [] };
      restingPointers.delete(type);
      pointerStates.set(id, {
        x: 0, y: 0, buttons: 0, pressed: [], target, path, pointerType: type, pointerId,
        isPrimary, clicks: 0, lastDown: null, pressOrigins: [], selecting: null,
        listDrag: null,
        captured: null,
      });
    }
    return pointerStates.get(id);
  };
  const at = (x, y) => {
    let found = document.elementFromPoint ? document.elementFromPoint(x, y) : null;
    while (found && found.shadowRoot
        && typeof found.shadowRoot.elementFromPoint === 'function') {
      const inner = found.shadowRoot.elementFromPoint(x, y);
      if (!inner || inner === found) break;
      found = inner;
    }
    return found || document.documentElement || document.body;
  };
  const modifierInit = mask => {
    const m = (mask || 0) | host.__tbHeldModifiers();
    return {
      altKey: !!(m & 1),
      ctrlKey: !!(m & 2),
      metaKey: !!(m & 4),
      shiftKey: !!(m & 8),
    };
  };
  const mouseInit = (x, y, buttons, extra) => Object.assign({
    bubbles: true, cancelable: true, composed: true, view: globalThis,
    clientX: x, clientY: y, screenX: x, screenY: y, buttons: buttons || 0,
  }, modifierInit(extra && extra.modifiers), extra || {});
  const pointerInit = (state, x, y, extra) => {
    const init = Object.assign({ button: -1 }, extra || null);
    return Object.assign(mouseInit(x, y, state.buttons, init), {
      pointerId: state.pointerId, isPrimary: state.isPrimary, pointerType: state.pointerType,
      pressure: init.pressure === undefined ? (state.buttons ? 0.5 : 0) : init.pressure,
    });
  };
  const fire = (node, event) => node ? host.__tbDispatchTargetTrusted(node, event) : false;
  let activeNode = null;
  const clearActive = () => {
    if (activeNode !== null) {
      host.__tbClearActive(activeNode);
      activeNode = null;
    }
  };
  const setActive = node => {
    clearActive();
    if (!node) return;
    let target = node;
    if (node.localName === 'label') target = node.control || node;
    host.__tbSetActive(target);
    activeNode = target;
  };
  // https://w3c.github.io/uievents/#dom-mouseevent-buttons
  const buttonBit = button => button === 1 ? 4 : button === 2 ? 2 : 1 << button;
  // https://w3c.github.io/pointerevents/#converting-between-tiltx-tilty-and-altitudeangle-azimuthangle
  const tiltOf = (altitude, azimuth) => {
    let tx = 0, ty = 0;
    if (altitude === 0) {
      const quarter = PI / 2;
      if (azimuth === 0 || azimuth === 2 * PI) tx = quarter;
      else if (azimuth === quarter) ty = quarter;
      else if (azimuth === PI) tx = -quarter;
      else if (azimuth === 3 * quarter) ty = -quarter;
      else if (azimuth < quarter) { tx = quarter; ty = quarter; }
      else if (azimuth < PI) { tx = -quarter; ty = quarter; }
      else if (azimuth < 3 * quarter) { tx = -quarter; ty = -quarter; }
      else { tx = quarter; ty = -quarter; }
    } else if (altitude !== PI / 2) {
      tx = atan(cos(azimuth) / tan(altitude));
      ty = atan(sin(azimuth) / tan(altitude));
    }
    return [round(tx * 180 / PI), round(ty * 180 / PI)];
  };
  // https://drafts.csswg.org/cssom-view/#dom-mouseevent-screenx — a frame's client coordinates are its own, its screen coordinates the top-level ones
  const screenPoint = item =>
    item.screenX === undefined ? null : { screenX: item.screenX, screenY: item.screenY };
  // https://w3c.github.io/webdriver/#dfn-dispatch-a-pointerdown-action
  const pointerProps = (state, item) => {
    const altitude = item.altitudeAngle === undefined ? PI / 2 : item.altitudeAngle;
    const azimuth = item.azimuthAngle === undefined ? 0 : item.azimuthAngle;
    const tilt = tiltOf(altitude, azimuth);
    return {
      width: item.width === undefined ? 1 : item.width,
      height: item.height === undefined ? 1 : item.height,
      pressure: item.pressure === undefined ? (state.buttons ? 0.5 : 0) : item.pressure,
      tangentialPressure: item.tangentialPressure || 0,
      twist: item.twist || 0,
      tiltX: tilt[0], tiltY: tilt[1], altitudeAngle: altitude, azimuthAngle: azimuth,
      ...screenPoint(item),
    };
  };
  // https://w3c.github.io/pointerevents/#mapping-for-devices-that-support-hover
  const hovers = state => state.pointerType !== 'touch';
  const targetAt = (state, x, y) => {
    const node = at(x, y);
    if (hovers(state)) host.__tbSetHover(document, x, y);
    return node;
  };
  // https://dom.spec.whatwg.org/#connected — document.open() destroys the old nodes, and reading a property of one throws
  const isConnected = node => host.__tbIsConnected(node);
  // https://drafts.csswg.org/css-scoping-1/#flat-tree
  const flatPath = node => {
    const path = [];
    for (let current = node; current; current = host.__tbFlatParent(current)) {
      if (current.nodeType === 1) path.push(current);
    }
    return path;
  };
  // https://w3c.github.io/uievents/#event-type-click — Chromium sends none once the pressed element was removed
  const clickTarget = (origin, release) => {
    if (origin === null || !isConnected(origin)) return null;
    const pressed = flatPath(origin);
    return flatPath(release).find(node => pressed.includes(node)) ?? null;
  };
  // https://w3c.github.io/uievents/#events-mouseevent-event-order
  // https://w3c.github.io/pointerevents/#mapping-for-devices-that-support-hover
  const pointAt = (state, next, props, compatMouse = hovers(state)) => {
    const over = state.target !== null && isConnected(state.target) ? state.target : null;
    const path = flatPath(next);
    if (next !== null && over === next && path.length === state.path.length
        && path.every((node, index) => node === state.path[index])) return;
    const entered = state.path.filter(isConnected);
    const moved = over !== null && over === next;
    const previous = moved ? path.find(node => node !== next && entered.includes(node)) ?? null : over;
    const left = entered.filter(node => !path.includes(node));
    const reached = path.filter(node => !entered.includes(node)).toReversed();
    state.target = next;
    state.path = path;
    const { x, y } = state;
    // https://w3c.github.io/pointerevents/#the-button-property — a touch enters and leaves through its button change
    const pointerButton = hovers(state) || props.button === undefined ? -1 : props.button;
    const boundary = (prefix, Constructor, init) => {
      const crossing = { button: prefix === 'pointer' ? pointerButton : 0, detail: 0 };
      const across = relatedTarget => Object.assign(init(), crossing, { relatedTarget });
      const inside = relatedTarget => Object.assign(across(relatedTarget), {
        bubbles: false, cancelable: false, composed: false,
      });
      if (over !== null && !moved) fire(over, new Constructor(prefix + 'out', across(next)));
      for (const node of left) fire(node, new Constructor(prefix + 'leave', inside(next)));
      if (next !== null) fire(next, new Constructor(prefix + 'over', across(previous)));
      for (const node of reached) fire(node, new Constructor(prefix + 'enter', inside(previous)));
    };
    boundary('pointer', __tbPointerEventConstructor, () => pointerInit(state, x, y, props));
    // https://w3c.github.io/pointerevents/#mapping-for-devices-that-do-not-support-hover
    if (compatMouse) {
      boundary('mouse', __tbMouseEventConstructor, () => mouseInit(x, y, state.buttons, props));
    }
  };
  // https://w3c.github.io/uievents/#dom-uievent-detail — UA-defined: a click within 500 ms and 4 CSS px of the last one increments the detail
  const DOUBLE_CLICK_MS = 500;
  const DOUBLE_CLICK_SLOP = 4;
  const clickCount = (state, button) => {
    const last = state.lastDown;
    const time = host.__tbWallNow();
    const repeat = last && last.button === button && time - last.time < DOUBLE_CLICK_MS
      && abs(last.x - state.x) <= DOUBLE_CLICK_SLOP && abs(last.y - state.y) <= DOUBLE_CLICK_SLOP;
    state.clicks = repeat ? state.clicks + 1 : 1;
    state.lastDown = { button, time, x: state.x, y: state.y };
    return state.clicks;
  };
  // https://html.spec.whatwg.org/multipage/input.html#common-input-element-events
  const setValueByUser = (element, value, announce = () => {
    fire(element, new __tbEventConstructor('input', { bubbles: true, composed: true }));
  }) => {
    const before = element.value;
    host.__tbMarkUserEdited(element);
    host.__tbSetNativeValue(element, value);
    if (element.type === 'number') {
      host.__tbSetNumberBuffer(element, value);
      host.__tbSetBadInput(element, false);
      host.__tbSetCaret(element, value.length);
    }
    if (element.value !== before) announce();
  };
  // https://html.spec.whatwg.org/multipage/input.html#number-state-(type=number
  const numberKeyDown = (element, key) => {
    const direction = key === 'ArrowUp' ? 1 : -1;
    const step = element.getAttribute('step');
    if (step !== null && __tbAsciiLower(step) === 'any') return;
    const value = host.__tbSteppedValue(element, 1, direction);
    if (value === undefined || value === element.value) return;
    // https://w3c.github.io/input-events/#interface-InputEvent-Attributes — Chromium names a step insertText, Firefox insertReplacementText, and only Chromium lets a page cancel it
    const inputType = 'insertReplacementText';
    const before = new __tbInputEventConstructor('beforeinput', {
      bubbles: true, cancelable: true, composed: true, inputType: inputType, data: value,
    });
    if (!fire(element, before)) return;
    setValueByUser(element, value, () => fireInput(element, inputType, value));
    host.__tbCommitChange(element);
  };
  // https://html.spec.whatwg.org/multipage/input.html#range-state-(type=range)
  const rangeBounds = element => {
    const read = (name, fallback) => {
      const parsed = __tbNumberParseFloat(element.getAttribute(name));
      return __tbNumberIsFinite(parsed) ? parsed : fallback;
    };
    return { min: read('min', 0), max: read('max', 100) };
  };
  const inlineAxis = element => {
    const style = getComputedStyle(element);
    return {
      vertical: /^(vertical|sideways)/.test(style.writingMode || ''),
      reversed: style.direction === 'rtl',
      style: style,
    };
  };
  const rangeKeyDown = (element, key) => {
    const { vertical, reversed } = inlineAxis(element);
    const forward = vertical ? 'ArrowDown' : 'ArrowRight';
    const backward = vertical ? 'ArrowUp' : 'ArrowLeft';
    const inlineEnd = reversed ? backward : forward;
    const inlineStart = reversed ? forward : backward;
    const lineOver = vertical ? 'ArrowRight' : 'ArrowUp';
    const lineUnder = vertical ? 'ArrowLeft' : 'ArrowDown';
    const { min, max } = rangeBounds(element);
    const attribute = element.getAttribute('step');
    const parsed = __tbNumberParseFloat(attribute);
    let step = __tbNumberIsFinite(parsed) && parsed > 0 ? parsed : 1;
    if (attribute !== null && __tbAsciiLower(attribute) === 'any') step = (max - min) / 100;
    const bigStep = Math.max((max - min) / 10, step);
    const current = __tbNumberCtor(element.value);
    let next;
    if (key === inlineEnd || key === lineOver) next = current + step;
    else if (key === inlineStart || key === lineUnder) next = current - step;
    else if (key === 'PageUp') next = current + bigStep;
    else if (key === 'PageDown') next = current - bigStep;
    else if (key === 'Home') next = min;
    else if (key === 'End') next = max;
    else return false;
    if (max >= min) {
      setValueByUser(element, String(Math.min(max, Math.max(min, next))));
      host.__tbCommitChange(element);
    }
    return true;
  };
  const dragRange = (element, x, y) => {
    const { vertical, reversed, style } = inlineAxis(element);
    const rect = host.__tbLayoutRect(element);
    const point = host.__tbLocalPoint(element, x, y);
    if (point === null) return;
    const [startSide, endSide] = vertical ? ['Top', 'Bottom'] : ['Left', 'Right'];
    const inset = side => __tbNumberParseFloat(style['border' + side + 'Width'])
      + __tbNumberParseFloat(style['padding' + side]);
    const width = rect.right - rect.left;
    const height = rect.bottom - rect.top;
    let length = (vertical ? height : width) - inset(startSide) - inset(endSide);
    let offset = (vertical ? point[1] : point[0]) - inset(startSide);
    const { min, max } = rangeBounds(element);
    if (style.appearance !== 'none') {
      const crossSides = vertical ? ['Left', 'Right'] : ['Top', 'Bottom'];
      const cross = (vertical ? width : height) - inset(crossSides[0]) - inset(crossSides[1]);
      const thumb = Math.max(0, Math.min(16 * element.currentCSSZoom, cross, length));
      length -= thumb;
      offset -= thumb / 2;
    }
    if (!(length > 0) || max < min) return;
    const ratio = Math.min(1, Math.max(0, offset / length));
    setValueByUser(element, String(min + (reversed ? 1 - ratio : ratio) * (max - min)));
  };
  const endRangeDrag = state => {
    const element = state.rangeDrag;
    if (!element) return;
    state.rangeDrag = null;
    if (isConnected(element)) host.__tbCommitChange(element);
  };
  const isRange = node => !!node && node.tagName === 'INPUT' && node.type === 'range'
    && !node.matches(':disabled');
  const isTextField = node => !!node && node.nodeType === 1
    && (node.localName === 'textarea' || (node.localName === 'input' && EDITABLE_TYPES.has(node.type)));
  const editingRoot = node => {
    let element = node.nodeType === 1 ? node : node.parentElement;
    if (!element || !element.isContentEditable) return null;
    while (element.parentElement && element.parentElement.isContentEditable) element = element.parentElement;
    return element;
  };
  // https://html.spec.whatwg.org/multipage/dnd.html#draggable-attribute — a drag of these moves them, so it selects nothing
  const isDraggable = node => {
    const element = node.nodeType === 1 ? node : node.parentElement;
    return !!element && !!element.closest('[draggable=true], a[href]:not([draggable=false]), img:not([draggable=false])')
      && !element.isContentEditable;
  };
  const selectionUnit = clicks => clicks === 1 ? 'caret' : clicks === 2 ? 'word' : 'block';
  const selectField = (element, anchor, focus) => {
    const backward = focus[0] < anchor[0];
    const start = backward ? focus[0] : anchor[0];
    const end = backward ? anchor[1] : focus[1];
    if (supportsSelection(element)) element.setSelectionRange(start, end, backward ? 'backward' : 'forward');
    else host.__tbSetCaret(element, backward ? start : end);
  };
  const selectstart = node => fire(node, new __tbEventConstructor('selectstart', {
    bubbles: true, cancelable: true, composed: true,
  }));
  // https://w3c.github.io/selection-api/#user-interactions — Chromium: a click places the caret, a double click takes the word, a triple click the block, and shift extends
  const startSelection = (state, node, clicks, shift) => {
    state.selecting = null;
    const doc = node.ownerDocument || document;
    const selection = doc.getSelection();
    const { x, y } = state;
    if (isTextField(node)) {
      if (node.disabled) return;
      const count = clicks > 3 ? 3 : clicks;
      const found = host.__tbFieldSelectionAt(node, x, y, count);
      if (found === null || !selectstart(node)) return;
      if (selection) selection.removeAllRanges();
      let anchor = found;
      if (shift && supportsSelection(node)) {
        const kept = node.selectionDirection === 'backward' ? node.selectionEnd : node.selectionStart;
        anchor = [kept, kept];
      }
      selectField(node, anchor, found);
      state.selecting = { field: node, anchor, count };
      return;
    }
    const unit = selectionUnit(clicks);
    const found = host.__tbSelectionUnitAt(node, x, y, unit, null);
    if (found === null || !selection || !selectstart(found[0])) return;
    let anchor = found;
    if (shift && selection.rangeCount > 0 && selection.anchorNode !== null) {
      const { anchorNode, anchorOffset } = selection;
      anchor = [anchorNode, anchorOffset, anchorNode, anchorOffset];
      selection.setBaseAndExtent(anchorNode, anchorOffset, found[0], found[1]);
    } else {
      selection.setBaseAndExtent(found[0], found[1], found[2], found[3]);
      // https://w3c.github.io/selection-api/#dfn-directionless — Chromium gives a clicked selection no direction
      if (selection.anchorNode === found[0]) host.__tbSelectionSetRange(doc, ...found, 'none');
    }
    if (!isDraggable(node)) state.selecting = { doc, anchor, unit, within: editingRoot(anchor[0]) };
  };
  const dragSelection = state => {
    const dragged = state.selecting;
    if (!dragged) return;
    const { x, y } = state;
    if (dragged.field) {
      if (!isConnected(dragged.field)) return;
      const found = host.__tbFieldSelectionAt(dragged.field, x, y, dragged.count);
      if (found !== null) selectField(dragged.field, dragged.anchor, found);
      return;
    }
    const [startNode, startOffset, endNode, endOffset] = dragged.anchor;
    if (!isConnected(startNode) || !isConnected(endNode)) return;
    const hit = at(x, y);
    // https://drafts.csswg.org/css-ui-4/#content-selection — Chromium holds a drag over unselectable content, but takes an editable one to the edge of its editing host
    const target = dragged.within !== null && !host.__tbSelectable(hit) ? dragged.within : hit;
    const found = host.__tbSelectionUnitAt(target, x, y, dragged.unit, dragged.within);
    const selection = dragged.doc.getSelection();
    if (found === null || !selection) return;
    const [focusStart, focusStartOffset, focusEnd, focusEndOffset] = found;
    let backward;
    if (focusStart === startNode) {
      backward = focusStartOffset < startOffset;
    } else {
      backward = !!(startNode.compareDocumentPosition(focusStart) & Node.DOCUMENT_POSITION_PRECEDING);
    }
    if (backward) selection.setBaseAndExtent(endNode, endOffset, focusStart, focusStartOffset);
    else selection.setBaseAndExtent(startNode, startOffset, focusEnd, focusEndOffset);
  };
  const activate = state => host.__tbPointerRegister(document, state.pointerId, state.buttons !== 0);
  const overrideCapture = (state, target) => {
    state.captured = target;
    if (hovers(state)) host.__tbSetHoverOverride(document, target);
  };
  const captureEvent = (state, node, type, props) => fire(node, new __tbPointerEventConstructor(type,
    Object.assign(pointerInit(state, state.x, state.y, props), { cancelable: false })));
  // https://w3c.github.io/pointerevents/#process-pending-pointer-capture — Chromium fires the boundary events between the two
  const processPendingCapture = (state, props) => {
    let pending = host.__tbPendingCapture(document, state.pointerId);
    const active = state.captured;
    if (active === pending) return;
    if (active !== null) {
      overrideCapture(state, null);
      captureEvent(state, isConnected(active) ? active : document, 'lostpointercapture', props);
      pending = host.__tbPendingCapture(document, state.pointerId);
    }
    if (pending !== null) {
      overrideCapture(state, pending);
      pointAt(state, pending, props);
      captureEvent(state, pending, 'gotpointercapture', props);
      if (!isConnected(pending)) processPendingCapture(state, props);
    }
  };
  // https://w3c.github.io/pointerevents/#implicit-release-of-pointer-capture
  const releaseCapture = (state, props) => {
    host.__tbSetPendingCapture(document, state.pointerId, null);
    processPendingCapture(state, props);
  };
  const deactivate = state => {
    if (!hovers(state) && !state.buttons) host.__tbPointerRemove(document, state.pointerId);
  };
  const pointerItem = (state, item) => {
    if (item.type === 'pointerPosition') {
      state.x = item.x;
      state.y = item.y;
    } else if (item.type === 'pointerOver') {
      // https://w3c.github.io/pointerevents/#mapping-for-devices-that-support-hover — the pointer is in this frame's child, so this document only sees it enter the container
      state.x = item.x;
      state.y = item.y;
      activate(state);
      if (hovers(state)) pointAt(state, targetAt(state, item.x, item.y), screenPoint(item));
    } else if (item.type === 'pointerLeave') {
      host.__tbSetHover(document, -1, -1);
      pointAt(state, null, screenPoint(item));
    } else if (item.type === 'pointerMove') {
      // https://w3c.github.io/webdriver/#dfn-get-coordinates-relative-to-an-origin — the tick prelude resolves the origin into viewport coordinates
      const x = item.x || 0;
      const y = item.y || 0;
      state.x = x; state.y = y;
      // https://w3c.github.io/pointerevents/#mapping-for-devices-that-do-not-support-hover
      if (!hovers(state) && !state.buttons) return;
      const moveExtra = Object.assign(pointerProps(state, item), { modifiers: item.modifiers || 0 });
      activate(state);
      processPendingCapture(state, moveExtra);
      const hit = targetAt(state, x, y);
      const next = state.captured ?? hit;
      pointAt(state, next, moveExtra);
      fire(next, new __tbPointerEventConstructor('pointermove', pointerInit(state, x, y, moveExtra)));
      if (!preventMouseEvents.has(state.pointerType)) {
        const accepted = fire(next, new __tbMouseEventConstructor('mousemove', mouseInit(x, y, state.buttons, moveExtra)));
        if (accepted && state.buttons & 1) {
          dragSelection(state);
          if (state.listDrag) dragListBox(state, next);
        }
      }
      if (state.rangeDrag && isConnected(state.rangeDrag)) dragRange(state.rangeDrag, x, y);
    } else if (item.type === 'pointerDown') {
      if (item.x !== undefined) state.x = item.x;
      if (item.y !== undefined) state.y = item.y;
      const button = item.button || 0;
      if (state.buttons & buttonBit(button)) return;
      const detail = item.clickCount || clickCount(state, button);
      state.buttons |= buttonBit(button);
      state.pressed.push(button);
      const extra = Object.assign(pointerProps(state, item), {
        button: button, detail: detail, modifiers: item.modifiers || 0,
      });
      activate(state);
      processPendingCapture(state, extra);
      const hit = targetAt(state, state.x, state.y);
      const node = state.captured ?? hit;
      pointAt(state, node, extra);
      // https://w3c.github.io/pointerevents/#implicit-pointer-capture
      // https://w3c.github.io/pointerevents/#chorded-button-interactions
      const chorded = state.buttons !== buttonBit(button);
      if (!hovers(state) && !chorded && node) host.__tbSetPendingCapture(document, state.pointerId, node);
      state.pressOrigins[button] = node;
      if (button === 0) state.selecting = null;
      setActive(node);
      // https://w3c.github.io/pointerevents/#mapping-for-devices-that-support-hover
      const delivered = fire(node, new __tbPointerEventConstructor(chorded ? 'pointermove' : 'pointerdown',
        pointerInit(state, state.x, state.y, extra)));
      if (!delivered && !chorded) preventMouseEvents.add(state.pointerType);
      if (!preventMouseEvents.has(state.pointerType)) {
        const accepted = fire(node, new __tbMouseEventConstructor('mousedown', mouseInit(state.x, state.y, state.buttons, extra)));
        // https://w3c.github.io/uievents/#event-type-mousedown
        if (accepted) {
          host.__tbMouseFocus(state.path.find(isConnected) ?? document.documentElement);
          if (button === 0 && listBoxOptionAt(node)) {
            pressListBox(state, node, modifierInit(item.modifiers || 0));
          } else if (button === 0 && node && isConnected(node) && !isRange(node)) {
            startSelection(state, node, detail, modifierInit(item.modifiers || 0).shiftKey);
          }
        }
        if (accepted && button === 0 && isRange(node)) {
          state.rangeDrag = node;
          dragRange(node, state.x, state.y);
        }
      }
      if (button === 2) {
        fire(node, new __tbPointerEventConstructor('contextmenu', pointerInit(state, state.x, state.y, extra)));
      }
    } else if (item.type === 'pointerUp') {
      if (item.x !== undefined) state.x = item.x;
      if (item.y !== undefined) state.y = item.y;
      const button = item.button || 0;
      // https://w3c.github.io/webdriver/#dfn-dispatch-a-pointerup-action
      if (!(state.buttons & buttonBit(button))) return;
      const detail = item.clickCount || state.clicks || 1;
      const extra = Object.assign(pointerProps(state, item), {
        button: button, detail: detail, modifiers: item.modifiers || 0,
      });
      state.buttons &= ~buttonBit(button);
      if (button === 0) state.selecting = null;
      const pressed = state.pressed.indexOf(button);
      if (pressed !== -1) state.pressed.splice(pressed, 1);
      extra.pressure = item.pressure === undefined ? 0 : item.pressure;
      clearActive();
      activate(state);
      processPendingCapture(state, extra);
      const hit = targetAt(state, state.x, state.y);
      const captured = state.captured;
      const node = captured ?? hit;
      pointAt(state, node, extra);
      // https://w3c.github.io/pointerevents/#chorded-button-interactions
      fire(node, new __tbPointerEventConstructor(state.buttons ? 'pointermove' : 'pointerup',
        pointerInit(state, state.x, state.y, extra)));
      if (!hovers(state) && !state.buttons) {
        releaseCapture(state, extra);
        pointAt(state, null, extra);
      }
      // https://w3c.github.io/pointerevents/#mapping-for-devices-that-support-hover
      if (!preventMouseEvents.has(state.pointerType)) {
        fire(hovers(state) ? node : hit, new __tbMouseEventConstructor('mouseup', mouseInit(state.x, state.y, state.buttons, extra)));
      }
      if (button === 0) {
        endRangeDrag(state);
        endListBoxDrag(state);
      }
      if (!state.buttons) preventMouseEvents.delete(state.pointerType);
      // https://w3c.github.io/pointerevents/#implicit-release-of-pointer-capture — Chromium releases a mouse after its mouseup
      if (!state.buttons) releaseCapture(state, extra);
      // https://w3c.github.io/pointerevents/#the-click-auxclick-and-contextmenu-events
      const origin = state.pressOrigins[button] ?? null;
      state.pressOrigins[button] = null;
      const clicked = captured !== null && origin !== null ? captured : clickTarget(origin, node);
      // https://html.spec.whatwg.org/multipage/interaction.html#activation-behavior
      fire(clicked, new __tbPointerEventConstructor(button === 0 ? 'click' : 'auxclick',
        pointerInit(state, state.x, state.y, extra)));
      if (button === 0 && detail === 2) {
        fire(clicked, new __tbMouseEventConstructor('dblclick', mouseInit(state.x, state.y, 0, extra)));
      }
      if (captured !== null && !state.buttons && hovers(state) && isConnected(hit)) pointAt(state, hit, extra);
      deactivate(state);
    } else if (item.type === 'pointerCancel') {
      activate(state);
      processPendingCapture(state, {});
      fire(state.captured ?? at(state.x, state.y), new __tbPointerEventConstructor('pointercancel', pointerInit(state, state.x, state.y)));
      if (!preventMouseEvents.has(state.pointerType)) {
        host.__tbDispatchTrusted(new __tbMouseEventConstructor('mouseup', mouseInit(state.x, state.y, state.buttons)));
      }
      preventMouseEvents.delete(state.pointerType);
      state.buttons = 0;
      state.pressed.length = 0;
      state.pressOrigins.length = 0;
      state.selecting = null;
      endRangeDrag(state);
      endListBoxDrag(state);
      clearActive();
      activate(state);
      releaseCapture(state, {});
      // https://w3c.github.io/pointerevents/#the-pointercancel-event — Chromium sends a mouse no boundary events
      if (state.pointerType !== 'mouse') pointAt(state, null, {}, false);
      deactivate(state);
    } else throw new TypeError('unknown pointer action type: ' + item.type);
  };
  // https://w3c.github.io/webdriver/#keyboard-actions
  // https://w3c.github.io/uievents/#legacy-key-models
  const specialKeys = {
    '\uE000': ['Unidentified', '', 0, 0], '\uE001': ['Cancel', '', 0, 3],
    '\uE002': ['Help', 'Help', 0, 6], '\uE003': ['Backspace', 'Backspace', 0, 8],
    '\uE004': ['Tab', 'Tab', 0, 9], '\uE005': ['Clear', '', 0, 12],
    '\uE006': ['Enter', 'Enter', 0, 13], '\uE007': ['Enter', 'NumpadEnter', 1, 13],
    '\uE008': ['Shift', 'ShiftLeft', 1, 16], '\uE009': ['Control', 'ControlLeft', 1, 17],
    '\uE00A': ['Alt', 'AltLeft', 1, 18], '\uE00B': ['Pause', 'Pause', 0, 19],
    '\uE00C': ['Escape', 'Escape', 0, 27], '\uE00D': [' ', 'Space', 0, 32],
    '\uE00E': ['PageUp', 'PageUp', 0, 33], '\uE00F': ['PageDown', 'PageDown', 0, 34],
    '\uE010': ['End', 'End', 0, 35], '\uE011': ['Home', 'Home', 0, 36],
    '\uE012': ['ArrowLeft', 'ArrowLeft', 0, 37], '\uE013': ['ArrowUp', 'ArrowUp', 0, 38],
    '\uE014': ['ArrowRight', 'ArrowRight', 0, 39], '\uE015': ['ArrowDown', 'ArrowDown', 0, 40],
    '\uE016': ['Insert', 'Insert', 0, 45], '\uE017': ['Delete', 'Delete', 0, 46],
    '\uE018': [';', '', 0, 186], '\uE019': ['=', 'NumpadEqual', 3, 187],
    '\uE01A': ['0', 'Numpad0', 3, 96], '\uE01B': ['1', 'Numpad1', 3, 97],
    '\uE01C': ['2', 'Numpad2', 3, 98], '\uE01D': ['3', 'Numpad3', 3, 99],
    '\uE01E': ['4', 'Numpad4', 3, 100], '\uE01F': ['5', 'Numpad5', 3, 101],
    '\uE020': ['6', 'Numpad6', 3, 102], '\uE021': ['7', 'Numpad7', 3, 103],
    '\uE022': ['8', 'Numpad8', 3, 104], '\uE023': ['9', 'Numpad9', 3, 105],
    '\uE024': ['*', 'NumpadMultiply', 3, 106], '\uE025': ['+', 'NumpadAdd', 3, 107],
    '\uE026': [',', 'NumpadComma', 3, 108], '\uE027': ['-', 'NumpadSubtract', 3, 109],
    '\uE028': ['.', 'NumpadDecimal', 3, 110], '\uE029': ['/', 'NumpadDivide', 3, 111],
    '\uE031': ['F1', 'F1', 0, 112], '\uE032': ['F2', 'F2', 0, 113], '\uE033': ['F3', 'F3', 0, 114],
    '\uE034': ['F4', 'F4', 0, 115], '\uE035': ['F5', 'F5', 0, 116], '\uE036': ['F6', 'F6', 0, 117],
    '\uE037': ['F7', 'F7', 0, 118], '\uE038': ['F8', 'F8', 0, 119], '\uE039': ['F9', 'F9', 0, 120],
    '\uE03A': ['F10', 'F10', 0, 121], '\uE03B': ['F11', 'F11', 0, 122], '\uE03C': ['F12', 'F12', 0, 123],
    '\uE03D': ['Meta', 'MetaLeft', 1, 91], '\uE040': ['ZenkakuHankaku', '', 0, 0],
    '\uE050': ['Shift', 'ShiftRight', 2, 16], '\uE051': ['Control', 'ControlRight', 2, 17],
    '\uE052': ['Alt', 'AltRight', 2, 18], '\uE053': ['Meta', 'MetaRight', 2, 93],
    '\uE054': ['PageUp', 'Numpad9', 3, 33], '\uE055': ['PageDown', 'Numpad3', 3, 34],
    '\uE056': ['End', 'Numpad1', 3, 35], '\uE057': ['Home', 'Numpad7', 3, 36],
    '\uE058': ['ArrowLeft', 'Numpad4', 3, 37], '\uE059': ['ArrowUp', 'Numpad8', 3, 38],
    '\uE05A': ['ArrowRight', 'Numpad6', 3, 39], '\uE05B': ['ArrowDown', 'Numpad2', 3, 40],
    '\uE05C': ['Insert', 'Numpad0', 3, 45], '\uE05D': ['Delete', 'NumpadDecimal', 3, 46],
  };
  const punctCodes = {
    '`': ['Backquote', 192], '~': ['Backquote', 192], '!': ['Digit1', 49], '@': ['Digit2', 50],
    '#': ['Digit3', 51], '$': ['Digit4', 52], '%': ['Digit5', 53], '^': ['Digit6', 54],
    '&': ['Digit7', 55], '*': ['Digit8', 56], '(': ['Digit9', 57], ')': ['Digit0', 48],
    '-': ['Minus', 189], '_': ['Minus', 189], '=': ['Equal', 187], '+': ['Equal', 187],
    '[': ['BracketLeft', 219], '{': ['BracketLeft', 219], ']': ['BracketRight', 221],
    '}': ['BracketRight', 221], '\\': ['Backslash', 220], '|': ['Backslash', 220],
    ';': ['Semicolon', 186], ':': ['Semicolon', 186], '\'': ['Quote', 222], '"': ['Quote', 222],
    ',': ['Comma', 188], '<': ['Comma', 188], '.': ['Period', 190], '>': ['Period', 190],
    '/': ['Slash', 191], '?': ['Slash', 191], ' ': ['Space', 32], '\n': ['Enter', 13],
  };
  const keyOf = value => {
    if (specialKeys[value]) {
      const entry = specialKeys[value];
      return { key: entry[0], code: entry[1], location: entry[2], keyCode: entry[3] };
    }
    if (value.length === 1) {
      if (value >= 'a' && value <= 'z') {
        const upper = value.toUpperCase();
        return { key: value, code: 'Key' + upper, location: 0, keyCode: upper.charCodeAt(0) };
      }
      if (value >= 'A' && value <= 'Z') {
        return { key: value, code: 'Key' + value, location: 0, keyCode: value.charCodeAt(0) };
      }
      if (value >= '0' && value <= '9') {
        return { key: value, code: 'Digit' + value, location: 0, keyCode: value.charCodeAt(0) };
      }
      const punct = punctCodes[value];
      return {
        key: value === '\n' ? 'Enter' : value,
        code: punct ? punct[0] : '',
        location: 0,
        keyCode: punct ? punct[1] : 0,
      };
    }
    return { key: value, code: '', location: 0, keyCode: 0 };
  };
  // https://html.spec.whatwg.org/multipage/input.html#common-input-element-attributes
  const EDITABLE_TYPES = new Set([
    'text', 'search', 'tel', 'url', 'email', 'password',
    'date', 'month', 'week', 'time', 'datetime-local', 'number',
  ]);
  const TOGGLE_TYPES = new Set(['checkbox', 'radio']);
  const BUTTON_TYPES = new Set(['button', 'submit', 'reset', 'image', 'color', 'file']);
  // https://html.spec.whatwg.org/multipage/interaction.html#activation — the spec leaves the keys to the browser. As in Chromium, Enter follows a link and presses a button, and Space presses a button or a checkbox when it is released.
  const keyActivation = node => {
    if (!node || node.nodeType !== 1 || node.matches(':disabled')) return null;
    switch (node.localName) {
      case 'button':
        return 'button';
      case 'summary': {
        const details = node.parentElement;
        return details && details.localName === 'details'
          && details.querySelector(':scope > summary') === node ? 'button' : null;
      }
      case 'input':
        return BUTTON_TYPES.has(node.type) ? 'button' : TOGGLE_TYPES.has(node.type) ? 'toggle' : null;
      case 'a':
      case 'area':
        return node.hasAttribute('href') && !node.isContentEditable ? 'link' : null;
      default:
        return null;
    }
  };
  // https://html.spec.whatwg.org/multipage/interaction.html#focused-area-of-the-document — activeElement retargets, so input asks for the focused element itself
  const focusedElement = doc => host.__tbFocusedElement(doc);
  // https://html.spec.whatwg.org/multipage/webappapis.html#fire-a-synthetic-pointer-event
  const syntheticClick = (node, modifiers) => fire(node, new __tbPointerEventConstructor('click',
    Object.assign(mouseInit(0, 0, 0, { modifiers }), { pointerId: -1, pointerType: '' })));
  const textControl = (doc = document) => {
    const element = focusedElement(activeDocument(doc));
    if (!element) return null;
    const editable = element.tagName === 'TEXTAREA'
      || (element.tagName === 'INPUT' && EDITABLE_TYPES.has(element.type));
    if (!editable || element.matches(':disabled') || element.readOnly) return null;
    return element;
  };
  // https://html.spec.whatwg.org/multipage/form-control-infrastructure.html#default-button
  const isSubmitButton = element => element.tagName === 'BUTTON'
    ? element.type === 'submit'
    : element.tagName === 'INPUT' && (element.type === 'submit' || element.type === 'image');
  const defaultButton = form => {
    const controls = form.getRootNode().querySelectorAll('button, input');
    for (const element of controls) {
      if (element.form === form && isSubmitButton(element)) return element;
    }
    return null;
  };
  // https://html.spec.whatwg.org/multipage/form-control-infrastructure.html#implicit-submission
  const implicitSubmission = (doc = document) => {
    const element = focusedElement(activeDocument(doc));
    if (!element || element.matches(':disabled')) return;
    const submits = element.tagName === 'SELECT' || (element.tagName === 'INPUT'
      && (EDITABLE_TYPES.has(element.type) || TOGGLE_TYPES.has(element.type)));
    if (!submits) return;
    host.__tbCommitChange(element);
    const form = element.form;
    if (form === null) return;
    const button = defaultButton(form);
    if (button !== null) {
      if (button.matches(':disabled')) return;
      syntheticClick(button);
      return;
    }
    let blocking = 0;
    for (const control of form.elements) {
      if (control.tagName === 'INPUT' && EDITABLE_TYPES.has(control.type)) blocking += 1;
      if (blocking > 1) return;
    }
    host.__tbRequestSubmit(form);
  };
  // https://html.spec.whatwg.org/multipage/form-control-infrastructure.html#do-not-apply
  const supportsSelection = element =>
    element.tagName === 'TEXTAREA' || element.selectionStart !== null;
  // https://html.spec.whatwg.org/multipage/input.html#number-state-(type=number
  const editText = element =>
    element.tagName === 'INPUT' && element.type === 'number'
      ? (host.__tbNumberBuffer(element) ?? element.value)
      : element.value;
  const caretStart = element => {
    const text = editText(element);
    if (supportsSelection(element)) {
      return element.selectionStart === null || element.selectionStart === undefined
        ? text.length : element.selectionStart;
    }
    const position = host.__tbCaret(element);
    return position === null ? text.length : Math.min(position, text.length);
  };
  const caretEnd = element => {
    const text = editText(element);
    if (supportsSelection(element)) {
      return element.selectionEnd === null || element.selectionEnd === undefined
        ? text.length : element.selectionEnd;
    }
    const position = host.__tbCaret(element);
    return position === null ? text.length : Math.min(position, text.length);
  };
  const setCaret = (element, position) => {
    if (supportsSelection(element)) element.setSelectionRange(position, position);
    else host.__tbSetCaret(element, position);
  };
  // https://html.spec.whatwg.org/multipage/input.html#number-state-(type=number
  const NUMBER_INVALID = 0;
  const NUMBER_EMPTY = 1;
  const NUMBER_COMPLETE = 3;
  const NUMBER_TRAILING_DOT = 4;
  // https://w3c.github.io/input-events/#interface-InputEvent-Attributes
  const fireInput = (element, inputType, data, dataTransfer = null) => {
    fire(element, new __tbInputEventConstructor('input', {
      bubbles: true, composed: true, inputType: inputType, data: data,
      dataTransfer: dataTransfer,
    }));
  };
  // https://html.spec.whatwg.org/multipage/input.html#attr-input-maxlength
  const MAXLENGTH_TYPES = new Set(['text', 'search', 'url', 'tel', 'email', 'password']);
  // https://html.spec.whatwg.org/multipage/form-control-infrastructure.html#attr-fe-maxlength — like Chromium, the inserted text is cut to fit, never inside a surrogate pair
  const limitInsertion = (element, text, replaced) => {
    const multiline = element.tagName === 'TEXTAREA';
    if (!multiline && !MAXLENGTH_TYPES.has(element.type)) return text;
    const limit = element.maxLength;
    if (limit < 0) return text;
    const normalized = multiline ? text.replace(/\r\n?/g, '\n') : text.replace(/[\r\n]/g, '');
    let room = Math.max(0, limit - (element.value.length - replaced));
    if (normalized.length <= room) return normalized;
    const last = normalized.charCodeAt(room - 1);
    if (last >= 0xD800 && last <= 0xDBFF) room -= 1;
    return normalized.slice(0, room);
  };
  // https://w3c.github.io/uievents/#events-inputevents
  const replaceRange = (element, text, start, end, inputType, data) => {
    const before = new __tbInputEventConstructor('beforeinput', {
      bubbles: true, cancelable: true, composed: true, inputType: inputType, data: data,
    });
    if (!fire(element, before)) return;
    const inserted = limitInsertion(element, text, end - start);
    if (inserted === '' && text !== '' && start === end) return;
    if (data === text) data = inserted;
    text = inserted;
    host.__tbMarkUserEdited(element);
    if (element.tagName === 'INPUT' && element.type === 'number') {
      const buffer = editText(element);
      const value = buffer.slice(0, start) + text + buffer.slice(end);
      const state = host.__tbNumberBufferState(value);
      if (state === NUMBER_INVALID) return;
      host.__tbSetNumberBuffer(element, value);
      // https://html.spec.whatwg.org/multipage/input.html#number-state-(type=number
      let exposed = '';
      if (state === NUMBER_COMPLETE) {
        exposed = value.startsWith('+') ? value.slice(1) : value;
        host.__tbSetBadInput(element, false);
      } else if (state === NUMBER_TRAILING_DOT) {
        exposed = value.startsWith('+') ? value.slice(1, -1) : value.slice(0, -1);
        host.__tbSetBadInput(element, false);
      } else if (state === NUMBER_EMPTY) {
        host.__tbSetBadInput(element, false);
      } else {
        host.__tbSetBadInput(element, true);
      }
      host.__tbSetNativeValue(element, exposed);
      setCaret(element, start + text.length);
      fireInput(element, inputType, data);
      return;
    }
    const value = element.value.slice(0, start) + text + element.value.slice(end);
    // https://html.spec.whatwg.org/multipage/interaction.html#input-events
    host.__tbSetNativeValue(element, value);
    setCaret(element, start + text.length);
    fireInput(element, inputType, data);
  };
  const contentEditableHost = (doc = document) => {
    const element = focusedElement(activeDocument(doc));
    if (!element || !element.isContentEditable) return null;
    return element;
  };
  const placeContentEditableCaret = (element, atStart) => {
    const owner = element.ownerDocument || document;
    const view = owner.defaultView;
    const selection = view && typeof view.getSelection === 'function' ? view.getSelection() : null;
    if (!selection) return;
    const range = owner.createRange();
    range.selectNodeContents(element);
    range.collapse(atStart);
    selection.removeAllRanges();
    selection.addRange(range);
  };
  const selectedRange = element => {
    const view = (element.ownerDocument || document).defaultView;
    const selection = view && typeof view.getSelection === 'function' ? view.getSelection() : null;
    if (!selection || selection.rangeCount === 0) return null;
    const range = selection.getRangeAt(0);
    return element.contains(range.commonAncestorContainer) ? range : null;
  };
  const graphemeBoundary = (text, offset, forward) => host.__tbGraphemeBoundary(text, offset, forward);
  // https://w3c.github.io/input-events/#interface-InputEvent-Attributes — like Chromium, Backspace takes a CRLF or an emoji sequence whole and otherwise the last code point, so a combining mark goes alone
  const BACKSPACE_UNIT = /(?:\r\n|\p{Regional_Indicator}{2}|[#*0-9]\uFE0F?\u20E3|\p{Extended_Pictographic}(?:\uFE0F|\p{Emoji_Modifier})?(?:\u200D\p{Extended_Pictographic}(?:\uFE0F|\p{Emoji_Modifier})?)*(?:[\u{E0020}-\u{E007E}]+\u{E007F})?|[^\p{M}\p{Variation_Selector}]\p{Variation_Selector}|[^])$/u;
  const backspaceStart = (text, offset) => {
    const cluster = text.slice(graphemeBoundary(text, offset, false), offset);
    return offset - BACKSPACE_UNIT.exec(cluster)[0].length;
  };
  const extendDeletion = (range, text, inputType) => {
    if (!range.collapsed || text || range.startContainer.nodeType !== 3) return;
    const value = range.startContainer.nodeValue || '';
    if (inputType === 'deleteContentBackward' && range.startOffset > 0) {
      range.setStart(range.startContainer, backspaceStart(value, range.startOffset));
    } else if (inputType === 'deleteContentForward' && range.endOffset < value.length) {
      range.setEnd(range.endContainer, graphemeBoundary(value, range.endOffset, true));
    }
  };
  const endOfContents = element => {
    const range = (element.ownerDocument || document).createRange();
    range.selectNodeContents(element);
    range.collapse(false);
    return range;
  };
  // https://w3c.github.io/input-events/#dom-inputevent-gettargetranges
  const targetRange = (element, text, inputType) => {
    const selected = selectedRange(element);
    const range = selected === null ? endOfContents(element) : selected.cloneRange();
    extendDeletion(range, text, inputType);
    return new __tbStaticRange(range);
  };
  const replaceContentEditable = (element, text, inputType, data, dataTransfer = null) => {
    const owner = element.ownerDocument || document;
    const before = new __tbInputEventConstructor('beforeinput', {
      bubbles: true, cancelable: true, composed: true, inputType: inputType, data: data,
      dataTransfer: dataTransfer, targetRanges: [targetRange(element, text, inputType)],
    });
    const proceed = fire(element, before);
    host.__tbClearTargetRanges(before);
    if (!proceed) return;
    const insertFragment = (range, value) => {
      const parts = value.split('\n');
      let last = null;
      for (let i = 0; i < parts.length; i++) {
        if (i > 0) {
          const br = owner.createElement('br');
          range.insertNode(br);
          range.setStartAfter(br);
          range.collapse(true);
          last = br;
        }
        if (parts[i]) {
          const textNode = owner.createTextNode(parts[i]);
          range.insertNode(textNode);
          range.setStartAfter(textNode);
          range.collapse(true);
          last = textNode;
        }
      }
      return last;
    };
    const range = selectedRange(element);
    if (range !== null) {
      extendDeletion(range, text, inputType);
      range.deleteContents();
      if (text) insertFragment(range, text);
    } else if (text) {
      insertFragment(endOfContents(element), text);
    }
    fireInput(element, inputType, data, dataTransfer);
  };
  const insertText = (text, doc = document) => {
    const element = textControl(doc);
    if (element) {
      const start = caretStart(element);
      const end = Math.max(start, caretEnd(element));
      replaceRange(element, text, start, end, 'insertText', text);
      return;
    }
    const editable = contentEditableHost(doc);
    if (editable) replaceContentEditable(editable, text, 'insertText', text);
  };
  const deleteText = (backwards, doc = document) => {
    const element = textControl(doc);
    if (element) {
      const length = editText(element).length;
      const start = caretStart(element);
      const end = Math.max(start, caretEnd(element));
      if (start === end) {
        if (backwards && start === 0) return;
        if (!backwards && end === length) return;
        const value = editText(element);
        const from = backwards ? backspaceStart(value, start) : start;
        const to = backwards ? end : graphemeBoundary(value, end, true);
        replaceRange(element, '', from, to, backwards ? 'deleteContentBackward' : 'deleteContentForward', null);
      } else {
        replaceRange(element, '', start, end, 'deleteContentBackward', null);
      }
      return;
    }
    const editable = contentEditableHost(doc);
    if (editable) {
      replaceContentEditable(editable, '', backwards ? 'deleteContentBackward' : 'deleteContentForward', null);
    }
  };
  // https://w3c.github.io/clipboard-apis/#clipboard-actions — UA-defined: Ctrl or Meta with A, C, X, V, and a clipboard private to the renderer
  let clipboardText = '';
  const editingShortcut = (key, doc) => {
    const element = textControl(doc);
    if (element) {
      const text = editText(element);
      const start = caretStart(element);
      const end = Math.max(start, caretEnd(element));
      if (key === 'a') {
        if (supportsSelection(element)) element.setSelectionRange(0, text.length);
        else host.__tbSetCaret(element, text.length);
        return true;
      }
      if (key === 'c' || key === 'x') {
        if (start === end) return true;
        clipboardText = text.slice(start, end);
        if (key === 'x') replaceRange(element, '', start, end, 'deleteByCut', null);
        return true;
      }
      if (key === 'v') {
        replaceRange(element, clipboardText, start, end, 'insertFromPaste', clipboardText);
        return true;
      }
      return false;
    }
    // https://w3c.github.io/selection-api/#dom-selection-tostring
    const view = doc.defaultView;
    const selection = view && typeof view.getSelection === 'function' ? view.getSelection() : null;
    const editable = contentEditableHost(doc);
    const selected = selection === null ? '' : selection.toString();
    if (key === 'a') {
      if (selection === null) return false;
      const range = doc.createRange();
      range.selectNodeContents(editable || doc.body || doc.documentElement);
      selection.removeAllRanges();
      selection.addRange(range);
      return true;
    }
    if (key === 'c') {
      if (selected !== '') clipboardText = selected;
      return selected !== '' || editable !== null;
    }
    // https://w3c.github.io/input-events/#interface-InputEvent-Attributes
    if (key === 'x') {
      if (editable === null) return false;
      if (selected !== '') clipboardText = selected;
      replaceContentEditable(editable, '', 'deleteByCut', null);
      return true;
    }
    if (key === 'v') {
      if (editable === null) return false;
      const dataTransfer = new __tbDataTransferConstructor();
      dataTransfer.setData('text/plain', clipboardText);
      replaceContentEditable(editable, clipboardText, 'insertFromPaste', null, dataTransfer);
      return true;
    }
    return false;
  };
  // https://w3c.github.io/selection-api/#dom-selection-modify — like Chromium, the caret stays in its editing host
  const moveEditableCaret = (element, direction, extend) => {
    const selection = (element.ownerDocument || document).getSelection();
    if (!selection || selection.rangeCount === 0) return;
    const { anchorNode, anchorOffset, focusNode, focusOffset } = selection;
    selection.modify(extend ? 'extend' : 'move', direction, 'character');
    if (!element.contains(selection.focusNode)) {
      selection.setBaseAndExtent(anchorNode, anchorOffset, focusNode, focusOffset);
    }
  };
  const moveCaret = (to, extend, doc = document) => {
    const element = textControl(doc);
    if (!element) {
      const editable = contentEditableHost(doc);
      if (editable && (to === 'left' || to === 'right')) moveEditableCaret(editable, to, extend);
      return;
    }
    const value = editText(element);
    const start = caretStart(element);
    const end = Math.max(start, caretEnd(element));
    const backward = supportsSelection(element) && element.selectionDirection === 'backward';
    const anchor = backward ? end : start;
    const focus = backward ? start : end;
    let position;
    if (to === 'home') position = 0;
    else if (to === 'end') position = value.length;
    else if (!extend && start !== end) position = to === 'left' ? start : end;
    else if (to === 'left') position = focus === 0 ? 0 : graphemeBoundary(value, focus, false);
    else position = graphemeBoundary(value, focus, true);
    if (extend && supportsSelection(element)) {
      element.setSelectionRange(Math.min(anchor, position), Math.max(anchor, position),
        position < anchor ? 'backward' : 'forward');
    } else {
      setCaret(element, position);
    }
  };
  // https://html.spec.whatwg.org/multipage/form-elements.html#the-input-element:radio-button-group
  const radioArrow = direction => {
    const current = focusedElement(document);
    if (!current || current.localName !== 'input' || current.type !== 'radio') return false;
    if (current.name === '') return true;
    const radios = Array.from(current.getRootNode().querySelectorAll('input[type=radio]')).filter(radio =>
      radio.name === current.name && radio.form === current.form && !radio.matches(':disabled'));
    const index = radios.indexOf(current);
    if (index < 0) return true;
    const next = radios[(index + direction + radios.length) % radios.length];
    next.focus();
    next.click();
    return true;
  };
  // https://html.spec.whatwg.org/multipage/form-elements.html#send-select-update-notifications
  const selectednessOf = select => Array.from(select.options, option => option.selected);
  const notifySelectUpdate = (select, before) => {
    if (selectednessOf(select).every((selected, index) => selected === before[index])) return;
    fire(select, new __tbEventConstructor('input', { bubbles: true, composed: true }));
    fire(select, new __tbEventConstructor('change', { bubbles: true }));
  };
  // https://html.spec.whatwg.org/multipage/rendering.html#the-select-element-2
  const isListBox = select => select.multiple || select.size > 1;
  const selectListItems = select => {
    const options = new Set(select.options);
    return Array.from(select.querySelectorAll('optgroup, hr, option'))
      .filter(item => item.tagName !== 'OPTION' || options.has(item));
  };
  const isSelectableOption = (select, item) => item.tagName === 'OPTION' && !item.matches(':disabled')
    && !(isListBox(select) ? getComputedStyle(item).display === 'none' : item.hidden);
  const nextSelectableOption = (select, items, index, direction, skip) => {
    let found = null;
    for (let i = index + direction; i >= 0 && i < items.length; i += direction) {
      skip -= 1;
      if (!isSelectableOption(select, items[i])) continue;
      found = items[i];
      if (skip <= 0) break;
    }
    return found;
  };
  const selectOnly = (select, chosen) => {
    for (const option of select.options) {
      if (option !== chosen && option.selected) option.selected = false;
    }
    chosen.selected = true;
  };
  const listBoxStates = host.slots('list box selection state');
  const listBoxState = (select, direction) => {
    const flags = selectednessOf(select);
    const state = listBoxStates.get(select);
    if (state && state.flags.length === flags.length
        && state.flags.every((selected, index) => selected === flags[index])) return state;
    const selected = Array.from(select.selectedOptions);
    const start = (direction > 0 ? selected[selected.length - 1] : selected[0]) || null;
    return { anchor: start, end: start, active: true, nonContiguous: false, cache: flags, flags: flags };
  };
  const saveListBoxState = (select, state) => {
    state.flags = selectednessOf(select);
    listBoxStates.set(select, state);
  };
  const toggleListBoxOption = (select, state) => {
    const before = selectednessOf(select);
    const option = state.end;
    if (!option.matches(':disabled')) option.selected = !option.selected;
    state.anchor = option;
    state.active = option.selected;
    state.cache = selectednessOf(select);
    saveListBoxState(select, state);
    notifySelectUpdate(select, before);
  };
  const selectListBoxRange = (select, state, deselectOthers) => {
    const options = Array.from(select.options);
    const from = options.indexOf(state.anchor);
    const to = options.indexOf(state.end);
    options.forEach((option, index) => {
      if (option.matches(':disabled')) return;
      const inRange = index >= Math.min(from, to) && index <= Math.max(from, to);
      const selected = inRange ? state.active : !deselectOthers && !!state.cache[index];
      if (option.selected !== selected) option.selected = selected;
    });
  };
  // https://html.spec.whatwg.org/multipage/form-elements.html#the-select-element — the spec leaves the gestures to the browser, so these are Chromium's
  const listBoxOptionAt = node => {
    const option = node && node.nodeType === 1 && isConnected(node) ? node.closest('option') : null;
    const select = option ? option.closest('select') : null;
    return select && isListBox(select) && !select.matches(':disabled') && !option.matches(':disabled')
      ? { select, option } : null;
  };
  const pressListBox = (pointer, node, modifiers) => {
    const pressed = listBoxOptionAt(node);
    if (!pressed) return;
    const { select, option } = pressed;
    const toggle = select.multiple && (modifiers.ctrlKey || modifiers.metaKey);
    const extend = select.multiple && modifiers.shiftKey;
    const before = selectednessOf(select);
    const state = listBoxState(select, -1);
    state.active = !(toggle && option.selected);
    state.nonContiguous = false;
    if (!extend && !toggle) selectOnly(select, option);
    option.selected = state.active;
    if (!extend || !state.anchor || !Array.from(select.options).includes(state.anchor)) {
      state.anchor = option;
      state.cache = selectednessOf(select);
    }
    state.end = option;
    selectListBoxRange(select, state, !toggle);
    saveListBoxState(select, state);
    pointer.listDrag = { select, before };
  };
  const dragListBox = (pointer, node) => {
    const over = listBoxOptionAt(node);
    if (!over || over.select !== pointer.listDrag.select) return;
    const { select, option } = over;
    const state = listBoxState(select, -1);
    if (state.end === option) return;
    if (!select.multiple) state.anchor = option;
    state.end = option;
    selectListBoxRange(select, state, !select.multiple);
    saveListBoxState(select, state);
  };
  // https://html.spec.whatwg.org/multipage/form-elements.html#send-select-update-notifications
  const endListBoxDrag = pointer => {
    const drag = pointer.listDrag;
    if (!drag) return;
    pointer.listDrag = null;
    if (isConnected(drag.select)) notifySelectUpdate(drag.select, drag.before);
  };
  const moveListBoxSelection = (select, state, end, modifiers) => {
    const before = selectednessOf(select);
    state.nonContiguous = select.multiple && modifiers.ctrlKey;
    const selectNew = !select.multiple || modifiers.shiftKey || !state.nonContiguous;
    const deselectOthers = !select.multiple || (!modifiers.shiftKey && selectNew);
    if (selectNew) state.active = true;
    state.end = end;
    const options = Array.from(select.options);
    if (!state.anchor || deselectOthers || !options.includes(state.anchor)) {
      if (deselectOthers) {
        for (const option of options) if (option !== end && option.selected) option.selected = false;
      }
      state.anchor = end;
      state.cache = selectednessOf(select);
    }
    if (selectNew) selectListBoxRange(select, state, deselectOthers);
    if (end.scrollIntoView) end.scrollIntoView({ block: 'nearest', inline: 'nearest', behavior: 'instant' });
    saveListBoxState(select, state);
    notifySelectUpdate(select, before);
  };
  const SELECT_KEY_DIRECTIONS = { ArrowDown: 1, ArrowUp: -1, PageDown: 1, PageUp: -1, Home: -1, End: 1 };
  const menuListKeyDown = (select, key, modifiers) => {
    if (modifiers.shiftKey || modifiers.ctrlKey || modifiers.altKey || modifiers.metaKey) return false;
    const items = selectListItems(select);
    const current = items.indexOf(select.options[select.selectedIndex]);
    let option;
    if (key === 'ArrowDown' || key === 'ArrowRight') option = nextSelectableOption(select, items, current, 1, 1);
    else if (key === 'ArrowUp' || key === 'ArrowLeft') option = nextSelectableOption(select, items, current, -1, 1);
    else if (key === 'PageDown') option = nextSelectableOption(select, items, current, 1, 3);
    else if (key === 'PageUp') option = nextSelectableOption(select, items, current, -1, 3);
    else if (key === 'Home') option = nextSelectableOption(select, items, -1, 1, 1);
    else if (key === 'End') option = nextSelectableOption(select, items, items.length, -1, 1);
    else return false;
    if (option) {
      const before = selectednessOf(select);
      selectOnly(select, option);
      notifySelectUpdate(select, before);
    }
    return true;
  };
  const listBoxKeyDown = (select, key, modifiers) => {
    const direction = SELECT_KEY_DIRECTIONS[key];
    const state = listBoxState(select, direction || 1);
    if (key === ' ' && select.multiple && modifiers.ctrlKey && state.end) {
      toggleListBoxOption(select, state);
      return true;
    }
    if (!direction) return false;
    const items = selectListItems(select);
    const current = items.indexOf(state.end);
    let end;
    if (key === 'Home') end = nextSelectableOption(select, items, -1, 1, 1);
    else if (key === 'End') end = nextSelectableOption(select, items, items.length, -1, 1);
    else if (key === 'PageDown' || key === 'PageUp') {
      const edge = direction > 0 ? 0 : items.length - 1;
      const pageSize = (select.size || 4) - 1;
      const skip = pageSize + (direction > 0 ? current : edge - current);
      end = nextSelectableOption(select, items, edge, direction, skip);
    } else {
      const from = current < 0 && direction < 0 ? items.length : current;
      end = nextSelectableOption(select, items, from, direction, 1);
    }
    if (!end) return false;
    moveListBoxSelection(select, state, end, modifiers);
    return true;
  };
  const selectKeyDown = (select, key, modifiers) => isListBox(select)
    ? listBoxKeyDown(select, key, modifiers) : menuListKeyDown(select, key, modifiers);
  const typeAheadStates = host.slots('select type-ahead state');
  const TYPE_AHEAD_TIMEOUT = 1000;
  const foldForTypeAhead = text => text.normalize('NFD').replace(/\p{M}/gu, '').toLowerCase();
  const selectTypeAhead = (select, character, time) => {
    const state = typeAheadStates.get(select) || { buffer: '', repeating: '', time: time };
    if (time - state.time > TYPE_AHEAD_TIMEOUT) state.buffer = '';
    state.time = time;
    state.buffer += character;
    typeAheadStates.set(select, state);
    let prefix = character;
    let offset = 1;
    if (character !== state.repeating) {
      prefix = state.buffer;
      if (state.buffer.length > 1) {
        state.repeating = '';
        offset = 0;
      } else {
        state.repeating = character;
      }
    }
    const items = selectListItems(select);
    const current = Math.max(0, items.indexOf(select.options[select.selectedIndex]));
    const wanted = foldForTypeAhead(prefix);
    for (let i = 0; i < items.length; i += 1) {
      const item = items[(current + offset + i) % items.length];
      if (item.tagName !== 'OPTION' || item.matches(':disabled')
          || !foldForTypeAhead(item.label.trimStart()).startsWith(wanted)) continue;
      const before = selectednessOf(select);
      selectOnly(select, item);
      if (isListBox(select)) {
        saveListBoxState(select, {
          anchor: item, end: item, active: true, nonContiguous: false, cache: selectednessOf(select),
        });
      }
      notifySelectUpdate(select, before);
      return;
    }
  };
  const selectKeyPress = (select, text, time) => {
    const state = select.multiple ? listBoxState(select, 1) : null;
    if (text === ' ' && state && state.nonContiguous && state.end) toggleListBoxOption(select, state);
    else selectTypeAhead(select, text, time);
  };
  // https://w3c.github.io/webdriver/#keyboard-actions
  const keyItem = (item, down, target, source) => {
    const value = item.value === undefined ? '' : String(item.value);
    const info = keyOf(value);
    const doc = target && target.doc ? target.doc : document;
    const keyTarget = () => target && target.node ? target.node
      : focusedElement(activeDocument(doc));
    const node = keyTarget();
    const mods = modifierInit(item.modifiers || 0);
    const resolveKey = () => (modifierInit().shiftKey && info.key.length === 1 && info.key >= 'a' && info.key <= 'z')
      ? info.key.toUpperCase()
      : info.key;
    const keyEvent = type => {
      const resolvedKey = resolveKey();
      const charCode = type === 'keypress'
        ? (resolvedKey === 'Enter' ? 13 : resolvedKey.charCodeAt(0))
        : 0;
      const keyCode = type === 'keypress' ? charCode : info.keyCode;
      return new __tbKeyboardEventConstructor(type, Object.assign({
        bubbles: true,
        cancelable: true,
        composed: true,
        key: resolvedKey,
        code: info.code,
        location: info.location,
        keyCode: keyCode,
        charCode: charCode,
        which: keyCode,
      }, modifierInit(item.modifiers || 0)));
    };
    if (down) {
      host.__tbKeyDown(value, source);
      if (!fire(node, keyEvent('keydown'))) return;
      const activation = keyActivation(node);
      if (activation === 'link' && info.key === 'Enter') {
        syntheticClick(node, item.modifiers);
        return;
      }
      if (info.key === ' ' && (activation === 'button' || activation === 'toggle') && keyTarget() === node) {
        setActive(node);
        // https://html.spec.whatwg.org/multipage/interaction.html#focus-update-steps — Chromium drops a pending Space press with the focus
        host.__tbArmKeyPress(node);
      } else if (value === '\uE004') {
        clearActive();
        host.__tbFocusNext(mods.shiftKey);
        return;
      } else if (node && node.tagName === 'SELECT' && selectKeyDown(node, info.key, mods)) {
        return;
      } else if (isRange(node) && !mods.ctrlKey && !mods.altKey && !mods.metaKey
          && rangeKeyDown(node, info.key)) {
        return;
      } else if ((info.key === 'ArrowUp' || info.key === 'ArrowDown')
          && !mods.ctrlKey && !mods.altKey && !mods.metaKey
          && node && node.tagName === 'INPUT' && node.type === 'number' && textControl(doc) === node) {
        numberKeyDown(node, info.key);
        return;
      } else if (value === '\uE015') {
        radioArrow(1);
        return;
      } else if (value === '\uE013') {
        radioArrow(-1);
        return;
      } else if (value === '\uE003') {
        deleteText(true, doc);
        return;
      } else if (value === '\uE017' || value === '\uE05D') {
        deleteText(false, doc);
        return;
      } else if (value === '\uE011' || value === '\uE057') {
        moveCaret('home', mods.shiftKey, doc);
        return;
      } else if (value === '\uE010' || value === '\uE056') {
        moveCaret('end', mods.shiftKey, doc);
        return;
      } else if (value === '\uE012' || value === '\uE058') {
        moveCaret('left', mods.shiftKey, doc);
        return;
      } else if (value === '\uE014' || value === '\uE05A') {
        moveCaret('right', mods.shiftKey, doc);
        return;
      }
      // https://w3c.github.io/webdriver/#dfn-dispatch-a-keydown-action
      const printable = resolveKey();
      if ((mods.ctrlKey || mods.metaKey) && !mods.altKey && printable.length === 1
          && editingShortcut(printable.toLowerCase(), doc)) {
        return;
      }
      const text = value === '\uE00D' ? ' '
        : (value === '\uE006' || value === '\uE007') ? '\n'
        : (!specialKeys[value] || printable.length === 1) ? printable : null;
      if (text === null) return;
      const pressTarget = keyTarget();
      const keypress = keyEvent('keypress');
      if (!fire(pressTarget, keypress)) return;
      if (mods.ctrlKey || mods.altKey || mods.metaKey) return;
      if (pressTarget && pressTarget.tagName === 'SELECT' && text !== '\n') {
        selectKeyPress(pressTarget, text, keypress.timeStamp);
        return;
      }
      const pressed = keyActivation(pressTarget);
      // https://html.spec.whatwg.org/multipage/interaction.html#activation — a button or checkbox is pressed even where it is editable
      if (pressed === 'button' || pressed === 'toggle') {
        if (text !== '\n') return;
        if (pressed === 'button') syntheticClick(pressTarget, item.modifiers);
        else implicitSubmission(doc);
      } else if (text === '\n') {
        const element = textControl(doc);
        if (element && element.tagName === 'TEXTAREA') insertText('\n', doc);
        else if (!element && contentEditableHost(doc)) insertText('\n', doc);
        else {
          // https://w3c.github.io/input-events/#interface-InputEvent-Attributes — canceling it stops only the line break, which a one-line field never takes, so change and submission go on as in Firefox
          if (element && (element.type === 'number' || MAXLENGTH_TYPES.has(element.type))) {
            fire(element, new __tbInputEventConstructor('beforeinput', {
              bubbles: true, cancelable: true, composed: true, inputType: 'insertLineBreak',
            }));
          }
          implicitSubmission(doc);
        }
      } else {
        insertText(text, doc);
      }
    } else {
      // https://w3c.github.io/webdriver/#dfn-dispatch-a-keyup-action
      if (!host.__tbKeyUp(value)) return;
      const accepted = fire(node, keyEvent('keyup'));
      if (info.key === ' ' && host.__tbTakeKeyPress(node)) {
        clearActive();
        if (accepted && keyActivation(node) !== null) {
          syntheticClick(node, item.modifiers);
        }
      }
    }
  };
  // https://drafts.csswg.org/cssom-view/#scrolling-events — answers whether no box of this frame could take the scroll
  const scrollFrom = (node, dx, dy) => {
    for (let current = node; current && current.nodeType === 1; current = current.parentElement) {
      if (current === document.documentElement || current === document.body) break;
      const canScrollY = dy !== 0 && current.scrollHeight > current.clientHeight;
      const canScrollX = dx !== 0 && current.scrollWidth > current.clientWidth;
      if ((canScrollY || canScrollX) && typeof current.scrollBy === 'function') {
        const beforeX = current.scrollLeft;
        const beforeY = current.scrollTop;
        current.scrollBy(dx, dy);
        if (current.scrollLeft !== beforeX || current.scrollTop !== beforeY) return false;
      }
    }
    const beforeX = globalThis.scrollX;
    const beforeY = globalThis.scrollY;
    globalThis.scrollBy(dx, dy);
    return globalThis.scrollX === beforeX && globalThis.scrollY === beforeY;
  };
  const wheelItem = item => {
    const x = item.x || 0;
    const y = item.y || 0;
    const dx = item.deltaX || 0;
    const dy = item.deltaY || 0;
    const node = at(x, y);
    if (!node) return false;
    // https://w3c.github.io/uievents/#events-wheel
    const accepted = fire(node, new __tbWheelEventConstructor('wheel', mouseInit(x, y, 0, {
      deltaX: dx, deltaY: dy, ...screenPoint(item),
    })));
    return accepted && scrollFrom(node, dx, dy);
  };
  // https://w3c.github.io/webdriver/#element-click
  host.__tbWebDriverElementClick = function(element) {
    if (!element || typeof element.getBoundingClientRect !== 'function') return 'stale';
    if (typeof element.checkVisibility === 'function' && !element.checkVisibility()) {
      return 'not_interactable';
    }
    const style = typeof getComputedStyle === 'function' ? getComputedStyle(element) : null;
    if (style && style.pointerEvents === 'none') return 'not_interactable';
    const viewport = () => ({
      width: globalThis.innerWidth || 800,
      height: globalThis.innerHeight || 600,
    });
    let size = viewport();
    let rect = element.getBoundingClientRect();
    if (!(rect.width > 0) || !(rect.height > 0)) return 'not_interactable';
    const visible = () => rect.right > 0 && rect.bottom > 0
      && rect.left < size.width && rect.top < size.height;
    if (!visible() && typeof element.scrollIntoView === 'function') {
      element.scrollIntoView({ block: 'center', inline: 'center', behavior: 'instant' });
      size = viewport();
      rect = element.getBoundingClientRect();
    }
    if (!visible()) return 'not_interactable';
    const left = Math.max(0, rect.left);
    const top = Math.max(0, rect.top);
    const right = Math.min(size.width, rect.right);
    const bottom = Math.min(size.height, rect.bottom);
    if (!(right > left) || !(bottom > top)) return 'not_interactable';
    const x = (left + right) / 2;
    const y = (top + bottom) / 2;
    const owner = element.ownerDocument || document;
    let hit = typeof owner.elementFromPoint === 'function' ? owner.elementFromPoint(x, y) : null;
    while (hit && hit.shadowRoot && typeof hit.shadowRoot.elementFromPoint === 'function') {
      const inner = hit.shadowRoot.elementFromPoint(x, y);
      if (!inner || inner === hit) break;
      hit = inner;
    }
    if (!hit) return 'not_interactable';
    const shadowIncludingContains = (root, target) => {
      for (let node = target; node;) {
        if (node === root) return true;
        node = node.nodeType === 11 && node.host ? node.host : node.parentNode;
      }
      return false;
    };
    if (!shadowIncludingContains(element, hit)) {
      if (shadowIncludingContains(hit, element)) return 'not_interactable';
      return 'intercepted';
    }
    return [x, y];
  };
  const activeDocument = (doc = document) => {
    const element = focusedElement(doc);
    if (element && (element.localName === 'iframe' || element.localName === 'frame')
        && element.contentDocument) {
      return element.contentDocument;
    }
    return doc;
  };
  // https://w3c.github.io/webdriver/#element-send-keys
  const uploadFiles = (element, files, append, strict) => {
    if (!element || element.tagName !== 'INPUT' || element.type !== 'file') return 'stale';
    if (strict) {
      if (typeof element.checkVisibility === 'function' && !element.checkVisibility()) {
        return 'not_interactable';
      }
      try { element.focus(); } catch (error) {}
      if (focusedElement(document) !== element) return 'not_interactable';
    }
    const decode = text => {
      const binary = globalThis.atob(text);
      const bytes = new Uint8Array(binary.length);
      for (let index = 0; index < binary.length; index++) bytes[index] = binary.charCodeAt(index);
      return bytes;
    };
    const prevPaths = uploadPaths.get(element) || [];
    const selected = [];
    const nextPaths = [];
    if (append) {
      const current = element.files;
      for (let index = 0; index < current.length; index++) selected.push(current[index]);
      for (let index = 0; index < prevPaths.length; index++) nextPaths.push(prevPaths[index]);
    }
    for (const file of files) {
      selected.push(new File([decode(file.data)], file.name, {
        type: file.type, lastModified: file.lastModified,
      }));
      nextPaths.push(file.path !== undefined ? file.path : file.name);
    }
    const sameSelection = nextPaths.length === prevPaths.length
      && nextPaths.every((p, idx) => p === prevPaths[idx]);
    element.files = host.__tbCreateFileList(selected);
    uploadPaths.set(element, nextPaths);
    if (sameSelection) {
      fire(element, new __tbEventConstructor('cancel', { bubbles: true }));
    } else {
      fire(element, new __tbEventConstructor('input', { bubbles: true, composed: true }));
      fire(element, new __tbEventConstructor('change', { bubbles: true }));
    }
    return 'ok';
  };
  // https://w3c.github.io/webdriver/#element-send-keys
  const sendKeys = (element, text) => {
    if (!element || typeof element.focus !== 'function') return 'not_interactable';
    const doc = element.ownerDocument || document;
    const rect = element.getBoundingClientRect();
    const view = doc.defaultView || globalThis;
    if (rect.width > 0 && rect.height > 0
        && (rect.bottom <= 0 || rect.right <= 0
            || rect.top >= (view.innerHeight || 0) || rect.left >= (view.innerWidth || 0))) {
      if (typeof element.scrollIntoView === 'function') {
        element.scrollIntoView({ block: 'center', inline: 'center', behavior: 'instant' });
      }
    }
    const localName = element.localName;
    let eventDoc = doc;
    let node = element;
    if (localName === 'iframe' || localName === 'frame') {
      host.__tbWebDriverSetActiveElement(element);
      eventDoc = element.contentDocument || doc;
      node = null;
    } else if (element === doc.body || element === doc.documentElement) {
      node = null;
    } else {
      // https://w3c.github.io/webdriver/#element-send-keys — a shadow host holds the focus its shadow tree has
      const holdsFocus = () => focusedElement(doc) === element || doc.activeElement === element;
      const alreadyFocused = holdsFocus();
      const selectionInside = () => {
        const docView = doc.defaultView;
        const selection = docView && typeof docView.getSelection === 'function' ? docView.getSelection() : null;
        const range = selection && selection.rangeCount > 0 ? selection.getRangeAt(0) : null;
        return !!(range && element.contains(range.commonAncestorContainer));
      };
      if (!alreadyFocused) {
        const heldSelection = selectionInside();
        try { element.focus(); } catch (error) {}
        if (!holdsFocus()) return 'not_interactable';
        const editable = (element.tagName === 'INPUT' || element.tagName === 'TEXTAREA')
          ? !element.readOnly && !element.matches(':disabled')
          : element.isContentEditable;
        if (editable) {
          if (element.tagName === 'INPUT' || element.tagName === 'TEXTAREA') {
            try { element.setSelectionRange(element.value.length, element.value.length); } catch (error) {}
          } else if (!heldSelection) {
            // https://w3c.github.io/webdriver/#element-send-keys — like ChromeDriver and geckodriver, a selection already inside the host stays
            placeContentEditableCaret(element, false);
          }
        }
      }
      if (element.isContentEditable && !selectionInside()) {
        placeContentEditableCaret(element, true);
      }
      node = focusedElement(doc);
    }
    const target = { node: node, doc: eventDoc };
    for (const character of String(text)) {
      keyItem({ type: 'keyDown', value: character }, true, target, 'keyboard');
      keyItem({ type: 'keyUp', value: character }, false, target, 'keyboard');
    }
    return 'ok';
  };
  // https://w3c.github.io/webdriver/#dfn-dispatch-tick-actions
  const dispatchAction = (source, item) => {
    if (!item || item.type === 'pause') return;
    if (source.type === 'pointer') {
      const parameters = source.parameters || {};
      pointerItem(pointerState(source.id, parameters.pointerType), item);
    } else if (source.type === 'key') {
      if (item.type === 'keyDown') keyItem(item, true, null, source.id);
      else if (item.type === 'keyUp') keyItem(item, false, null, source.id);
      else if (item.type === 'insertText') insertText(String(item.value === undefined ? '' : item.value));
      else throw new TypeError('unknown key action type: ' + item.type);
    } else if (source.type === 'wheel') {
      if (item.type !== 'scroll') throw new TypeError('unknown wheel action type: ' + item.type);
      return wheelItem(item);
    } else if (source.type !== 'none') {
      throw new TypeError('unknown action source type: ' + source.type);
    }
    return false;
  };
  const resetInputState = () => {
    // https://w3c.github.io/webdriver/#release-actions — only the input state is reset; the pointer still rests on its target and leaves it on the next move
    for (const id of pointerIds) {
      const state = pointerStates.get(id);
      if (hovers(state)) restingPointers.set(state.pointerType, { target: state.target, path: state.path });
      if (state.captured !== null) overrideCapture(state, null);
      host.__tbPointerRemove(document, state.pointerId);
    }
    pointerStates.clear();
    pointerIds.length = 0;
    host.__tbForgetKeys();
    primaryPointers.clear();
    preventMouseEvents.clear();
    clearActive();
  };
  const clearClickChain = () => {
    for (const id of pointerIds) {
      const state = pointerStates.get(id);
      if (state) {
        state.clicks = 0;
        state.lastDown = null;
      }
    }
  };
  const releaseAll = () => {
    for (const [value, source] of host.__tbPressedKeys().toReversed()) {
      keyItem({ type: 'keyUp', value }, false, null, source);
    }
    for (const id of pointerIds.slice()) {
      const state = pointerStates.get(id);
      if (!state) continue;
      for (const button of state.pressed.toReversed()) {
        pointerItem(state, { type: 'pointerUp', button });
      }
    }
    resetInputState();
  };
  host.__tbWebDriverPointerPos = id => {
    const state = pointerStates.get(id);
    return state ? [state.x, state.y] : [0, 0];
  };
  const dispatchEntry = entry => {
    if (entry.kind === 'clearClickChain') clearClickChain();
    else if (entry.kind === 'releaseAll') releaseAll();
    else if (entry.kind === 'scrollFrom') return scrollFrom(entry.node, entry.deltaX, entry.deltaY);
    else return dispatchAction(entry.source, entry.item);
    return false;
  };
  // https://html.spec.whatwg.org/multipage/webappapis.html#clean-up-after-running-script
  host.__tbWebDriverUpload = (element, files, append, strict) =>
    host.__tbRunUserInput(() => uploadFiles(element, files, append, strict));
  host.__tbWebDriverSendKeys = (element, text) =>
    host.__tbRunUserInput(() => sendKeys(element, text));
  host.__tbWebDriverDispatchInput = entry => host.__tbRunUserInput(() => dispatchEntry(entry));
}
