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

  // https://w3c.github.io/webcrypto/#algorithm-normalization-normalize-an-algorithm
  const dictionary = algorithm => {
    if (typeof algorithm === 'string') return { name: algorithm };
    if (algorithm === null || typeof algorithm !== 'object') {
      throw new TypeError('algorithm must be an object or a string');
    }
    return algorithm;
  };
  const algorithmName = algorithm => {
    const name = dictionary(algorithm).name;
    if (typeof name !== 'string') throw new TypeError('algorithm name must be a string');
    return name.toUpperCase();
  };
  const hashName = value => {
    const name = algorithmName(value);
    if (name !== 'SHA-1' && name !== 'SHA-256' && name !== 'SHA-384' && name !== 'SHA-512') {
      throw new Exception('Unrecognized algorithm name: ' + name, 'NotSupportedError');
    }
    return name;
  };
  // https://webidl.spec.whatwg.org/#es-buffer-source-types
  const bufferSource = value => {
    if (value instanceof ArrayBuffer) return new __tbUint8Array(value);
    if (!ArrayBuffer.isView(value)) throw new TypeError('value is not an ArrayBufferView');
    if (typeof SharedArrayBuffer !== 'undefined' && value.buffer instanceof SharedArrayBuffer) {
      throw new TypeError('value is a shared buffer');
    }
    return new __tbUint8Array(value.buffer, value.byteOffset, value.byteLength);
  };

  const keySlots = new WeakMap();
  const keyBrand = Symbol('CryptoKey');
  // https://w3c.github.io/webcrypto/#CryptoKey-interface
  class CryptoKey {
    constructor(brand, slots) {
      if (brand !== keyBrand) throw new TypeError('Illegal constructor');
      keySlots.set(this, slots);
    }
    get type() { return keySlots.get(this).type; }
    get extractable() { return keySlots.get(this).extractable; }
    get algorithm() {
      const slots = keySlots.get(this);
      return { name: slots.algorithm.name, namedCurve: slots.algorithm.namedCurve };
    }
    get usages() { return Object.freeze(keySlots.get(this).usages.slice()); }
  }
  const cryptoKey = slots => new CryptoKey(keyBrand, slots);

  const subtleSlots = new WeakMap();
  const subtleBrand = Symbol('SubtleCrypto');
  // https://w3c.github.io/webcrypto/#SubtleCrypto-interface
  class SubtleCrypto {
    constructor(brand) {
      if (brand !== subtleBrand) throw new TypeError('Illegal constructor');
      subtleSlots.set(this, true);
    }

    // https://w3c.github.io/webcrypto/#SubtleCrypto-method-digest
    async digest(algorithm, data) {
      if (!subtleSlots.has(this)) throw new TypeError('Illegal invocation');
      const name = hashName(algorithm);
      const bytes = bufferSource(data);
      const digest = new __tbUint8Array(host.__tbCryptoDigest(name, bytes));
      return digest.buffer;
    }

    // https://w3c.github.io/webcrypto/#SubtleCrypto-method-importKey
    async importKey(format, keyData, algorithm, extractable, keyUsages) {
      if (!subtleSlots.has(this)) throw new TypeError('Illegal invocation');
      if (format !== 'spki' && format !== 'raw') {
        throw new Exception('Unsupported key format: ' + format, 'NotSupportedError');
      }
      const details = dictionary(algorithm);
      if (algorithmName(details) !== 'ECDSA') {
        throw new Exception('Unsupported algorithm', 'NotSupportedError');
      }
      if (details.namedCurve === undefined) throw new TypeError('namedCurve is required');
      if (details.namedCurve !== 'P-256') {
        throw new Exception('Unsupported named curve: ' + details.namedCurve, 'NotSupportedError');
      }
      if (typeof extractable !== 'boolean') throw new TypeError('extractable must be a boolean');
      if (keyUsages === undefined) throw new TypeError('keyUsages is required');
      const usages = Array.from(keyUsages, usage => String(usage));
      if (usages.some(usage => usage !== 'verify')) {
        throw new Exception('Unsupported key usage', 'SyntaxError');
      }
      const publicKey = new __tbUint8Array(
        host.__tbCryptoImportEcdsaP256(format, bufferSource(keyData)),
      );
      return cryptoKey({
        type: 'public',
        extractable,
        algorithm: { name: 'ECDSA', namedCurve: 'P-256' },
        usages,
        publicKey,
      });
    }

    // https://w3c.github.io/webcrypto/#SubtleCrypto-method-verify
    async verify(algorithm, key, signature, data) {
      if (!subtleSlots.has(this)) throw new TypeError('Illegal invocation');
      const details = dictionary(algorithm);
      if (algorithmName(details) !== 'ECDSA') {
        throw new Exception('Unsupported algorithm', 'NotSupportedError');
      }
      if (details.hash === undefined) throw new TypeError('hash is required');
      const hash = hashName(details.hash);
      const slots = keySlots.get(key);
      if (slots === undefined) throw new TypeError('key is not a CryptoKey');
      if (slots.type !== 'public' || !slots.usages.includes('verify')) {
        throw new Exception('The key is not a verification key', 'InvalidAccessError');
      }
      return host.__tbCryptoVerifyEcdsaP256(
        slots.publicKey,
        hash,
        bufferSource(signature),
        bufferSource(data),
      );
    }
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
    for (const [name, value] of [['SubtleCrypto', SubtleCrypto], ['CryptoKey', CryptoKey]]) {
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
