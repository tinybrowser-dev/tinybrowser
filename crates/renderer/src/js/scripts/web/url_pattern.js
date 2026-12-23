import {
  __tbBrand, __tbIDLBoolean, __tbIDLDictionary, __tbIDLResultDictionary, __tbIDLUSVString,
} from '../bindings.js';
import {
  RegExp, Symbol, TypeError, __tbApply, __tbArray, __tbDefineProperty,
} from '../primordials.js';

// https://urlpattern.spec.whatwg.org/#urlpattern-class
{
  const componentNames = [
    'protocol', 'username', 'password', 'hostname', 'port', 'pathname', 'search', 'hash',
  ];
  const initMembers = __tbArray.map(
    [
      'baseURL', 'hash', 'hostname', 'password', 'pathname', 'port', 'protocol', 'search',
      'username',
    ],
    name => [name, __tbIDLUSVString],
  );
  const optionMembers = [['ignoreCase', __tbIDLBoolean]];
  const specialSchemes = ['ftp', 'file', 'http', 'https', 'ws', 'wss'];
  const patterns = host.slots('URLPattern');
  const PatternRegExp = RegExp;
  const execute = RegExp.prototype.exec;

  const isDictionary = value => value === undefined || value === null ||
    typeof value === 'object' || typeof value === 'function';
  // https://urlpattern.spec.whatwg.org/#typedefdef-urlpatterninput
  const patternInput = value =>
    (isDictionary(value) ? __tbIDLDictionary(value, initMembers) : __tbIDLUSVString(value));
  const packInit = init => {
    const members = __tbArray.map(componentNames, name => init[name]);
    __tbArray.push(members, init.baseURL);
    return members;
  };
  const createRegExp = (source, flags) => {
    try {
      return new PatternRegExp(source, flags);
    } catch {
      throw new TypeError('Invalid regular expression in pattern: ' + source);
    }
  };
  // https://urlpattern.spec.whatwg.org/#protocol-component-matches-a-special-scheme
  const matchesSpecialScheme = source => {
    const regexp = createRegExp(source, 'v');
    for (let index = 0; index < specialSchemes.length; index++) {
      if (__tbApply(execute, regexp, [specialSchemes[index]]) !== null) return true;
    }
    return false;
  };
  // https://urlpattern.spec.whatwg.org/#url-pattern-create
  const createPattern = (input, baseURL, ignoreCase) => {
    const compiled = host.__tbUrlPatternCompile(
      typeof input === 'string' ? input : packInit(input), baseURL, matchesSpecialScheme,
    );
    const pattern = { __proto__: null, hasRegExpGroups: false };
    for (let index = 0; index < componentNames.length; index++) {
      const name = componentNames[index];
      const component = compiled[index];
      const flags = ignoreCase && (name === 'pathname' || name === 'search' || name === 'hash')
        ? 'vi'
        : 'v';
      pattern[name] = {
        __proto__: null,
        patternString: component[0],
        regexp: createRegExp(component[1], flags),
        groupNames: component[2],
      };
      if (component[3]) pattern.hasRegExpGroups = true;
    }
    return pattern;
  };

  // https://urlpattern.spec.whatwg.org/#create-a-component-match-result
  const componentResult = (component, input, matched) => {
    const groups = {};
    for (let index = 0; index < component.groupNames.length; index++) {
      __tbDefineProperty(groups, component.groupNames[index], {
        __proto__: null, value: matched[index + 1],
        writable: true, enumerable: true, configurable: true,
      });
    }
    return { groups, input };
  };
  // https://urlpattern.spec.whatwg.org/#dictdef-urlpatternresult
  const resultMembers = __tbArray.map(
    [
      'hash', 'hostname', 'inputs', 'password', 'pathname', 'port', 'protocol', 'search',
      'username',
    ],
    name => [name, value => value],
  );
  // https://urlpattern.spec.whatwg.org/#url-pattern-match
  const match = (pattern, input, baseURL) => {
    const inputs = [input];
    let values;
    if (typeof input === 'string') {
      if (baseURL !== undefined) __tbArray.push(inputs, baseURL);
      values = host.__tbUrlPatternStringInput(input, baseURL);
    } else {
      if (baseURL !== undefined) {
        throw new TypeError('A base URL is only allowed with a URL string');
      }
      values = host.__tbUrlPatternInitInput(packInit(input));
    }
    if (values === null || values === undefined) return null;
    const result = { __proto__: null, inputs };
    for (let index = 0; index < componentNames.length; index++) {
      const name = componentNames[index];
      const matched = __tbApply(execute, pattern[name].regexp, [values[index]]);
      if (matched === null) return null;
      result[name] = componentResult(pattern[name], values[index], matched);
    }
    return __tbIDLResultDictionary(result, resultMembers);
  };
  const matchArguments = (value, input, baseURL) => {
    const pattern = __tbBrand(value, patterns);
    const converted = patternInput(input);
    return match(pattern, converted, baseURL === undefined ? undefined : __tbIDLUSVString(baseURL));
  };

  // https://urlpattern.spec.whatwg.org/#urlpattern
  class URLPattern {
    constructor(input, baseURLOrOptions, options) {
      // https://webidl.spec.whatwg.org/#dfn-overload-resolution-algorithm
      const hasBaseURL = arguments.length > 2 || !isDictionary(baseURLOrOptions);
      const converted = patternInput(input);
      const baseURL = hasBaseURL ? __tbIDLUSVString(baseURLOrOptions) : undefined;
      const { ignoreCase = false } =
        __tbIDLDictionary(hasBaseURL ? options : baseURLOrOptions, optionMembers);
      patterns.set(this, createPattern(converted, baseURL, ignoreCase));
    }
    get protocol() { return __tbBrand(this, patterns).protocol.patternString; }
    get username() { return __tbBrand(this, patterns).username.patternString; }
    get password() { return __tbBrand(this, patterns).password.patternString; }
    get hostname() { return __tbBrand(this, patterns).hostname.patternString; }
    get port() { return __tbBrand(this, patterns).port.patternString; }
    get pathname() { return __tbBrand(this, patterns).pathname.patternString; }
    get search() { return __tbBrand(this, patterns).search.patternString; }
    get hash() { return __tbBrand(this, patterns).hash.patternString; }
    // https://urlpattern.spec.whatwg.org/#dom-urlpattern-hasregexpgroups
    get hasRegExpGroups() { return __tbBrand(this, patterns).hasRegExpGroups; }
    // https://urlpattern.spec.whatwg.org/#dom-urlpattern-test
    test(input, baseURL) { return matchArguments(this, input, baseURL) !== null; }
    // https://urlpattern.spec.whatwg.org/#dom-urlpattern-exec
    exec(input, baseURL) { return matchArguments(this, input, baseURL); }
  }
  // https://webidl.spec.whatwg.org/#es-interfaces
  for (const name of [...componentNames, 'hasRegExpGroups', 'test', 'exec']) {
    __tbDefineProperty(URLPattern.prototype, name, { __proto__: null, enumerable: true });
  }
  for (const operation of [URLPattern, URLPattern.prototype.test, URLPattern.prototype.exec]) {
    __tbDefineProperty(operation, 'length', { __proto__: null, value: 0, configurable: true });
  }
  __tbDefineProperty(URLPattern.prototype, Symbol.toStringTag, {
    __proto__: null, value: 'URLPattern', configurable: true,
  });
  __tbDefineProperty(globalThis, 'URLPattern', {
    __proto__: null, value: URLPattern, writable: true, enumerable: false, configurable: true,
  });
}
