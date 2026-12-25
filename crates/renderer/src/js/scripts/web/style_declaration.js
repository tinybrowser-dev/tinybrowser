import { __tbBrand, __tbIDLString } from '../bindings.js';
import {
  Array, Number, Proxy, Reflect, String, Symbol, TypeError, __tbApply, __tbArray, __tbAsciiLower,
  __tbDefineProperty, __tbGetOwnPropertyNames, __tbObjectCreate, __tbPrivateMap, __tbSetPrototypeOf,
} from '../primordials.js';

// https://drafts.csswg.org/cssom/#the-cssstyledeclaration-interface
export const __tbCreateDeclaration = (() => {
  const blocks = host.slots('tinybrowser.declaration');
  const blockOf = declaration => __tbBrand(declaration, blocks);
  const requireWritable = block => {
    if (block.set === null) {
      throw new DOMException('The declaration is read-only', 'NoModificationAllowedError');
    }
  };
  // https://webidl.spec.whatwg.org/#LegacyNullToEmptyString
  const toLegacyText = value => value === null ? '' : __tbIDLString(value);
  const requireArguments = (count, needed, name) => {
    if (count < needed) throw new TypeError(`${name} requires ${needed} argument(s)`);
  };

  class CSSStyleDeclaration {
    constructor() { throw new TypeError('Illegal constructor'); }
    get cssText() { return blockOf(this).text(); }
    // https://drafts.csswg.org/cssom/#dom-cssstyledeclaration-csstext
    set cssText(value) {
      const block = blockOf(this);
      const text = toLegacyText(value);
      requireWritable(block);
      block.setText(text);
    }
    get length() { return blockOf(this).names().length; }
    item(index) {
      const block = blockOf(this);
      requireArguments(arguments.length, 1, 'item');
      return block.names()[index >>> 0] ?? '';
    }
    getPropertyValue(property) {
      const block = blockOf(this);
      requireArguments(arguments.length, 1, 'getPropertyValue');
      return block.value(__tbIDLString(property));
    }
    getPropertyPriority(property) {
      const block = blockOf(this);
      requireArguments(arguments.length, 1, 'getPropertyPriority');
      return block.isImportant(__tbIDLString(property)) ? 'important' : '';
    }
    // https://drafts.csswg.org/cssom/#dom-cssstyledeclaration-setproperty
    setProperty(property, value, priority = '') {
      const block = blockOf(this);
      requireArguments(arguments.length, 2, 'setProperty');
      const name = __tbIDLString(property);
      const text = toLegacyText(value);
      const flag = toLegacyText(priority);
      requireWritable(block);
      if (text === '') block.remove(name);
      else if (flag === '') block.set(name, text, false);
      else if (__tbAsciiLower(flag) === 'important') block.set(name, text, true);
    }
    // https://drafts.csswg.org/cssom/#dom-cssstyledeclaration-removeproperty
    removeProperty(property) {
      const block = blockOf(this);
      requireArguments(arguments.length, 1, 'removeProperty');
      const name = __tbIDLString(property);
      requireWritable(block);
      const value = block.value(name);
      block.remove(name);
      return value;
    }
    get parentRule() { return blockOf(this).parentRule(); }
  }
  // https://drafts.csswg.org/cssom/#cssstyleproperties
  function CSSStyleProperties() { throw new TypeError('Illegal constructor'); }
  // https://drafts.csswg.org/css-fonts-4/#cssfontfacedescriptors
  function CSSFontFaceDescriptors() { throw new TypeError('Illegal constructor'); }

  // https://webidl.spec.whatwg.org/#js-iterator
  __tbDefineProperty(CSSStyleDeclaration.prototype, Symbol.iterator, {
    value: Array.prototype.values, writable: true, enumerable: false, configurable: true,
  });

  const propertySupport = new __tbPrivateMap();
  const isSupportedProperty = name => {
    let supported = propertySupport.get(name);
    if (supported === undefined) {
      supported = !name.startsWith('--') && host.__tb_style_property_supported(name);
      propertySupport.set(name, supported);
    }
    return supported;
  };
  const fontFaceDescriptors = [
    'src', 'font-family', 'font-style', 'font-weight', 'font-stretch', 'font-width', 'font-size',
    'size-adjust', 'unicode-range', 'font-feature-settings', 'font-variation-settings',
    'font-named-instance', 'font-display', 'font-language-override', 'ascent-override',
    'descent-override', 'line-gap-override', 'superscript-position-override',
    'subscript-position-override', 'superscript-size-override', 'subscript-size-override',
  ];

  // https://drafts.csswg.org/cssom/#idl-attribute-to-css-property
  const attributeToProperty = attribute => {
    if (attribute === 'cssFloat') return 'float';
    const dashed = attribute.replace(/[A-Z]/g, letter => '-' + letter.toLowerCase());
    if (attribute.includes('-') && dashed !== attribute) return null;
    return dashed.startsWith('webkit-') ? '-' + dashed : dashed;
  };
  // https://drafts.csswg.org/cssom/#css-property-to-idl-attribute
  const propertyToAttribute = property =>
    property.replace(/-([a-z])/g, (_match, letter) => letter.toUpperCase());
  const attributesOf = property => {
    const attributes = [propertyToAttribute(property)];
    if (property.startsWith('-webkit-')) attributes.push(propertyToAttribute(property.slice(1)));
    if (property.includes('-')) attributes.push(property);
    if (property === 'float') attributes.push('cssFloat');
    return attributes;
  };

  // https://webidl.spec.whatwg.org/#interface-prototype-object — each attribute is defined the first time something looks for it, so a realm that never touches styles does not hold accessors for every CSS property.
  const withPropertyAttributes = (target, isSupported, supportedProperties) => {
    const attributes = new __tbPrivateMap();
    let complete = false;
    const define = attribute => {
      if (typeof attribute !== 'string' || attributes.has(attribute)) return;
      const property = attributeToProperty(attribute);
      const supported = property !== null && isSupported(property);
      attributes.set(attribute, supported);
      if (!supported) return;
      const accessors = {
        get() { return blockOf(this).value(property); },
        set(value) { __tbApply(setProperty, this, [property, toLegacyText(value)]); },
      };
      const { get, set } = accessors;
      __tbDefineProperty(get, 'name', { value: `get ${attribute}`, configurable: true });
      __tbDefineProperty(set, 'name', { value: `set ${attribute}`, configurable: true });
      __tbDefineProperty(target, attribute, { get, set, enumerable: true, configurable: true });
    };
    const prototype = new Proxy(target, {
      get(_target, key, receiver) {
        define(key);
        return Reflect.get(target, key, receiver);
      },
      set(_target, key, value, receiver) {
        define(key);
        return Reflect.set(target, key, value, receiver === prototype ? target : receiver);
      },
      has(_target, key) {
        define(key);
        return Reflect.has(target, key);
      },
      getOwnPropertyDescriptor(_target, key) {
        define(key);
        return Reflect.getOwnPropertyDescriptor(target, key);
      },
      defineProperty(_target, key, descriptor) {
        define(key);
        return Reflect.defineProperty(target, key, descriptor);
      },
      deleteProperty(_target, key) {
        define(key);
        return Reflect.deleteProperty(target, key);
      },
      ownKeys() {
        if (!complete) {
          complete = true;
          for (const property of supportedProperties()) {
            for (const attribute of attributesOf(property)) define(attribute);
          }
        }
        return Reflect.ownKeys(target);
      },
    });
    return prototype;
  };
  const setProperty = CSSStyleDeclaration.prototype.setProperty;

  // https://webidl.spec.whatwg.org/#interface-object
  const install = (constructor, prototype) => {
    __tbDefineProperty(prototype, 'constructor', {
      value: constructor, writable: true, enumerable: false, configurable: true,
    });
    __tbDefineProperty(prototype, Symbol.toStringTag, {
      value: constructor.name, writable: false, enumerable: false, configurable: true,
    });
    __tbDefineProperty(globalThis, constructor.name, {
      value: constructor, writable: true, enumerable: false, configurable: true,
    });
  };
  const installDerived = (constructor, isSupported, supportedProperties) => {
    const prototype = withPropertyAttributes(
      __tbObjectCreate(CSSStyleDeclaration.prototype), isSupported, supportedProperties,
    );
    __tbSetPrototypeOf(constructor, CSSStyleDeclaration);
    __tbDefineProperty(constructor, 'prototype', { value: prototype, writable: false });
    install(constructor, prototype);
  };
  for (const name of __tbGetOwnPropertyNames(CSSStyleDeclaration.prototype)) {
    if (name === 'constructor') continue;
    __tbDefineProperty(CSSStyleDeclaration.prototype, name, { enumerable: true });
  }
  install(CSSStyleDeclaration, CSSStyleDeclaration.prototype);
  installDerived(CSSStyleProperties, isSupportedProperty, () => host.__tb_style_property_names());
  installDerived(
    CSSFontFaceDescriptors, property => fontFaceDescriptors.includes(property),
    () => fontFaceDescriptors,
  );

  const toIndex = key => {
    if (typeof key !== 'string' || !/^(?:0|[1-9][0-9]*)$/.test(key)) return -1;
    const index = Number(key);
    return index < 4294967295 ? index : -1;
  };
  const interfaces = { CSSStyleProperties, CSSFontFaceDescriptors };

  // https://webidl.spec.whatwg.org/#js-legacy-platform-objects
  return (name, block) => {
    const declaration = new Proxy(__tbObjectCreate(interfaces[name].prototype), {
      get(target, key, receiver) {
        const index = toIndex(key);
        return index < 0 ? Reflect.get(target, key, receiver) : block.names()[index];
      },
      set(target, key, value, receiver) {
        return toIndex(key) < 0 && Reflect.set(target, key, value, receiver);
      },
      has(target, key) {
        const index = toIndex(key);
        return index < 0 ? Reflect.has(target, key) : index < block.names().length;
      },
      getOwnPropertyDescriptor(target, key) {
        const index = toIndex(key);
        if (index < 0) return Reflect.getOwnPropertyDescriptor(target, key);
        const value = block.names()[index];
        return value === undefined
          ? undefined
          : { value, writable: false, enumerable: true, configurable: true };
      },
      defineProperty(target, key, descriptor) {
        return toIndex(key) < 0 && Reflect.defineProperty(target, key, descriptor);
      },
      deleteProperty(target, key) {
        const index = toIndex(key);
        return index < 0 ? Reflect.deleteProperty(target, key) : index >= block.names().length;
      },
      ownKeys(target) {
        return __tbArray.map(block.names(), (_name, index) => String(index))
          .concat(Reflect.ownKeys(target));
      },
    });
    blocks.set(declaration, block);
    return declaration;
  };
})();

// https://drafts.csswg.org/cssom/#dom-elementcssinlinestyle-style
host.__tbMakeStyle = element => {
  const text = () => host.__tb_inline_style_css_text(element) ?? '';
  // https://drafts.csswg.org/cssom/#update-style-attribute-for
  const updateAttribute = value => {
    if (value === null) return;
    const current = element.getAttribute('style');
    if (current === value || (current === null && value === '')) return;
    element.setAttribute('style', value);
  };
  return __tbCreateDeclaration('CSSStyleProperties', {
    text,
    setText(value) {
      host.__tb_inline_style_set_css_text(element, value);
      element.setAttribute('style', text());
    },
    names: () => host.__tb_inline_style_property_names(element) ?? [],
    value: property => host.__tb_inline_style_get_property(element, property)?.value ?? '',
    isImportant: property => host.__tb_inline_style_get_property(element, property)?.important === true,
    set(property, value, important) {
      updateAttribute(host.__tb_inline_style_set_property(element, property, value, important));
    },
    remove(property) {
      updateAttribute(host.__tb_inline_style_remove_property(element, property));
    },
    parentRule: () => null,
  });
};
