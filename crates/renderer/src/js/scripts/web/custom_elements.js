import {
  __tbDefineEnumerableMembers, __tbDefineGlobalAttribute, __tbDefineInterface, __tbIDLSequence,
  __tbIDLString,
} from '../bindings.js';
import {
  Array, Boolean, Promise, Proxy, Symbol, TypeError, __tbApply, __tbArray, __tbConstruct,
  __tbDefineProperty, __tbGetOwnPropertyDescriptor, __tbObjectCreate, __tbPrivateMap,
  __tbPrivateSet, __tbSetPrototypeOf,
} from '../primordials.js';

// https://html.spec.whatwg.org/multipage/custom-elements.html#custom-elements-core-concepts
{
  const agent = host.__tbCustomElementAgent();
  const registries = host.slots('tinybrowser.custom-registry');
  // https://dom.spec.whatwg.org/#concept-element-custom-element-state
  const elements = host.slots('tinybrowser.custom-element');
  // https://html.spec.whatwg.org/multipage/custom-elements.html#active-custom-element-constructor-map
  const activeConstructors = host.slots('tinybrowser.custom-constructor');
  // https://html.spec.whatwg.org/multipage/custom-elements.html#form-associated-custom-element
  const customControls = host.slots('tinybrowser.custom-control');
  const attachedInternals = host.slots('tinybrowser.custom-internals');
  const shadowsHiddenFromInternals = host.slots('tinybrowser.custom-shadow');
  // https://html.spec.whatwg.org/multipage/custom-elements.html#concept-already-constructed-marker
  const alreadyConstructed = agent.alreadyConstructed ??= __tbObjectCreate(null);
  const enqueueReaction = host.__tbEnqueueCustomReaction;
  const pushReactions = host.__tbPushCustomReactions;
  const popReactions = host.__tbPopCustomReactions;
  const dropReactions = host.__tbDropCustomReactions;
  const registryOf = host.__tbCustomElementRegistryOf;
  const isValidName = host.__tbValidCustomElementName;
  const shadowRootOf = host.__tbShadowRootOf;
  const arrayIncludes = Array.prototype.includes;
  const callbackNames = ['connectedCallback', 'disconnectedCallback', 'connectedMoveCallback', 'adoptedCallback', 'attributeChangedCallback'];
  const formCallbackNames = ['formAssociatedCallback', 'formResetCallback', 'formDisabledCallback', 'formStateRestoreCallback'];
  const hasAttribute = Element.prototype.hasAttribute;
  const localNameGetter = __tbGetOwnPropertyDescriptor(Element.prototype, 'localName').get;
  const connectedGetter = __tbGetOwnPropertyDescriptor(Node.prototype, 'isConnected').get;

  const isObject = value => value !== null && (typeof value === 'object' || typeof value === 'function');
  const localNameOf = element => __tbApply(localNameGetter, element, []);
  const isConnected = element => __tbApply(connectedGetter, element, []);
  const includes = (array, value) => __tbApply(arrayIncludes, array, [value]);
  const isCustom = element => elements.get(element)?.state === 'custom';

  // https://html.spec.whatwg.org/multipage/custom-elements.html#look-up-a-custom-element-definition
  function definitionFor(element) {
    const registry = registryOf(element);
    if (registry === null) return undefined;
    return findDefinition(registries.get(registry), localNameOf(element), host.__tbIsValueOf(element));
  }

  // https://html.spec.whatwg.org/multipage/custom-elements.html#look-up-a-custom-element-definition
  function findDefinition(registry, localName, is) {
    const autonomous = registry.definitions.get(localName);
    if (autonomous !== undefined && autonomous.localName === localName) return autonomous;
    const builtIn = is === null ? undefined : registry.definitions.get(is);
    return builtIn !== undefined && builtIn.localName === localName ? builtIn : undefined;
  }

  // https://html.spec.whatwg.org/multipage/custom-elements.html#enqueue-a-custom-element-callback-reaction
  function enqueueCallback(element, definition, name, args) {
    const callback = definition.callbacks[name];
    if (callback === undefined) return;
    if (name === 'attributeChangedCallback' && !includes(definition.observed, args[0])) return;
    enqueueReaction(element, callback, args);
  }

  // https://html.spec.whatwg.org/multipage/custom-elements.html#enqueue-a-custom-element-callback-reaction
  function enqueueConnectedMove(element, definition) {
    if (definition.callbacks.connectedMoveCallback !== undefined) {
      enqueueCallback(element, definition, 'connectedMoveCallback', []);
      return;
    }
    enqueueCallback(element, definition, 'disconnectedCallback', []);
    enqueueCallback(element, definition, 'connectedCallback', []);
  }

  // https://html.spec.whatwg.org/multipage/custom-elements.html#concept-try-upgrade
  function tryUpgrade(element) {
    if (elements.has(element)) return;
    const definition = definitionFor(element);
    if (definition !== undefined) enqueueReaction(element, upgradeReaction, [definition]);
  }

  // https://html.spec.whatwg.org/multipage/custom-elements.html#invoke-custom-element-reactions
  function upgradeReaction(definition) {
    try {
      upgradeElement(this, definition);
    } catch (error) {
      host.__tbReportConstructorError(definition.constructor, error);
    }
  }

  // https://html.spec.whatwg.org/multipage/custom-elements.html#active-custom-element-constructor-map
  function constructActively(definition, registry) {
    const { constructor } = definition;
    const previous = activeConstructors.get(constructor);
    if (registry === undefined) activeConstructors.delete(constructor);
    else activeConstructors.set(constructor, registry);
    try {
      return __tbConstruct(constructor, []);
    } finally {
      if (previous === undefined) activeConstructors.delete(constructor);
      else activeConstructors.set(constructor, previous);
    }
  }

  // https://html.spec.whatwg.org/multipage/custom-elements.html#concept-custom-element-definition-construction-stack
  function constructInPlace(element, definition, registry) {
    const { constructionStack } = definition;
    __tbArray.push(constructionStack, element);
    try {
      if (constructActively(definition, registry) !== element) {
        throw new TypeError('the custom element constructor returned another object');
      }
    } finally {
      constructionStack.length--;
    }
  }

  // https://dom.spec.whatwg.org/#concept-element-custom
  function becomeCustom(element, definition) {
    elements.set(element, { state: 'custom', definition, connected: elements.get(element)?.connected === true });
    host.__tbSetDefined(element);
    if (definition.formAssociated) host.__tbSetFormAssociated(element);
  }

  // https://html.spec.whatwg.org/multipage/custom-elements.html#form-associated-custom-element
  function associateWithForms(element, definition) {
    if (definition.formAssociated) {
      customControls.set(element, { owner: null, disabled: false, flags: null, value: null });
    }
  }

  // https://html.spec.whatwg.org/multipage/custom-elements.html#concept-upgrade-an-element
  function upgradeElement(element, definition) {
    if (elements.has(element)) return;
    const record = { state: 'failed', definition, connected: false };
    elements.set(element, record);
    const attributes = host.__tbCustomElementAttributes(element);
    for (let index = 0; index < attributes.length; index++) {
      const attribute = attributes[index];
      enqueueCallback(element, definition, 'attributeChangedCallback', [attribute[0], null, attribute[1], attribute[2]]);
    }
    if (isConnected(element)) {
      record.connected = true;
      enqueueCallback(element, definition, 'connectedCallback', []);
    }
    try {
      if (definition.disableShadow && shadowRootOf(element)) {
        throw new DOMException('the definition disables shadow roots', 'NotSupportedError');
      }
      record.state = 'precustomized';
      associateWithForms(element, definition);
      const registry = registryOf(element);
      constructInPlace(element, definition, registry === null ? undefined : registries.get(registry));
    } catch (error) {
      record.definition = null;
      customControls.delete(element);
      dropReactions(element);
      throw error;
    }
    becomeCustom(element, definition);
    refreshControl(element);
  }

  // https://html.spec.whatwg.org/multipage/form-control-infrastructure.html#reset-the-form-owner
  // https://html.spec.whatwg.org/multipage/custom-elements.html#custom-element-reactions
  function refreshControl(element) {
    const control = customControls.get(element);
    if (control === undefined || !isCustom(element)) return;
    const { definition } = elements.get(element);
    if (isConnected(element) && __tbApply(hasAttribute, element, ['form'])) {
      agent.controlsWithFormAttribute.add(element);
    } else {
      agent.controlsWithFormAttribute.delete(element);
    }
    const owner = host.__tbFormOwner(element);
    if (owner !== (control.owner?.deref() ?? null)) {
      control.owner = owner === null ? null : new WeakRef(owner);
      enqueueCallback(element, definition, 'formAssociatedCallback', [owner]);
    }
    const disabled = host.__tbIsActuallyDisabled(element);
    if (disabled !== control.disabled) {
      control.disabled = disabled;
      enqueueCallback(element, definition, 'formDisabledCallback', [disabled]);
    }
  }

  function refreshControls(candidates) {
    for (let index = 0; index < candidates.length; index++) refreshControl(candidates[index]);
  }

  function refreshControlsWithFormAttribute() {
    if (agent.controlsWithFormAttribute === undefined) return;
    for (const element of agent.controlsWithFormAttribute.values()) refreshControl(element);
  }

  const toStrings = value => value === undefined ? [] : __tbIDLSequence(value, __tbIDLString);

  // https://tc39.es/ecma262/#sec-isconstructor — a proxy can be constructed only when its target can
  function requireConstructor(value) {
    __tbConstruct(new Proxy(value, { __proto__: null, construct: () => ({}) }), []);
  }

  function readCallbacks(prototype, names, callbacks) {
    for (let index = 0; index < names.length; index++) {
      const callback = prototype[names[index]];
      if (callback === undefined) continue;
      if (typeof callback !== 'function') throw new TypeError(names[index] + ' is not a function');
      callbacks[names[index]] = callback;
    }
  }

  // https://html.spec.whatwg.org/multipage/custom-elements.html#dom-customelementregistry-define
  function readDefinition(name, localName, constructor) {
    const { prototype } = constructor;
    if (!isObject(prototype)) throw new TypeError('custom element prototype must be an object');
    const callbacks = __tbObjectCreate(null);
    readCallbacks(prototype, callbackNames, callbacks);
    const observed = callbacks.attributeChangedCallback === undefined
      ? [] : toStrings(constructor.observedAttributes);
    const disabledFeatures = toStrings(constructor.disabledFeatures);
    const formAssociated = Boolean(constructor.formAssociated);
    if (formAssociated) readCallbacks(prototype, formCallbackNames, callbacks);
    return {
      __proto__: null,
      name,
      localName,
      constructor,
      observed,
      callbacks,
      // https://html.spec.whatwg.org/multipage/custom-elements.html#form-associated-custom-element
      formAssociated: formAssociated && name === localName,
      disableInternals: includes(disabledFeatures, 'internals'),
      disableShadow: includes(disabledFeatures, 'shadow'),
      constructionStack: [],
    };
  }

  // https://html.spec.whatwg.org/multipage/custom-elements.html#dom-customelementregistry-define
  function extendedLocalName(registry, extendsName) {
    if (registry.scoped) throw notSupported('a scoped registry cannot define customized built-in elements');
    if (isValidName(extendsName)) throw notSupported('a custom element cannot be extended by name');
    if (host.__tbHTMLElementInterface(extendsName) === 'HTMLUnknownElement') {
      throw notSupported('the extended element is not a known HTML element');
    }
    return extendsName;
  }

  // https://html.spec.whatwg.org/multipage/custom-elements.html#elementdefinitionoptions
  function extendsOption(options) {
    if (options === undefined || options === null) return undefined;
    if (!isObject(options)) throw new TypeError('options is not an object');
    const value = options.extends;
    return value === undefined ? undefined : __tbIDLString(value);
  }

  function registryRecord(value) {
    const record = isObject(value) ? registries.get(value) : undefined;
    if (record === undefined) throw new TypeError('Illegal invocation');
    return record;
  }

  function requireArguments(args, count) {
    if (args.length < count) throw new TypeError('insufficient arguments');
  }

  function requireNode(value) {
    if (!isObject(value)) throw new TypeError('root is not a Node');
  }

  function notSupported(message) {
    return new DOMException(message, 'NotSupportedError');
  }

  function withReactions(steps) {
    pushReactions();
    try { steps(); } finally { popReactions(); }
  }

  function addRegistry(object, scoped) {
    const record = {
      __proto__: null,
      id: host.__tbRegisterCustomElementRegistry(object, scoped),
      scoped,
      definitions: new __tbPrivateMap(),
      constructors: new __tbPrivateMap(),
      waiting: new __tbPrivateMap(),
      definitionIsRunning: false,
    };
    registries.set(object, record);
    return record;
  }

  // https://html.spec.whatwg.org/multipage/custom-elements.html#customelementregistry
  class CustomElementRegistry {
    constructor() { addRegistry(this, true); }

    define(name, constructor) {
      const registry = registryRecord(this);
      requireArguments(arguments, 2);
      name = __tbIDLString(name);
      if (typeof constructor !== 'function') throw new TypeError('constructor is not a function');
      const extendsName = extendsOption(arguments[2]);
      requireConstructor(constructor);
      if (!isValidName(name)) throw new DOMException('invalid custom element name', 'SyntaxError');
      if (registry.definitions.has(name)) throw notSupported('the name is already defined');
      if (registry.constructors.has(constructor)) throw notSupported('the constructor is already defined');
      const localName = extendsName === undefined ? name : extendedLocalName(registry, extendsName);
      if (registry.definitionIsRunning) throw notSupported('another definition is running');
      let definition;
      registry.definitionIsRunning = true;
      try {
        definition = readDefinition(name, localName, constructor);
      } finally {
        registry.definitionIsRunning = false;
      }
      withReactions(() => {
        if (definition.formAssociated) agent.controlsWithFormAttribute ??= new __tbPrivateSet();
        registry.definitions.set(name, definition);
        registry.constructors.set(constructor, definition);
        host.__tbNoteCustomDefined(definition.formAssociated);
        const candidates = host.__tbUpgradeCandidates(registry.id, null, name, localName);
        for (let index = 0; index < candidates.length; index++) {
          enqueueReaction(candidates[index], upgradeReaction, [definition]);
        }
        const waiter = registry.waiting.get(name);
        if (waiter !== undefined) {
          registry.waiting.delete(name);
          waiter.resolve(constructor);
        }
      });
    }

    get(name) {
      const registry = registryRecord(this);
      requireArguments(arguments, 1);
      return registry.definitions.get(__tbIDLString(name))?.constructor;
    }

    getName(constructor) {
      const registry = registryRecord(this);
      if (typeof constructor !== 'function') throw new TypeError('constructor is not a function');
      return registry.constructors.get(constructor)?.name ?? null;
    }

    whenDefined(name) {
      try {
        const registry = registryRecord(this);
        requireArguments(arguments, 1);
        name = __tbIDLString(name);
        if (!isValidName(name)) throw new DOMException('invalid custom element name', 'SyntaxError');
        const definition = registry.definitions.get(name);
        if (definition !== undefined) return new Promise(resolve => resolve(definition.constructor));
        let waiter = registry.waiting.get(name);
        if (waiter === undefined) {
          waiter = { __proto__: null };
          waiter.promise = new Promise(resolve => { waiter.resolve = resolve; });
          registry.waiting.set(name, waiter);
        }
        return waiter.promise;
      } catch (error) {
        return new Promise((resolve, reject) => reject(error));
      }
    }

    upgrade(root) {
      const registry = registryRecord(this);
      requireNode(root);
      withReactions(() => upgradeAll(host.__tbUpgradeCandidates(registry.id, root, null, null)));
    }

    initialize(root) {
      const registry = registryRecord(this);
      requireNode(root);
      withReactions(() => upgradeAll(host.__tbInitializeCustomElementRegistry(registry.id, root)));
    }
  }

  // https://dom.spec.whatwg.org/#concept-create-element
  function createBuiltIn(document, definition, prefix, registry, stackIsEmpty) {
    const { name, localName } = definition;
    const element = host.__tbCreateBuiltInElement(document, localName, prefix, registry.id, name);
    try {
      upgradeElement(element, definition);
    } catch (error) {
      host.__tbReportConstructorError(definition.constructor, error);
    } finally {
      if (stackIsEmpty) host.__tbPerformMicrotaskCheckpoint();
    }
    return element;
  }

  function upgradeAll(candidates) {
    for (let index = 0; index < candidates.length; index++) tryUpgrade(candidates[index]);
  }

  __tbDefineEnumerableMembers(CustomElementRegistry.prototype);
  __tbDefineProperty(CustomElementRegistry.prototype, Symbol.toStringTag, {
    __proto__: null, value: 'CustomElementRegistry', writable: false, enumerable: false, configurable: true,
  });
  __tbDefineInterface('CustomElementRegistry', CustomElementRegistry);
  const customElements = __tbObjectCreate(CustomElementRegistry.prototype);
  const ownRegistry = addRegistry(customElements, false);
  __tbDefineGlobalAttribute('customElements', () => customElements);

  // https://html.spec.whatwg.org/multipage/dom.html#htmlconstructor
  function checkInterface(definition, interfaceName) {
    const expected = definition.name === definition.localName
      ? 'HTMLElement' : host.__tbHTMLElementInterface(definition.localName);
    if (interfaceName !== expected) throw new TypeError('Illegal constructor');
  }

  // https://html.spec.whatwg.org/multipage/dom.html#htmlconstructor
  host.__tbConstructCustomElement = (newTarget, interfaceName) => {
    const registry = activeConstructors.get(newTarget) ?? ownRegistry;
    const definition = registry.constructors.get(newTarget);
    if (definition === undefined) throw new TypeError('Illegal constructor');
    checkInterface(definition, interfaceName);
    let { prototype } = newTarget;
    if (!isObject(prototype)) prototype = host.__tbFallbackPrototype(newTarget, interfaceName);
    const { constructionStack } = definition;
    if (constructionStack.length === 0) {
      const { name, localName } = definition;
      const element = host.__tbCreateCustomElement(localName, registry.id, name === localName ? null : name);
      __tbSetPrototypeOf(element, prototype);
      associateWithForms(element, definition);
      becomeCustom(element, definition);
      return element;
    }
    const element = constructionStack[constructionStack.length - 1];
    if (element === alreadyConstructed) throw new TypeError('the element is already constructed');
    __tbSetPrototypeOf(element, prototype);
    constructionStack[constructionStack.length - 1] = alreadyConstructed;
    return element;
  };

  host.__tbCustomElementEngine = {
    __proto__: null,

    identify(object) { return registries.get(object)?.id; },

    // https://dom.spec.whatwg.org/#concept-node-remove
    // https://dom.spec.whatwg.org/#concept-node-insert
    children(removed, added, fieldsetControls) {
      for (let index = 0; index < removed.length; index++) {
        const element = removed[index];
        refreshControl(element);
        const record = elements.get(element);
        if (record === undefined || !record.connected) continue;
        record.connected = false;
        if (record.state === 'custom') enqueueCallback(element, record.definition, 'disconnectedCallback', []);
      }
      for (let index = 0; index < added.length; index++) {
        const element = added[index];
        refreshControl(element);
        if (!isConnected(element)) continue;
        const record = elements.get(element);
        if (record === undefined) {
          tryUpgrade(element);
        } else if (record.state === 'custom' && !record.connected) {
          record.connected = true;
          enqueueCallback(element, record.definition, 'connectedCallback', []);
        }
      }
      refreshControlsWithFormAttribute();
      refreshControls(fieldsetControls);
    },

    // https://dom.spec.whatwg.org/#handle-attribute-changes
    attribute(target, name, oldValue, newValue, namespace, fieldsetControls) {
      const record = elements.get(target);
      if (record?.state === 'custom') {
        enqueueCallback(target, record.definition, 'attributeChangedCallback', [name, oldValue, newValue, namespace]);
      }
      if (namespace !== null) return;
      if (name === 'id') refreshControlsWithFormAttribute();
      else if (name === 'form' || name === 'disabled') refreshControl(target);
      refreshControls(fieldsetControls);
    },

    // https://dom.spec.whatwg.org/#concept-node-adopt
    adopted(candidates, oldDocument, newDocument) {
      for (let index = 0; index < candidates.length; index++) {
        const record = elements.get(candidates[index]);
        if (record?.state === 'custom') {
          enqueueCallback(candidates[index], record.definition, 'adoptedCallback', [oldDocument, newDocument]);
        }
      }
    },

    // https://dom.spec.whatwg.org/#move
    moved(candidates, fieldsetControls) {
      for (let index = 0; index < candidates.length; index++) {
        const element = candidates[index];
        refreshControl(element);
        const record = elements.get(element);
        if (record?.state === 'custom' && record.connected) enqueueConnectedMove(element, record.definition);
      }
      refreshControlsWithFormAttribute();
      refreshControls(fieldsetControls);
    },

    upgrade: upgradeAll,

    defines(registry, localName, is) {
      return findDefinition(registries.get(registry), localName, is) !== undefined;
    },

    // https://dom.spec.whatwg.org/#concept-create-element
    create(document, name, prefix, registryObject, stackIsEmpty, is) {
      const registry = registries.get(registryObject);
      const definition = findDefinition(registry, name, is);
      if (definition === undefined) return undefined;
      if (definition.name !== name) {
        return createBuiltIn(document, definition, prefix, registry, stackIsEmpty);
      }
      try {
        let element;
        try {
          element = constructActively(definition, registry);
        } finally {
          if (stackIsEmpty) host.__tbPerformMicrotaskCheckpoint();
        }
        host.__tbAcceptConstructed(element, document, name, prefix, registry.id);
        return element;
      } catch (error) {
        host.__tbReportConstructorError(definition.constructor, error);
        const element = host.__tbCreateFailedElement(document, name, prefix, registry.id);
        elements.set(element, { state: 'failed', definition: null, connected: false });
        return element;
      }
    },

    // https://dom.spec.whatwg.org/#concept-attach-a-shadow-root
    disablesShadow(element) { return definitionFor(element)?.disableShadow === true; },

    // https://dom.spec.whatwg.org/#concept-attach-a-shadow-root
    shadowAttached(element, shadow) {
      const state = elements.get(element)?.state;
      if (state !== 'precustomized' && state !== 'custom') shadowsHiddenFromInternals.add(shadow);
    },
  };

  // https://html.spec.whatwg.org/multipage/custom-elements.html#dom-attachinternals
  host.__tbClaimInternals = element => {
    const definition = definitionFor(element);
    const state = elements.get(element)?.state;
    if (host.__tbIsValueOf(element) !== null || definition === undefined || definition.disableInternals || attachedInternals.has(element)
        || (state !== 'precustomized' && state !== 'custom')) {
      throw notSupported('the element cannot have internals attached');
    }
    attachedInternals.add(element);
  };

  // https://html.spec.whatwg.org/multipage/custom-elements.html#dom-elementinternals-shadowroot
  host.__tbInternalsShadowRoot = element => {
    const shadow = shadowRootOf(element) || null;
    return shadow !== null && !shadowsHiddenFromInternals.has(shadow) ? shadow : null;
  };

  // https://html.spec.whatwg.org/multipage/form-control-infrastructure.html#concept-form-reset-control
  host.__tbResetCustomControls = form => {
    if (agent.controlsWithFormAttribute === undefined) return;
    for (const element of host.__tbFormElements(form)) {
      if (customControls.has(element) && isCustom(element)) {
        enqueueCallback(element, elements.get(element).definition, 'formResetCallback', []);
      }
    }
  };
}
