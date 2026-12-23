import {
  __tbBrand, __tbIDLBoolean, __tbIDLDictionary, __tbIDLEnum, __tbIDLResultDictionary,
  __tbIDLSequence, __tbIDLString, __tbIDLTypedArrayBuffer, __tbIDLTypedArrayByteLength,
  __tbIDLTypedArrayByteOffset, __tbIDLTypedArraySet, __tbIDLTypedArrayTag, __tbInstallInterface,
} from '../bindings.js';
import {
  Number, Symbol, TypeError, __tbApply, __tbArray, __tbAsciiLower, __tbBytesCopy,
  __tbDefineProperty, __tbJsonParse, __tbJsonStringify, __tbNumberIsFinite, __tbObjectKeys,
  __tbSetPrototypeOf, __tbStringSplit, __tbUint8Array,
} from '../primordials.js';
import { __tbBufferSource, __tbBufferSourceBytes, __tbIsBufferSource } from './encoding.js';

// https://w3c.github.io/webcrypto/#Crypto-interface
{
  const Exception = DOMException;
  const QuotaExceeded = globalThis.QuotaExceededError;
  const hexDigits = '0123456789abcdef';
  // https://w3c.github.io/webcrypto/#Crypto-method-getRandomValues
  const fill = bytes => {
    __tbApply(__tbIDLTypedArraySet, bytes, [
      host.__tbRandomBytes(__tbApply(__tbIDLTypedArrayByteLength, bytes, [])),
    ]);
  };
  const isIntegerType = tag => {
    switch (tag) {
      case 'Int8Array':
      case 'Uint8Array':
      case 'Uint8ClampedArray':
      case 'Int16Array':
      case 'Uint16Array':
      case 'Int32Array':
      case 'Uint32Array':
      case 'BigInt64Array':
      case 'BigUint64Array':
        return true;
      default:
        return false;
    }
  };

  const contains = (list, value) => {
    for (let index = 0; index < list.length; index++) {
      if (list[index] === value) return true;
    }
    return false;
  };

  // https://webidl.spec.whatwg.org/#EnforceRange
  const enforceRange = maximum => value => {
    const number = Number(value);
    if (!__tbNumberIsFinite(number)) throw new TypeError('value is not a finite number');
    const integer = Math.trunc(number);
    if (integer < 0 || integer > maximum) throw new TypeError('value is out of range');
    return integer + 0;
  };
  const octet = enforceRange(0xff);
  const unsignedShort = enforceRange(0xffff);
  const unsignedLong = enforceRange(0xffffffff);

  // https://w3c.github.io/webcrypto/#dfn-RecognizedKeyUsage
  // https://wicg.github.io/webcrypto-modern-algos/#dom-keyusage
  const recognizedUsages = [
    'encrypt', 'decrypt', 'sign', 'verify', 'deriveKey', 'deriveBits', 'wrapKey', 'unwrapKey',
    'encapsulateKey', 'encapsulateBits', 'decapsulateKey', 'decapsulateBits',
  ];
  const keyFormats = ['raw', 'spki', 'pkcs8', 'jwk'];
  const keyUsageSequence = value =>
    __tbIDLSequence(value, usage => __tbIDLEnum(usage, recognizedUsages));
  const keyFormat = value => __tbIDLEnum(value, keyFormats);
  // https://w3c.github.io/webcrypto/#dfn-normalize-usages
  const normalizeUsages = usages => {
    const normalized = [];
    for (let index = 0; index < recognizedUsages.length; index++) {
      const usage = recognizedUsages[index];
      if (contains(usages, usage)) __tbArray.push(normalized, usage);
    }
    return normalized;
  };

  const keySlots = host.slots('tinybrowser.cryptokey.data');
  const keyBrand = Symbol('CryptoKey');
  // https://w3c.github.io/webcrypto/#dfn-KeyAlgorithm
  const keyAlgorithm = value => {
    const algorithm = { name: value.name };
    if (value.hash !== undefined) algorithm.hash = { name: value.hash };
    if (value.length !== undefined) algorithm.length = value.length;
    if (value.namedCurve !== undefined) algorithm.namedCurve = value.namedCurve;
    return algorithm;
  };
  // https://w3c.github.io/webcrypto/#CryptoKey-interface
  class CryptoKey {
    constructor(brand, slots) {
      if (brand !== keyBrand) throw new TypeError('Illegal constructor');
      keySlots.set(this, slots);
    }
    get type() { return __tbBrand(this, keySlots).type; }
    get extractable() { return __tbBrand(this, keySlots).extractable; }
    get algorithm() {
      // https://w3c.github.io/webcrypto/#dfn-cached-ecmascript-object
      const slots = __tbBrand(this, keySlots);
      slots.algorithmCached ??= keyAlgorithm(slots.algorithm);
      return slots.algorithmCached;
    }
    get usages() {
      const slots = __tbBrand(this, keySlots);
      slots.usagesCached ??= __tbArray.map(slots.usages, usage => usage);
      return slots.usagesCached;
    }
  }
  // https://w3c.github.io/webcrypto/#cryptokey-interface-internal-slots
  const cryptoKey = (type, algorithm, extractable, usages, handle) => new CryptoKey(keyBrand, {
    __proto__: null, type, algorithm, extractable, usages: normalizeUsages(usages), handle,
    algorithmCached: undefined, usagesCached: undefined,
  });
  const cryptoKeyArgument = value => {
    __tbBrand(value, keySlots, 'value is not a CryptoKey');
    return value;
  };
  // https://w3c.github.io/webcrypto/#cryptokey-interface-clone
  host.__tbSerializeCryptoKey = value => {
    const slots = keySlots.get(value);
    if (slots === undefined) return undefined;
    return [
      'cryptokey', slots.type, slots.algorithm, slots.extractable, __tbArray.join(slots.usages, ' '),
      host.__tbCryptoBase64UrlEncode(slots.handle),
    ];
  };
  host.__tbDeserializeCryptoKey = (type, algorithm, extractable, usages, handle) => {
    if (host.__tbSecureContext !== true) return undefined;
    return cryptoKey(
      type, algorithm, extractable, __tbApply(__tbStringSplit, usages, [' ']),
      host.__tbCryptoBase64UrlDecode(handle),
    );
  };

  // https://w3c.github.io/webcrypto/#JsonWebKey-dictionary
  const jsonWebKeyMembers = [
    ['alg', __tbIDLString],
    ['crv', __tbIDLString],
    ['d', __tbIDLString],
    ['dp', __tbIDLString],
    ['dq', __tbIDLString],
    ['e', __tbIDLString],
    ['ext', __tbIDLBoolean],
    ['k', __tbIDLString],
    ['key_ops', value => __tbIDLSequence(value, __tbIDLString)],
    ['kty', __tbIDLString],
    ['n', __tbIDLString],
    ['oth', value => __tbIDLSequence(value, prime => __tbIDLDictionary(prime, [
      ['d', __tbIDLString], ['r', __tbIDLString], ['t', __tbIDLString],
    ]))],
    ['p', __tbIDLString],
    ['q', __tbIDLString],
    ['qi', __tbIDLString],
    ['use', __tbIDLString],
    ['x', __tbIDLString],
    ['y', __tbIDLString],
  ];
  const jsonWebKey = value => __tbIDLDictionary(value, jsonWebKeyMembers);
  const jsonWebKeyResult = jwk => __tbIDLResultDictionary(
    jwk, __tbArray.map(jsonWebKeyMembers, member => [
      member[0],
      member[0] === 'key_ops' ? value => __tbArray.map(value, usage => usage) : value => value,
    ]),
  );
  // https://w3c.github.io/webcrypto/#concept-parse-a-jwk
  const parseJsonWebKey = bytes => {
    let key;
    try {
      key = jsonWebKey(__tbJsonParse(host.__tbDecode(bytes, 'utf-8', false, false)));
    } catch {
      throw new Exception('The key is not a JSON Web Key', 'DataError');
    }
    if (key.kty === undefined) throw new Exception('The key has no kty member', 'DataError');
    return key;
  };

  const syntaxError = message => new Exception(message, 'SyntaxError');
  const dataError = message => new Exception(message, 'DataError');
  const operationError = message => new Exception(message, 'OperationError');
  const accessError = message => new Exception(message, 'InvalidAccessError');
  const notSupported = message => new Exception(message, 'NotSupportedError');
  const outputOrFailure = bytes => {
    if (bytes === undefined) throw operationError('The operation failed');
    return bytes;
  };
  const requireUsages = (usages, allowed) => {
    for (let index = 0; index < usages.length; index++) {
      if (!contains(allowed, usages[index])) throw syntaxError('Unsupported key usage');
    }
  };
  // https://w3c.github.io/webcrypto/#dfn-containing-a-bit-sequence
  const firstBits = (bytes, length) => {
    const result = __tbBytesCopy(bytes, 0, Math.ceil(length / 8));
    if (length % 8 !== 0) result[result.length - 1] &= 0xff << (8 - length % 8);
    return result;
  };

  // https://www.rfc-editor.org/rfc/rfc7518#section-6.4
  const importOctetSequence = (jwk, extractable, usages, use, expectedAlgorithm) => {
    if (jwk.kty !== 'oct') throw dataError('The JWK kty member is not "oct"');
    const data = jwk.k === undefined ? undefined : host.__tbCryptoBase64UrlDecode(jwk.k);
    if (data === undefined) throw dataError('The JWK k member is not base64url data');
    const algorithm = expectedAlgorithm(data);
    if (jwk.alg !== undefined && jwk.alg !== algorithm) {
      throw dataError('The JWK alg member does not match the algorithm');
    }
    if (usages.length !== 0 && jwk.use !== undefined && jwk.use !== use) {
      throw dataError('The JWK use member does not match the usages');
    }
    // https://www.rfc-editor.org/rfc/rfc7517#section-4.3
    if (jwk.key_ops !== undefined) {
      for (let index = 0; index < jwk.key_ops.length; index++) {
        for (let later = index + 1; later < jwk.key_ops.length; later++) {
          if (jwk.key_ops[index] === jwk.key_ops[later]) {
            throw dataError('The JWK key_ops member has duplicate values');
          }
        }
      }
      for (let index = 0; index < usages.length; index++) {
        if (!contains(jwk.key_ops, usages[index])) {
          throw dataError('The JWK key_ops member does not contain the usages');
        }
      }
    }
    if (jwk.ext === false && extractable) throw dataError('The JWK is not extractable');
    return data;
  };
  const exportOctetSequence = (slots, algorithm) => ({
    __proto__: null,
    alg: algorithm,
    ext: slots.extractable,
    k: host.__tbCryptoBase64UrlEncode(slots.handle),
    key_ops: __tbSetPrototypeOf(__tbArray.map(slots.usages, usage => usage), null),
    kty: 'oct',
  });

  // https://w3c.github.io/webcrypto/#algorithm-dictionary
  const algorithmIdentifier = value =>
    typeof value === 'object' && value !== null || typeof value === 'function'
      ? value
      : __tbIDLString(value);
  const buffer = [__tbBufferSource, __tbBufferSourceBytes];
  const digestAlgorithm = [algorithmIdentifier, value => normalize(value, 'digest')];
  const algorithmName = [['name', __tbIDLString, true]];
  const parameters = members => {
    const read = [];
    const finish = [];
    for (let index = 0; index < members.length; index++) {
      const [name, type, required] = members[index];
      const [convert, resolve] = typeof type === 'function' ? [type, undefined] : type;
      __tbArray.push(read, [name, convert, required]);
      if (resolve !== undefined) __tbArray.push(finish, [name, resolve]);
    }
    return { __proto__: null, read, finish };
  };
  // https://w3c.github.io/webcrypto/#algorithm-dictionary-members
  const Algorithm = parameters([]);
  // https://w3c.github.io/webcrypto/#dfn-AesCbcParams
  const AesCbcParams = parameters([['iv', buffer, true]]);
  // https://w3c.github.io/webcrypto/#dfn-AesCtrParams
  const AesCtrParams = parameters([['counter', buffer, true], ['length', octet, true]]);
  // https://w3c.github.io/webcrypto/#dfn-AesGcmParams
  const AesGcmParams = parameters([
    ['additionalData', buffer], ['iv', buffer, true], ['tagLength', octet],
  ]);
  // https://w3c.github.io/webcrypto/#dfn-AesKeyGenParams
  // https://w3c.github.io/webcrypto/#dfn-AesDerivedKeyParams
  const AesKeyParams = parameters([['length', unsignedShort, true]]);
  // https://w3c.github.io/webcrypto/#dfn-HmacImportParams
  // https://w3c.github.io/webcrypto/#dfn-HmacKeyGenParams
  const HmacKeyParams = parameters([['hash', digestAlgorithm, true], ['length', unsignedLong]]);
  // https://w3c.github.io/webcrypto/#dfn-HkdfParams
  const HkdfParams = parameters([
    ['hash', digestAlgorithm, true], ['info', buffer, true], ['salt', buffer, true],
  ]);
  // https://w3c.github.io/webcrypto/#dfn-Pbkdf2Params
  const Pbkdf2Params = parameters([
    ['hash', digestAlgorithm, true], ['iterations', unsignedLong, true], ['salt', buffer, true],
  ]);
  // https://w3c.github.io/webcrypto/#dfn-EcKeyGenParams
  // https://w3c.github.io/webcrypto/#dfn-EcKeyImportParams
  const EcKeyParams = parameters([['namedCurve', __tbIDLString, true]]);
  // https://w3c.github.io/webcrypto/#dfn-EcdsaParams
  const EcdsaParams = parameters([['hash', digestAlgorithm, true]]);
  // https://w3c.github.io/webcrypto/#dfn-EcdhKeyDeriveParams
  const EcdhKeyDeriveParams = parameters([['public', cryptoKeyArgument, true]]);

  // https://w3c.github.io/webcrypto/#aes-ctr
  // https://w3c.github.io/webcrypto/#aes-cbc
  // https://w3c.github.io/webcrypto/#aes-gcm
  // https://w3c.github.io/webcrypto/#aes-kw
  const aes = (name, jwkSuffix, allowedUsages, operations) => {
    const jwkAlgorithm = bytes => 'A' + bytes.length * 8 + jwkSuffix;
    const isKeyLength = length => length === 128 || length === 192 || length === 256;
    return {
      __proto__: null,
      ...operations,
      generateKey: {
        parameters: AesKeyParams,
        perform({ length }, extractable, usages) {
          requireUsages(usages, allowedUsages);
          if (!isKeyLength(length)) throw operationError('Invalid AES key length');
          return cryptoKey(
            'secret', { __proto__: null, name, length }, extractable, usages,
            host.__tbRandomBytes(length / 8),
          );
        },
      },
      importKey: {
        parameters: Algorithm,
        perform(_, format, keyData, extractable, usages) {
          requireUsages(usages, allowedUsages);
          let data;
          if (format === 'raw') {
            data = keyData;
          } else if (format === 'jwk') {
            data = importOctetSequence(keyData, extractable, usages, 'enc', jwkAlgorithm);
          } else {
            throw notSupported('Unsupported key format: ' + format);
          }
          const length = data.length * 8;
          if (!isKeyLength(length)) throw dataError('Invalid AES key length');
          return cryptoKey('secret', { __proto__: null, name, length }, extractable, usages, data);
        },
      },
      exportKey: {
        perform(format, slots) {
          if (format === 'raw') return slots.handle;
          if (format === 'jwk') return exportOctetSequence(slots, jwkAlgorithm(slots.handle));
          throw notSupported('Unsupported key format: ' + format);
        },
      },
      getKeyLength: {
        parameters: AesKeyParams,
        perform({ length }) {
          if (!isKeyLength(length)) throw operationError('Invalid AES key length');
          return length;
        },
      },
    };
  };
  const cipherUsages = ['encrypt', 'decrypt', 'wrapKey', 'unwrapKey'];

  // https://w3c.github.io/webcrypto/#aes-ctr-operations-encrypt
  // https://w3c.github.io/webcrypto/#aes-ctr-operations-decrypt
  const applyAesCtr = {
    parameters: AesCtrParams,
    perform({ counter, length }, slots, data) {
      if (counter.length !== 16) throw operationError('The counter must be 16 bytes');
      if (length === 0 || length > 128) throw operationError('Invalid counter length');
      if (length !== 32 && length !== 64 && length !== 128) {
        throw notSupported('Unsupported AES-CTR counter length: ' + length);
      }
      return outputOrFailure(host.__tbCryptoAesCtr(slots.handle, counter, length, data));
    },
  };
  const requireCbcIv = iv => {
    if (iv.length !== 16) throw operationError('The iv must be 16 bytes');
  };
  const requireGcmIv = iv => {
    if (iv.length !== 12 && iv.length !== 16 && iv.length !== 32) {
      throw notSupported('Unsupported AES-GCM iv length: ' + iv.length + ' bytes');
    }
  };
  const gcmTagBytes = (tagLength = 128) => {
    switch (tagLength) {
      case 32: case 64: case 96: case 104: case 112: case 120: case 128:
        return tagLength / 8;
      default:
        throw operationError('Invalid tag length');
    }
  };

  // https://w3c.github.io/webcrypto/#hmac
  const hmacUsages = ['sign', 'verify'];
  const hashBlockBits = hash => (hash === 'SHA-1' || hash === 'SHA-256' ? 512 : 1024);
  const hashOutputBits = {
    __proto__: null, 'SHA-1': 160, 'SHA-256': 256, 'SHA-384': 384, 'SHA-512': 512,
  };
  const hmacJwkAlgorithm = hash => 'HS' + (hash === 'SHA-1' ? '1' : hashOutputBits[hash]);

  // https://w3c.github.io/webcrypto/#hkdf-operations-import-key
  // https://w3c.github.io/webcrypto/#pbkdf2-operations-import-key
  const importDerivationKey = {
    parameters: Algorithm,
    perform({ name }, format, keyData, extractable, usages) {
      if (format !== 'raw') throw notSupported('Unsupported key format: ' + format);
      requireUsages(usages, ['deriveKey', 'deriveBits']);
      if (extractable) throw syntaxError('A derivation key cannot be extractable');
      return cryptoKey('secret', { __proto__: null, name }, extractable, usages, keyData);
    },
  };
  // https://w3c.github.io/webcrypto/#hkdf-operations-get-key-length
  // https://w3c.github.io/webcrypto/#pbkdf2-operations-get-key-length
  const noKeyLength = { parameters: Algorithm, perform: () => null };
  const derivedBytes = length => {
    if (length === null || length % 8 !== 0) {
      throw operationError('The length must be a multiple of 8');
    }
    return length / 8;
  };

  // https://w3c.github.io/webcrypto/#sha
  const sha = name => ({
    __proto__: null,
    digest: { parameters: Algorithm, perform: (_, data) => host.__tbCryptoDigest(name, data) },
  });

  // https://w3c.github.io/webcrypto/#dfn-NamedCurve — P-384 and P-521 have no implementation yet.
  const requireP256 = namedCurve => {
    if (namedCurve !== 'P-256') throw notSupported('Unsupported named curve: ' + namedCurve);
  };
  // https://w3c.github.io/webcrypto/#ecdsa-operations-import-key
  // https://w3c.github.io/webcrypto/#ecdh-operations-import-key
  const importPublicPoint = (name, allowedUsages, read) => ({
    parameters: EcKeyParams,
    perform({ namedCurve }, format, keyData, extractable, usages) {
      requireP256(namedCurve);
      requireUsages(usages, allowedUsages);
      const point = read(format, keyData);
      if (point === undefined) throw dataError('Invalid public key');
      return cryptoKey(
        'public', { __proto__: null, name, namedCurve }, extractable, usages, point,
      );
    },
  });
  const exportPublicPoint = {
    perform(format, slots) {
      if (format !== 'raw') throw notSupported('Unsupported key format: ' + format);
      if (slots.type !== 'public') throw accessError('The key is not a public key');
      return slots.handle;
    },
  };

  // https://w3c.github.io/webcrypto/#algorithm-normalization-internal
  const registry = {
    __proto__: null,
    'AES-CTR': aes('AES-CTR', 'CTR', cipherUsages, {
      encrypt: applyAesCtr,
      decrypt: applyAesCtr,
    }),
    'AES-CBC': aes('AES-CBC', 'CBC', cipherUsages, {
      // https://w3c.github.io/webcrypto/#aes-cbc-operations-encrypt
      encrypt: {
        parameters: AesCbcParams,
        perform({ iv }, slots, plaintext) {
          requireCbcIv(iv);
          return host.__tbCryptoAesCbcEncrypt(slots.handle, iv, plaintext);
        },
      },
      // https://w3c.github.io/webcrypto/#aes-cbc-operations-decrypt
      decrypt: {
        parameters: AesCbcParams,
        perform({ iv }, slots, ciphertext) {
          requireCbcIv(iv);
          return outputOrFailure(host.__tbCryptoAesCbcDecrypt(slots.handle, iv, ciphertext));
        },
      },
    }),
    'AES-GCM': aes('AES-GCM', 'GCM', cipherUsages, {
      // https://w3c.github.io/webcrypto/#aes-gcm-operations-encrypt
      encrypt: {
        parameters: AesGcmParams,
        perform({ iv, additionalData = new __tbUint8Array(0), tagLength }, slots, plaintext) {
          const tagBytes = gcmTagBytes(tagLength);
          requireGcmIv(iv);
          return outputOrFailure(host.__tbCryptoAesGcmEncrypt(
            slots.handle, iv, additionalData, tagBytes, plaintext,
          ));
        },
      },
      // https://w3c.github.io/webcrypto/#aes-gcm-operations-decrypt
      decrypt: {
        parameters: AesGcmParams,
        perform({ iv, additionalData = new __tbUint8Array(0), tagLength }, slots, ciphertext) {
          const tagBytes = gcmTagBytes(tagLength);
          requireGcmIv(iv);
          return outputOrFailure(host.__tbCryptoAesGcmDecrypt(
            slots.handle, iv, additionalData, tagBytes, ciphertext,
          ));
        },
      },
    }),
    'AES-KW': aes('AES-KW', 'KW', ['wrapKey', 'unwrapKey'], {
      // https://w3c.github.io/webcrypto/#aes-kw-operations-wrap-key
      wrapKey: {
        parameters: Algorithm,
        perform: (_, slots, plaintext) =>
          outputOrFailure(host.__tbCryptoAesKeyWrap(slots.handle, plaintext)),
      },
      // https://w3c.github.io/webcrypto/#aes-kw-operations-unwrap-key
      unwrapKey: {
        parameters: Algorithm,
        perform: (_, slots, ciphertext) =>
          outputOrFailure(host.__tbCryptoAesKeyUnwrap(slots.handle, ciphertext)),
      },
    }),
    HMAC: {
      __proto__: null,
      // https://w3c.github.io/webcrypto/#hmac-operations-sign
      sign: {
        parameters: Algorithm,
        perform: (_, slots, data) =>
          host.__tbCryptoHmacSign(slots.algorithm.hash, slots.handle, data),
      },
      // https://w3c.github.io/webcrypto/#hmac-operations-verify
      verify: {
        parameters: Algorithm,
        perform: (_, slots, signature, data) =>
          host.__tbCryptoHmacVerify(slots.algorithm.hash, slots.handle, signature, data),
      },
      // https://w3c.github.io/webcrypto/#hmac-operations-generate-key
      generateKey: {
        parameters: HmacKeyParams,
        perform({ hash, length = hashBlockBits(hash.name) }, extractable, usages) {
          requireUsages(usages, hmacUsages);
          if (length === 0) throw operationError('Invalid HMAC key length');
          const bytes = new __tbUint8Array(Math.ceil(length / 8));
          for (let offset = 0; offset < bytes.length; offset += 65536) {
            fill(new __tbUint8Array(
              __tbApply(__tbIDLTypedArrayBuffer, bytes, []), offset,
              Math.min(65536, bytes.length - offset),
            ));
          }
          return cryptoKey(
            'secret', { __proto__: null, name: 'HMAC', hash: hash.name, length },
            extractable, usages, firstBits(bytes, length),
          );
        },
      },
      // https://w3c.github.io/webcrypto/#hmac-operations-import-key
      importKey: {
        parameters: HmacKeyParams,
        perform({ hash, length }, format, keyData, extractable, usages) {
          if (length === 0) throw dataError('Invalid HMAC key length');
          requireUsages(usages, hmacUsages);
          let data;
          if (format === 'raw') {
            data = keyData;
          } else if (format === 'jwk') {
            data = importOctetSequence(
              keyData, extractable, usages, 'sig', () => hmacJwkAlgorithm(hash.name),
            );
          } else {
            throw notSupported('Unsupported key format: ' + format);
          }
          const available = data.length * 8;
          if (available === 0) throw dataError('The HMAC key is empty');
          if (length !== undefined && (length > available || length <= available - 8)) {
            throw dataError('The HMAC key length does not match the key data');
          }
          const bits = length === undefined ? available : length;
          return cryptoKey(
            'secret', { __proto__: null, name: 'HMAC', hash: hash.name, length: bits },
            extractable, usages, firstBits(data, bits),
          );
        },
      },
      // https://w3c.github.io/webcrypto/#hmac-operations-export-key
      exportKey: {
        perform(format, slots) {
          if (format === 'raw') return slots.handle;
          if (format === 'jwk') {
            return exportOctetSequence(slots, hmacJwkAlgorithm(slots.algorithm.hash));
          }
          throw notSupported('Unsupported key format: ' + format);
        },
      },
      // https://w3c.github.io/webcrypto/#hmac-operations-get-key-length
      getKeyLength: {
        parameters: HmacKeyParams,
        perform({ hash, length = hashBlockBits(hash.name) }) {
          if (length === 0) throw new TypeError('Invalid HMAC key length');
          return length;
        },
      },
    },
    'SHA-1': sha('SHA-1'),
    'SHA-256': sha('SHA-256'),
    'SHA-384': sha('SHA-384'),
    'SHA-512': sha('SHA-512'),
    HKDF: {
      __proto__: null,
      // https://w3c.github.io/webcrypto/#hkdf-operations-derive-bits
      deriveBits: {
        parameters: HkdfParams,
        perform: ({ hash, salt, info }, slots, length) => outputOrFailure(
          host.__tbCryptoHkdf(hash.name, slots.handle, salt, info, derivedBytes(length)),
        ),
      },
      importKey: importDerivationKey,
      getKeyLength: noKeyLength,
    },
    PBKDF2: {
      __proto__: null,
      // https://w3c.github.io/webcrypto/#pbkdf2-operations-derive-bits
      deriveBits: {
        parameters: Pbkdf2Params,
        perform({ hash, salt, iterations }, slots, length) {
          const bytes = derivedBytes(length);
          if (iterations === 0) throw operationError('The iterations must not be zero');
          return outputOrFailure(
            host.__tbCryptoPbkdf2(hash.name, slots.handle, salt, iterations, bytes),
          );
        },
      },
      importKey: importDerivationKey,
      getKeyLength: noKeyLength,
    },
    ECDSA: {
      __proto__: null,
      // https://w3c.github.io/webcrypto/#ecdsa-operations-verify
      verify: {
        parameters: EcdsaParams,
        perform({ hash }, slots, signature, data) {
          if (slots.type !== 'public') throw accessError('The key is not a public key');
          return host.__tbCryptoVerifyEcdsaP256(slots.handle, hash.name, signature, data);
        },
      },
      importKey: importPublicPoint('ECDSA', ['verify'], (format, keyData) => {
        if (format !== 'raw' && format !== 'spki') {
          throw notSupported('Unsupported key format: ' + format);
        }
        return host.__tbCryptoImportEcdsaP256(format, keyData);
      }),
      exportKey: exportPublicPoint,
    },
    ECDH: {
      __proto__: null,
      // https://w3c.github.io/webcrypto/#ecdh-operations-generate-key
      generateKey: {
        parameters: EcKeyParams,
        perform({ namedCurve }, extractable, usages) {
          requireUsages(usages, ['deriveKey', 'deriveBits']);
          requireP256(namedCurve);
          const bytes = host.__tbCryptoGenerateEcdhP256();
          const algorithm = { __proto__: null, name: 'ECDH', namedCurve };
          return {
            privateKey: cryptoKey(
              'private', algorithm, extractable, usages, __tbBytesCopy(bytes, 0, 32),
            ),
            publicKey: cryptoKey('public', algorithm, true, [], __tbBytesCopy(bytes, 32)),
          };
        },
      },
      // https://w3c.github.io/webcrypto/#ecdh-operations-derive-bits
      deriveBits: {
        parameters: EcdhKeyDeriveParams,
        perform(normalized, slots, length) {
          const peer = keySlots.get(normalized.public);
          if (peer.type !== 'public') throw accessError('The peer key is not a public key');
          if (peer.algorithm.name !== normalized.name) {
            throw accessError('The peer key is not an ECDH key');
          }
          if (length !== null && length > 256) throw operationError('The length is too large');
          if (slots.type !== 'private') throw accessError('The key is not a private key');
          if (peer.algorithm.namedCurve !== slots.algorithm.namedCurve) {
            throw accessError('The keys use different curves');
          }
          const secret = host.__tbCryptoEcdhDeriveP256(slots.handle, peer.handle);
          return length === null ? secret : firstBits(secret, length);
        },
      },
      importKey: importPublicPoint('ECDH', [], (format, keyData) => {
        if (format !== 'raw') throw notSupported('Unsupported key format: ' + format);
        return host.__tbCryptoImportEcdhP256(keyData);
      }),
      exportKey: exportPublicPoint,
    },
  };
  // https://w3c.github.io/webcrypto/#algorithm-normalization-normalize-an-algorithm — `name` is read once, as in Chromium and WPT; the spec converts the dictionary twice.
  const registeredNames = { __proto__: null };
  for (const name of __tbObjectKeys(registry)) registeredNames[__tbAsciiLower(name)] = name;
  function normalize(algorithm, operation) {
    if (typeof algorithm === 'string') {
      return normalize({ __proto__: null, name: algorithm }, operation);
    }
    const requested = __tbIDLDictionary(algorithm, algorithmName).name;
    const name = registeredNames[__tbAsciiLower(requested)];
    const registered = name === undefined ? undefined : registry[name][operation];
    if (registered === undefined) {
      throw notSupported('Unrecognized algorithm name: ' + requested);
    }
    const { read, finish } = registered.parameters;
    const normalized = __tbIDLDictionary(algorithm, read);
    normalized.name = name;
    for (let index = 0; index < finish.length; index++) {
      const member = finish[index][0];
      if (normalized[member] !== undefined) {
        normalized[member] = finish[index][1](normalized[member]);
      }
    }
    return normalized;
  }
  const supports = (name, operation) => registry[name][operation] !== undefined;
  const perform = (name, operation, ...args) => {
    const registered = registry[name][operation];
    return __tbApply(registered.perform, registered, args);
  };
  // https://w3c.github.io/webcrypto/#SubtleCrypto-method-wrapKey
  // https://w3c.github.io/webcrypto/#SubtleCrypto-method-unwrapKey
  const normalizeEither = (algorithm, operation, fallback) => {
    try {
      return { normalized: normalize(algorithm, operation), operation };
    } catch {
      return { normalized: normalize(algorithm, fallback), operation: fallback };
    }
  };
  const requireKey = (key, normalized, usage) => {
    const slots = keySlots.get(key);
    if (slots.algorithm.name !== normalized.name) {
      throw accessError('The key does not match the algorithm');
    }
    if (!contains(slots.usages, usage)) {
      throw accessError('The key does not allow the ' + usage + ' usage');
    }
    return slots;
  };
  const requireExportable = key => {
    const slots = keySlots.get(key);
    if (!supports(slots.algorithm.name, 'exportKey')) {
      throw notSupported('The key cannot be exported');
    }
    if (!slots.extractable) throw accessError('The key is not extractable');
    return slots;
  };
  const requireNonEmptyUsages = (key, usages) => {
    if (keySlots.get(key).type !== 'public' && usages.length === 0) {
      throw syntaxError('Key usages cannot be empty');
    }
    return key;
  };
  const importKey = (normalized, format, keyData, extractable, usages) => requireNonEmptyUsages(
    perform(normalized.name, 'importKey', normalized, format, keyData, extractable, usages),
    usages,
  );
  const arrayBuffer = bytes => __tbApply(__tbIDLTypedArrayBuffer, __tbBytesCopy(bytes), []);
  const lengthOrNull = value =>
    value === undefined || value === null ? null : unsignedLong(value);
  const cipher = usage => ({
    types: [algorithmIdentifier, cryptoKeyArgument, __tbBufferSource],
    run(algorithm, key, data) {
      const normalized = normalize(algorithm, usage);
      const bytes = __tbBufferSourceBytes(data);
      const slots = requireKey(key, normalized, usage);
      return arrayBuffer(perform(normalized.name, usage, normalized, slots, bytes));
    },
  });

  // https://w3c.github.io/webcrypto/#subtlecrypto-interface-methods
  const subtleMethods = {
    __proto__: null,
    // https://w3c.github.io/webcrypto/#SubtleCrypto-method-encrypt
    encrypt: cipher('encrypt'),
    // https://w3c.github.io/webcrypto/#SubtleCrypto-method-decrypt
    decrypt: cipher('decrypt'),
    // https://w3c.github.io/webcrypto/#SubtleCrypto-method-sign
    sign: cipher('sign'),
    // https://w3c.github.io/webcrypto/#SubtleCrypto-method-verify
    verify: {
      types: [algorithmIdentifier, cryptoKeyArgument, __tbBufferSource, __tbBufferSource],
      run(algorithm, key, signature, data) {
        const normalized = normalize(algorithm, 'verify');
        const signatureBytes = __tbBufferSourceBytes(signature);
        const bytes = __tbBufferSourceBytes(data);
        const slots = requireKey(key, normalized, 'verify');
        return perform(normalized.name, 'verify', normalized, slots, signatureBytes, bytes);
      },
    },
    // https://w3c.github.io/webcrypto/#SubtleCrypto-method-digest
    digest: {
      types: [algorithmIdentifier, __tbBufferSource],
      run(algorithm, data) {
        const normalized = normalize(algorithm, 'digest');
        return arrayBuffer(perform(normalized.name, 'digest', normalized, __tbBufferSourceBytes(data)));
      },
    },
    // https://w3c.github.io/webcrypto/#SubtleCrypto-method-generateKey
    generateKey: {
      types: [algorithmIdentifier, __tbIDLBoolean, keyUsageSequence],
      run(algorithm, extractable, usages) {
        const normalized = normalize(algorithm, 'generateKey');
        const result = perform(normalized.name, 'generateKey', normalized, extractable, usages);
        requireNonEmptyUsages(keySlots.has(result) ? result : result.privateKey, usages);
        return result;
      },
    },
    // https://w3c.github.io/webcrypto/#SubtleCrypto-method-deriveKey
    deriveKey: {
      types: [
        algorithmIdentifier, cryptoKeyArgument, algorithmIdentifier, __tbIDLBoolean,
        keyUsageSequence,
      ],
      run(algorithm, baseKey, derivedKeyType, extractable, usages) {
        const normalized = normalize(algorithm, 'deriveBits');
        const imported = normalize(derivedKeyType, 'importKey');
        const measured = normalize(derivedKeyType, 'getKeyLength');
        const slots = requireKey(baseKey, normalized, 'deriveKey');
        const length = perform(measured.name, 'getKeyLength', measured);
        const secret = perform(normalized.name, 'deriveBits', normalized, slots, length);
        return importKey(imported, 'raw', secret, extractable, usages);
      },
    },
    // https://w3c.github.io/webcrypto/#SubtleCrypto-method-deriveBits
    deriveBits: {
      types: [algorithmIdentifier, cryptoKeyArgument, lengthOrNull],
      required: 2,
      run(algorithm, baseKey, length) {
        const normalized = normalize(algorithm, 'deriveBits');
        const slots = requireKey(baseKey, normalized, 'deriveBits');
        return arrayBuffer(perform(normalized.name, 'deriveBits', normalized, slots, length));
      },
    },
    // https://w3c.github.io/webcrypto/#SubtleCrypto-method-importKey
    importKey: {
      types: [
        keyFormat, value => (__tbIsBufferSource(value) ? __tbBufferSource(value) : jsonWebKey(value)),
        algorithmIdentifier, __tbIDLBoolean, keyUsageSequence,
      ],
      run(format, keyData, algorithm, extractable, usages) {
        const normalized = normalize(algorithm, 'importKey');
        if ((format === 'jwk') === __tbIsBufferSource(keyData)) {
          throw new TypeError('The key data does not match the key format');
        }
        const data = format === 'jwk' ? keyData : __tbBufferSourceBytes(keyData);
        return importKey(normalized, format, data, extractable, usages);
      },
    },
    // https://w3c.github.io/webcrypto/#SubtleCrypto-method-exportKey
    exportKey: {
      types: [keyFormat, cryptoKeyArgument],
      run(format, key) {
        const slots = requireExportable(key);
        const result = perform(slots.algorithm.name, 'exportKey', format, slots);
        return format === 'jwk' ? jsonWebKeyResult(result) : arrayBuffer(result);
      },
    },
    // https://w3c.github.io/webcrypto/#SubtleCrypto-method-wrapKey
    wrapKey: {
      types: [keyFormat, cryptoKeyArgument, cryptoKeyArgument, algorithmIdentifier],
      run(format, key, wrappingKey, wrapAlgorithm) {
        const { normalized, operation } = normalizeEither(wrapAlgorithm, 'wrapKey', 'encrypt');
        const wrapping = requireKey(wrappingKey, normalized, 'wrapKey');
        const slots = requireExportable(key);
        const exported = perform(slots.algorithm.name, 'exportKey', format, slots);
        const bytes = format === 'jwk'
          ? host.__tbUtf8Encode(__tbJsonStringify(exported))
          : exported;
        return arrayBuffer(perform(normalized.name, operation, normalized, wrapping, bytes));
      },
    },
    // https://w3c.github.io/webcrypto/#SubtleCrypto-method-unwrapKey
    unwrapKey: {
      types: [
        keyFormat, __tbBufferSource, cryptoKeyArgument, algorithmIdentifier, algorithmIdentifier,
        __tbIDLBoolean, keyUsageSequence,
      ],
      run(
        format, wrappedKey, unwrappingKey, unwrapAlgorithm, unwrappedKeyAlgorithm, extractable,
        usages,
      ) {
        const { normalized, operation } = normalizeEither(unwrapAlgorithm, 'unwrapKey', 'decrypt');
        const imported = normalize(unwrappedKeyAlgorithm, 'importKey');
        const wrapped = __tbBufferSourceBytes(wrappedKey);
        const unwrapping = requireKey(unwrappingKey, normalized, 'unwrapKey');
        const bytes = perform(normalized.name, operation, normalized, unwrapping, wrapped);
        const keyData = format === 'jwk' ? parseJsonWebKey(bytes) : bytes;
        return importKey(imported, format, keyData, extractable, usages);
      },
    },
  };

  const subtleSlots = host.slots('tinybrowser.subtlecrypto.data');
  const subtleBrand = Symbol('SubtleCrypto');
  // https://w3c.github.io/webcrypto/#SubtleCrypto-interface
  class SubtleCrypto {
    constructor(brand) {
      if (brand !== subtleBrand) throw new TypeError('Illegal constructor');
      subtleSlots.set(this, true);
    }
  }
  // https://webidl.spec.whatwg.org/#dfn-create-operation-function
  for (const name of __tbObjectKeys(subtleMethods)) {
    const { types, required = types.length, run } = subtleMethods[name];
    const operation = {
      async [name](...args) {
        if (!subtleSlots.has(this)) throw new TypeError('Illegal invocation');
        if (args.length < required) {
          throw new TypeError('SubtleCrypto.' + name + ': insufficient arguments');
        }
        return __tbApply(
          run, undefined, __tbArray.map(types, (convert, index) => convert(args[index])),
        );
      },
    }[name];
    __tbDefineProperty(operation, 'length', { __proto__: null, value: required, configurable: true });
    __tbDefineProperty(SubtleCrypto.prototype, name, {
      __proto__: null, value: operation, writable: true, enumerable: true, configurable: true,
    });
  }

  const subtle = new SubtleCrypto(subtleBrand);
  const [Crypto, crypto] = __tbInstallInterface(class Crypto {
    get subtle() { return subtle; }
    getRandomValues(array) {
      // https://w3c.github.io/webcrypto/#Crypto-method-getRandomValues
      if (!isIntegerType(__tbApply(__tbIDLTypedArrayTag, array, []))) {
        throw new Exception('destination must be an integer TypedArray', 'TypeMismatchError');
      }
      const length = __tbApply(__tbIDLTypedArrayByteLength, array, []);
      if (length > 65536) throw new QuotaExceeded('random byte quota exceeded');
      const bytes = new __tbUint8Array(
        __tbApply(__tbIDLTypedArrayBuffer, array, []),
        __tbApply(__tbIDLTypedArrayByteOffset, array, []),
        length,
      );
      fill(bytes);
      return array;
    }
    randomUUID() {
      const bytes = new __tbUint8Array(16);
      fill(bytes);
      // https://w3c.github.io/webcrypto/#Crypto-method-randomUUID
      bytes[6] = (bytes[6] & 0x0f) | 0x40;
      bytes[8] = (bytes[8] & 0x3f) | 0x80;
      let uuid = '';
      for (let index = 0; index < 16; index++) {
        if (index === 4 || index === 6 || index === 8 || index === 10) uuid += '-';
        uuid += hexDigits[bytes[index] >> 4] + hexDigits[bytes[index] & 0x0f];
      }
      return uuid;
    }
  }, []);
  __tbDefineProperty(globalThis, 'Crypto', {
    __proto__: null, value: Crypto, writable: true, enumerable: false, configurable: true,
  });
  // https://w3c.github.io/webcrypto/#Crypto-interface — a [SecureContext] member is absent from an insecure realm, so the accessor and the classes it names are.
  if (host.__tbSecureContext === true) {
    // https://webidl.spec.whatwg.org/#define-the-attributes
    for (const name of ['type', 'extractable', 'algorithm', 'usages']) {
      __tbDefineProperty(CryptoKey.prototype, name, { __proto__: null, enumerable: true });
    }
    for (const [name, value] of [['SubtleCrypto', SubtleCrypto], ['CryptoKey', CryptoKey]]) {
      __tbDefineProperty(value, 'length', { __proto__: null, value: 0, configurable: true });
      __tbDefineProperty(value.prototype, Symbol.toStringTag, {
        __proto__: null, value: name, configurable: true,
      });
      __tbDefineProperty(globalThis, name, {
        __proto__: null, value, writable: true, enumerable: false, configurable: true,
      });
    }
  } else {
    delete Crypto.prototype.subtle;
  }
  // https://w3c.github.io/webcrypto/#WindowOrWorkerGlobalScope-partial
  __tbDefineProperty(globalThis, 'crypto', {
    __proto__: null, get: () => crypto, enumerable: true, configurable: true,
  });
}
