import {
  Array, Boolean, Map, Object, Promise, Reflect, Set, String, Symbol, TypeError, __tbApply,
  __tbDefineProperty, __tbGetOwnPropertyDescriptor, __tbObjectCreate, __tbPrivateMap,
  __tbPrivateSet, __tbRegExpTest, __tbSetPrototypeOf, __tbStringIncludes, __tbStringToLowerCase,
} from '../primordials.js';

// https://html.spec.whatwg.org/multipage/custom-elements.html#custom-elements-core-concepts
{
  const definitions = new __tbPrivateMap();
  const constructors = new __tbPrivateMap();
  // https://dom.spec.whatwg.org/#concept-element-custom-element-state
  const elementStates = host.slots();
  // https://html.spec.whatwg.org/multipage/custom-elements.html#form-associated-custom-element
  const customControls = host.slots('tinybrowser.custom-control');
  const controlsWithFormAttribute = new __tbPrivateSet();
  let definesFormAssociated = false;
  const attachedInternals = host.slots();
  const shadowsHiddenFromInternals = host.slots();
  const connected = host.slots();
  // https://dom.spec.whatwg.org/#move
  const atomicMoves = host.slots();
  const pending = new __tbPrivateMap();
  const pendingParsed = new Set();
  let definitionRunning = false;
  const enqueueReaction = host.__tbEnqueueCustomReaction;
  const pushReactions = host.__tbPushCustomReactions;
  const popReactions = host.__tbPopCustomReactions;
  const noteDefined = host.__tbNoteCustomDefined;
  const nativeApply = Reflect.apply;
  const nativeConstruct = Reflect.construct;
  const MapConstructor = Map;
  const mapGet = Map.prototype.get;
  const mapSet = Map.prototype.set;
  const mapHas = Map.prototype.has;
  const arrayIncludes = Array.prototype.includes;
  const createObject = Object.create;
  const observe = MutationObserver.prototype.observe;
  const callbackNames = ['connectedCallback', 'disconnectedCallback', 'connectedMoveCallback', 'adoptedCallback', 'attributeChangedCallback'];
  const formCallbackNames = ['formAssociatedCallback', 'formResetCallback', 'formDisabledCallback', 'formStateRestoreCallback'];
  // https://html.spec.whatwg.org/multipage/custom-elements.html#valid-custom-element-name
  const reservedNames = ['annotation-xml', 'color-profile', 'font-face', 'font-face-src',
    'font-face-uri', 'font-face-format', 'font-face-name', 'missing-glyph'];
  const getAttribute = Element.prototype.getAttribute;
  const getAttributeNS = Element.prototype.getAttributeNS;
  const hasAttribute = Element.prototype.hasAttribute;
  const localNameGetter = __tbGetOwnPropertyDescriptor(Element.prototype, 'localName').get;
  const connectedGetter = __tbGetOwnPropertyDescriptor(Node.prototype, 'isConnected').get;
  const nodeTypeGetter = __tbGetOwnPropertyDescriptor(Node.prototype, 'nodeType').get;
  const firstChildGetter = __tbGetOwnPropertyDescriptor(Node.prototype, 'firstChild').get;
  const nextSiblingGetter = __tbGetOwnPropertyDescriptor(Node.prototype, 'nextSibling').get;
  const getRootNode = Node.prototype.getRootNode;
  const ownerDocumentGetter = __tbGetOwnPropertyDescriptor(Node.prototype, 'ownerDocument').get;
  const internalShadowRootOf = host.__tbShadowRootOf;
  const listLengthGetter = __tbGetOwnPropertyDescriptor(NodeList.prototype, 'length').get;
  const listItem = NodeList.prototype.item;
  const recordGetters = __tbObjectCreate(null);
  for (const name of ['type', 'target', 'removedNodes', 'addedNodes', 'attributeName', 'attributeNamespace', 'oldValue']) {
    recordGetters[name] = __tbGetOwnPropertyDescriptor(MutationRecord.prototype, name).get;
  }

  function localNameOf(element) {
    return nativeApply(localNameGetter, element, []);
  }

  function isConnected(element) {
    return nativeApply(connectedGetter, element, []);
  }

  function isCustom(element) {
    return elementStates.get(element) === 'custom';
  }

  // https://html.spec.whatwg.org/multipage/custom-elements.html#look-up-a-custom-element-definition
  function definitionFor(element) {
    const definition = definitions.get(localNameOf(element));
    if (!definition || nativeApply(ownerDocumentGetter, element, []) !== document) return undefined;
    return definition;
  }

  // https://dom.spec.whatwg.org/#concept-shadow-including-descendant
  function anyShadowRootOf(element) {
    return internalShadowRootOf(element) || null;
  }

  // https://dom.spec.whatwg.org/#concept-shadow-including-tree-order
  function visitElements(root, callback) {
    if (!root) return;
    const type = nativeApply(nodeTypeGetter, root, []);
    if (type === 1) {
      callback(root);
      const shadow = anyShadowRootOf(root);
      if (shadow) visitElements(shadow, callback);
    } else if (type !== 9 && type !== 11) {
      return;
    }
    for (let child = nativeApply(firstChildGetter, root, []); child; child = nativeApply(nextSiblingGetter, child, [])) {
      visitElements(child, callback);
    }
  }

  function notifyConnected(root) {
    visitElements(root, function(element) {
      if (!isCustom(element) || connected.has(element) || !isConnected(element)) return;
      connected.add(element);
      invoke(element, 'connectedCallback', []);
    });
  }

  // https://dom.spec.whatwg.org/#move
  // https://html.spec.whatwg.org/multipage/custom-elements.html#enqueue-a-custom-element-callback-reaction
  function noteConnectedMove(node) {
    if (definitions.size === 0) return;
    atomicMoves.add(node);
    visitElements(node, function(element) {
      if (!isCustom(element) || !isConnected(element)) return;
      const callbacks = definitions.get(localNameOf(element))?.callbacks;
      if (!callbacks) return;
      if (typeof callbacks.connectedMoveCallback === 'function') {
        enqueueReaction(element, callbacks.connectedMoveCallback, []);
        return;
      }
      if (typeof callbacks.disconnectedCallback === 'function') {
        enqueueReaction(element, callbacks.disconnectedCallback, []);
      }
      if (typeof callbacks.connectedCallback === 'function') {
        enqueueReaction(element, callbacks.connectedCallback, []);
      }
    });
  }
  host.__tbNoteConnectedMove = noteConnectedMove;

  function notifyDisconnected(root) {
    visitElements(root, function(element) {
      if (!isCustom(element) || !connected.has(element)) return;
      connected.delete(element);
      invoke(element, 'disconnectedCallback', []);
    });
  }

  function validName(name) {
    if (typeof name !== 'string' || !__tbApply(__tbStringIncludes, name, ['-'])
        || name !== __tbApply(__tbStringToLowerCase, name, [])
        || !__tbApply(__tbRegExpTest, /^[a-z][.0-9_a-z-]*$/, [name])) {
      return false;
    }
    for (let index = 0; index < reservedNames.length; index++) {
      if (reservedNames[index] === name) return false;
    }
    return true;
  }

  // https://webidl.spec.whatwg.org/#es-sequence
  function toSequence(value) {
    if (value === undefined) return [];
    if (value === null || (typeof value !== 'object' && typeof value !== 'function')) {
      throw new TypeError('value is not iterable');
    }
    const iterator = value[Symbol.iterator];
    if (typeof iterator !== 'function') throw new TypeError('value is not iterable');
    const iteratorObject = nativeApply(iterator, value, []);
    const result = [];
    for (;;) {
      const step = iteratorObject.next();
      if (step.done) break;
      result.push(String(step.value));
    }
    return result;
  }

  function invoke(element, name, args) {
    const callback = definitions.get(localNameOf(element))?.callbacks[name];
    if (typeof callback === 'function') {
      enqueueReaction(element, callback, args);
    }
  }

  function deliverUpgrade(definition) {
    upgradeElement(this, definition);
  }

  function enqueueUpgrade(element, definition) {
    if (elementStates.has(element)) return;
    enqueueReaction(element, deliverUpgrade, [definition]);
  }

  // https://html.spec.whatwg.org/multipage/custom-elements.html#form-associated-custom-element
  function associateWithForms(element, definition) {
    if (!definition.formAssociated) return;
    customControls.set(element, { owner: null, disabled: false, flags: null, value: null });
  }

  // https://html.spec.whatwg.org/multipage/custom-elements.html#upgrades
  function constructElement(element, definition) {
    elementStates.set(element, 'failed');
    nativeApply(observe, observer, [element, observerOptions]);
    if (definition.disableShadow && anyShadowRootOf(element)) {
      throw new DOMException('the definition disables shadow roots', 'NotSupportedError');
    }
    elementStates.set(element, 'precustomized');
    associateWithForms(element, definition);
    try {
      host.__tbPushCustomConstruction(element);
      let constructed;
      try {
        constructed = nativeConstruct(definition.constructor, [], definition.constructor);
      } finally {
        host.__tbDiscardCustomConstruction(element);
      }
      if (constructed !== element) throw new TypeError('custom element constructor returned another object');
      __tbSetPrototypeOf(element, definition.constructor.prototype);
    } catch (error) {
      elementStates.set(element, 'failed');
      customControls.delete(element);
      throw error;
    }
    elementStates.set(element, 'custom');
    if (definition.formAssociated) host.__tbSetFormAssociated(element);
  }

  // https://html.spec.whatwg.org/multipage/form-control-infrastructure.html#reset-the-form-owner
  // https://html.spec.whatwg.org/multipage/custom-elements.html#custom-element-reactions
  function refreshControl(element) {
    const control = customControls.get(element);
    if (control === undefined || !isCustom(element)) return;
    const inTree = isConnected(element);
    if (inTree && nativeApply(hasAttribute, element, ['form'])) {
      controlsWithFormAttribute.add(element);
    } else {
      controlsWithFormAttribute.delete(element);
    }
    if (!inTree) {
      nativeApply(observe, observer, [nativeApply(getRootNode, element, []), observerOptions]);
    }
    const owner = host.__tbFormOwner(element);
    if (owner !== (control.owner?.deref() ?? null)) {
      control.owner = owner === null ? null : new WeakRef(owner);
      invoke(element, 'formAssociatedCallback', [owner]);
    }
    const disabled = host.__tbIsActuallyDisabled(element);
    if (disabled !== control.disabled) {
      control.disabled = disabled;
      invoke(element, 'formDisabledCallback', [disabled]);
    }
  }

  function refreshControls(root) {
    if (definesFormAssociated) visitElements(root, refreshControl);
  }

  function refreshControlsWithFormAttribute() {
    for (const element of controlsWithFormAttribute.values()) refreshControl(element);
  }

  // https://html.spec.whatwg.org/multipage/form-elements.html#concept-fieldset-disabled
  function containsLegend(nodes) {
    for (let index = 0, length = nativeApply(listLengthGetter, nodes, []); index < length; ++index) {
      if (nativeApply(listItem, nodes, [index]) instanceof HTMLLegendElement) return true;
    }
    return false;
  }

  // https://html.spec.whatwg.org/multipage/form-control-infrastructure.html#reset-the-form-owner
  function refreshAfterChildListChange(record) {
    if (!definesFormAssociated) return;
    refreshControlsWithFormAttribute();
    if (record.target instanceof HTMLFieldSetElement
        && (containsLegend(record.removedNodes) || containsLegend(record.addedNodes))) {
      refreshControls(record.target);
    }
  }

  // https://html.spec.whatwg.org/multipage/form-control-infrastructure.html#reset-the-form-owner
  function refreshAfterAttributeChange(record) {
    if (!definesFormAssociated || record.attributeNamespace !== null) return;
    if (record.attributeName === 'id') {
      refreshControlsWithFormAttribute();
    } else if (record.attributeName === 'form') {
      refreshControl(record.target);
    } else if (record.attributeName === 'disabled') {
      if (record.target instanceof HTMLFieldSetElement) refreshControls(record.target);
      else refreshControl(record.target);
    }
  }

  function upgradeElement(element, definition) {
    if (elementStates.has(element) || localNameOf(element) !== definition.name) return;
    try {
      constructElement(element, definition);
      for (const name of definition.observed) {
        if (nativeApply(hasAttribute, element, [name])) {
          invoke(element, 'attributeChangedCallback', [name, null, nativeApply(getAttribute, element, [name]), null]);
        }
      }
      if (isConnected(element)) {
        connected.add(element);
        invoke(element, 'connectedCallback', []);
      }
      refreshControl(element);
    } catch (error) {
      console.error(error);
    }
  }

  function upgradeTree(root) {
    visitElements(root, function(element) {
      const definition = definitionFor(element);
      if (definition) enqueueUpgrade(element, definition);
    });
  }

  class CustomElementRegistry {
    define(name, constructor, options) {
      name = String(name);
      if (typeof constructor !== 'function') throw new TypeError('constructor must be callable');
      const extendsValue = options == null ? undefined : options.extends;
      const extendsName = extendsValue === undefined ? undefined : String(extendsValue);
      pushReactions();
      try {
        if (!validName(name)) throw new DOMException('invalid custom element name', 'SyntaxError');
        if (extendsName !== undefined) {
          throw new DOMException('customized built-in elements are not supported', 'NotSupportedError');
        }
        if (definitions.has(name) || constructors.has(constructor)) {
          throw new DOMException('custom element is already defined', 'NotSupportedError');
        }
        // https://html.spec.whatwg.org/multipage/custom-elements.html#dom-customelementregistry-define
        if (definitionRunning) throw new DOMException('custom element definition is running', 'NotSupportedError');
        let callbacks;
        let observed;
        let disabledFeatures;
        let formAssociated;
        definitionRunning = true;
        try {
          callbacks = createObject(null);
          observed = [];
          const prototype = constructor.prototype;
          if (prototype === null || (typeof prototype !== 'object' && typeof prototype !== 'function')) {
            throw new TypeError('custom element prototype must be an object');
          }
          for (let index = 0; index < callbackNames.length; ++index) {
            const key = callbackNames[index];
            const callback = prototype[key];
            if (callback !== undefined && typeof callback !== 'function') throw new TypeError('custom element callback must be callable');
            callbacks[key] = callback;
          }
          if (callbacks.attributeChangedCallback !== undefined) {
            observed = toSequence(constructor.observedAttributes);
          }
          disabledFeatures = toSequence(constructor.disabledFeatures);
          formAssociated = Boolean(constructor.formAssociated);
          if (formAssociated) {
            for (let index = 0; index < formCallbackNames.length; ++index) {
              const key = formCallbackNames[index];
              const callback = prototype[key];
              if (callback !== undefined && typeof callback !== 'function') {
                throw new TypeError('custom element callback must be callable');
              }
              callbacks[key] = callback;
            }
          }
        } finally {
          definitionRunning = false;
        }
        const definition = {
          name,
          constructor,
          observed,
          callbacks,
          formAssociated,
          disableInternals: nativeApply(arrayIncludes, disabledFeatures, ['internals']),
          disableShadow: nativeApply(arrayIncludes, disabledFeatures, ['shadow']),
        };
        definesFormAssociated ||= formAssociated;
        definitions.set(name, definition);
        constructors.set(constructor, name);
        noteDefined();
        ensureObserving();
        upgradeTree(document);
        const waiter = pending.get(name);
        if (waiter) {
          waiter.resolve(constructor);
          pending.delete(name);
        }
      } finally { popReactions(); }
    }
    get(name) { return definitions.get(String(name))?.constructor; }
    getName(constructor) { return constructors.get(constructor) ?? null; }
    whenDefined(name) {
      name = String(name);
      if (!validName(name)) return Promise.reject(new DOMException('invalid custom element name', 'SyntaxError'));
      const definition = definitions.get(name);
      if (definition) return Promise.resolve(definition.constructor);
      let waiter = pending.get(name);
      if (!waiter) {
        let resolve;
        const promise = new Promise(done => { resolve = done; });
        waiter = { promise, resolve };
        pending.set(name, waiter);
      }
      return waiter.promise;
    }
    upgrade(root) {
      pushReactions();
      try { upgradeTree(root); } finally { popReactions(); }
    }
  }

  const registry = new CustomElementRegistry();
  const __tbCustomElementsRegistry = registry;
  __tbDefineProperty(globalThis, 'CustomElementRegistry', {
    value: CustomElementRegistry, writable: true, configurable: true,
  });
  __tbDefineProperty(globalThis, 'customElements', {
    value: registry, writable: false, configurable: true,
  });

  const nativeCreateElement = Document.prototype.createElement;
  // https://html.spec.whatwg.org/multipage/dom.html#htmlconstructor
  host.__tbConstructCustomElement = function(newTarget) {
    if (host.__tbHasCustomConstruction()) {
      const value = host.__tb_construct('HTMLElement');
      if (newTarget && newTarget.prototype) {
        __tbSetPrototypeOf(value, newTarget.prototype);
      }
      return value;
    }
    const name = constructors.get(newTarget);
    if (name === undefined) {
      throw new TypeError('Illegal constructor');
    }
    ensureObserving();
    const element = nativeApply(nativeCreateElement, document, [name]);
    elementStates.set(element, 'custom');
    const definition = definitions.get(name);
    associateWithForms(element, definition);
    if (definition.formAssociated) host.__tbSetFormAssociated(element);
    nativeApply(observe, observer, [element, observerOptions]);
    const proto = newTarget.prototype;
    if (proto !== null && (typeof proto === 'object' || typeof proto === 'function')) {
      __tbSetPrototypeOf(element, proto);
    }
    return element;
  };
  Document.prototype.createElement = function(name, options) {
    const element = nativeCreateElement.call(this, name, options);
    const definition = definitionFor(element);
    if (definition) {
      pushReactions();
      try { enqueueUpgrade(element, definition); } finally { popReactions(); }
    }
    return element;
  };

  // https://dom.spec.whatwg.org/#concept-create-element
  // https://html.spec.whatwg.org/multipage/dynamic-markup-insertion.html#dom-element-innerhtml
  const defaultViewGetter = __tbGetOwnPropertyDescriptor(Document.prototype, 'defaultView').get;
  const innerHTML = __tbGetOwnPropertyDescriptor(Element.prototype, 'innerHTML');
  function upgradeFromNodeDocument(root) {
    const document = nativeApply(ownerDocumentGetter, root, []);
    if (!document) return;
    const view = nativeApply(defaultViewGetter, document, []);
    const foreign = view && view.customElements;
    if (!foreign || foreign === __tbCustomElementsRegistry) return;
    if (typeof foreign.upgrade === 'function') {
      foreign.upgrade(root);
    }
  }
  if (innerHTML && innerHTML.set) {
    __tbDefineProperty(Element.prototype, 'innerHTML', {
      configurable: true,
      enumerable: innerHTML.enumerable,
      get: innerHTML.get,
      set: function(value) {
        nativeApply(innerHTML.set, this, [value]);
        if (isConnected(this)) upgradeFromNodeDocument(this);
      },
    });
  }
  // https://dom.spec.whatwg.org/#concept-node-insert
  host.__tbHasCustomElement = function(name) {
    return definitions.has(name);
  };
  // https://html.spec.whatwg.org/multipage/parsing.html#create-an-element-for-the-token
  host.__tbConstructParsedElement = function(element) {
    const definition = definitionFor(element);
    if (!definition || elementStates.has(element)) return false;
    try {
      constructElement(element, definition);
      pendingParsed.add(element);
      return true;
    } catch (error) {
      console.error(error);
      return false;
    }
  };
  host.__tbFinishParsedElement = function(element) {
    const definition = definitions.get(localNameOf(element));
    if (!definition) return;
    pushReactions();
    try {
      for (const name of definition.observed) {
        if (nativeApply(hasAttribute, element, [name])) {
          invoke(element, 'attributeChangedCallback', [name, null, nativeApply(getAttribute, element, [name]), null]);
        }
      }
    } finally { popReactions(); }
  };
  host.__tbNotifyParsedConnected = function(root) {
    pendingParsed.delete(root);
    if (!isConnected(root) || definitions.size === 0) return;
    pushReactions();
    try {
      refreshControls(root);
      notifyConnected(root);
    } finally { popReactions(); }
  };
  host.__tbUpgradeParsedTree = function(root) {
    if (isConnected(root)) upgradeFromNodeDocument(root);
    if (definitions.size === 0) return;
    pushReactions();
    try { upgradeTree(root); } finally { popReactions(); }
  };

  // https://dom.spec.whatwg.org/#concept-node-adopt
  function insertedNodes(node) {
    if (nativeApply(nodeTypeGetter, node, []) !== 11) return [node];
    const children = [];
    for (let child = nativeApply(firstChildGetter, node, []); child; child = nativeApply(nextSiblingGetter, child, [])) {
      children.push(child);
    }
    return children;
  }
  for (const name of ['appendChild', 'insertBefore', 'replaceChild']) {
    const native = Node.prototype[name];
    const insertion = function() {
      const inserted = insertedNodes(arguments[0]);
      const result = nativeApply(native, this, arguments);
      pushReactions();
      try {
        for (const node of inserted) {
          if (isConnected(node)) upgradeTree(node);
        }
      } finally { popReactions(); }
      return result;
    };
    __tbDefineProperty(insertion, 'length', { value: native.length });
    __tbDefineProperty(insertion, 'name', { value: native.name });
    Node.prototype[name] = insertion;
  }

  // https://html.spec.whatwg.org/multipage/custom-elements.html#enqueue-a-custom-element-callback-reaction
  function collectRecords(records) {
    const snapshots = createObject(null);
    snapshots.length = records.length;
    for (let index = 0; index < records.length; ++index) {
      const record = records[index];
      snapshots[index] = {
        type: nativeApply(recordGetters.type, record, []),
        target: nativeApply(recordGetters.target, record, []),
        removedNodes: nativeApply(recordGetters.removedNodes, record, []),
        addedNodes: nativeApply(recordGetters.addedNodes, record, []),
        attributeName: nativeApply(recordGetters.attributeName, record, []),
        attributeNamespace: nativeApply(recordGetters.attributeNamespace, record, []),
        oldValue: nativeApply(recordGetters.oldValue, record, []),
      };
    }
    records = snapshots;
    const values = new MapConstructor();
    const newValues = new MapConstructor();
    for (let index = records.length - 1; index >= 0; --index) {
      const record = records[index];
      if (record.type !== 'attributes') continue;
      let namespaces = nativeApply(mapGet, values, [record.target]);
      if (!namespaces) nativeApply(mapSet, values, [record.target, namespaces = new MapConstructor()]);
      let attributes = nativeApply(mapGet, namespaces, [record.attributeNamespace]);
      if (!attributes) nativeApply(mapSet, namespaces, [record.attributeNamespace, attributes = new MapConstructor()]);
      const key = record.attributeName;
      const value = nativeApply(mapHas, attributes, [key]) ? nativeApply(mapGet, attributes, [key]) : nativeApply(getAttributeNS, record.target, [record.attributeNamespace, key]);
      nativeApply(mapSet, newValues, [record, value]);
      nativeApply(mapSet, attributes, [key, record.oldValue]);
    }
    for (let index = 0; index < records.length; ++index) {
      const record = records[index];
      if (record.type === 'childList') {
        const removed = record.removedNodes;
        for (let childIndex = 0, length = nativeApply(listLengthGetter, removed, []); childIndex < length; ++childIndex) {
          const node = nativeApply(listItem, removed, [childIndex]);
          refreshControls(node);
          if (atomicMoves.has(node)) continue;
          notifyDisconnected(node);
        }
        const added = record.addedNodes;
        for (let childIndex = 0, length = nativeApply(listLengthGetter, added, []); childIndex < length; ++childIndex) {
          const node = nativeApply(listItem, added, [childIndex]);
          refreshControls(node);
          if (atomicMoves.has(node)) {
            atomicMoves.delete(node);
            continue;
          }
          if (isConnected(node)) upgradeTree(node);
          notifyConnected(node);
        }
        refreshAfterChildListChange(record);
      } else if (record.type === 'attributes') {
        const definition = isCustom(record.target) ? definitions.get(localNameOf(record.target)) : undefined;
        if (definition && nativeApply(arrayIncludes, definition.observed, [record.attributeName])) {
          invoke(record.target, 'attributeChangedCallback', [
            record.attributeName, record.oldValue, nativeApply(mapGet, newValues, [record]), record.attributeNamespace,
          ]);
        }
        refreshAfterAttributeChange(record);
      }
    }
  }
  const observer = new MutationObserver(collectRecords);
  const takeRecords = MutationObserver.prototype.takeRecords;
  host.__tbCollectCustomReactions = function() {
    collectRecords(nativeApply(takeRecords, observer, []));
  };
  const observerOptions = {
    subtree: true, childList: true, attributes: true, attributeOldValue: true,
  };
  let observing = false;
  function ensureObserving() {
    if (observing) return;
    observing = true;
    nativeApply(observe, observer, [document, observerOptions]);
  }
  const nativeAttachShadow = Element.prototype.attachShadow;
  if (typeof nativeAttachShadow === 'function') {
    Element.prototype.attachShadow = function attachShadow(init) {
      // https://dom.spec.whatwg.org/#concept-attach-a-shadow-root
      if (definitionFor(this)?.disableShadow) {
        throw new DOMException('the definition disables shadow roots', 'NotSupportedError');
      }
      const hadShadow = anyShadowRootOf(this) !== null;
      const shadow = nativeApply(nativeAttachShadow, this, [init]);
      if (shadow) {
        nativeApply(observe, observer, [shadow, observerOptions]);
        const state = elementStates.get(this);
        if (!hadShadow && state !== 'precustomized' && state !== 'custom') {
          shadowsHiddenFromInternals.add(shadow);
        }
      }
      return shadow;
    };
  }

  // https://html.spec.whatwg.org/multipage/custom-elements.html#dom-attachinternals
  host.__tbClaimInternals = function(element) {
    const definition = definitionFor(element);
    const state = elementStates.get(element);
    if (!definition || definition.disableInternals || attachedInternals.has(element)
        || (state !== 'precustomized' && state !== 'custom')) {
      throw new DOMException('the element cannot have internals attached', 'NotSupportedError');
    }
    attachedInternals.add(element);
  };

  // https://html.spec.whatwg.org/multipage/custom-elements.html#dom-elementinternals-shadowroot
  host.__tbInternalsShadowRoot = function(element) {
    const shadow = anyShadowRootOf(element);
    return shadow !== null && !shadowsHiddenFromInternals.has(shadow) ? shadow : null;
  };

  // https://html.spec.whatwg.org/multipage/form-control-infrastructure.html#concept-form-reset-control
  host.__tbResetCustomControls = function(form) {
    if (!definesFormAssociated) return;
    for (const element of host.__tbFormElements(form)) {
      if (customControls.has(element)) invoke(element, 'formResetCallback', []);
    }
  };
}
