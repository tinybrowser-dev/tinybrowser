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
      const algorithm = { name: slots.algorithm.name };
      if (slots.algorithm.namedCurve !== undefined) algorithm.namedCurve = slots.algorithm.namedCurve;
      if (slots.algorithm.hash !== undefined) algorithm.hash = { name: slots.algorithm.hash };
      if (slots.algorithm.length !== undefined) algorithm.length = slots.algorithm.length;
      return algorithm;
    }
    get usages() { return Object.freeze(keySlots.get(this).usages.slice()); }
  }
  const cryptoKey = slots => new CryptoKey(keyBrand, slots);
  const usagesOf = keyUsages => {
    if (keyUsages === undefined) throw new TypeError('keyUsages is required');
    return Array.from(keyUsages, usage => String(usage));
  };
  const requireUsages = (usages, allowed) => {
    if (usages.some(usage => !allowed.includes(usage))) {
      throw new Exception('Unsupported key usage', 'SyntaxError');
    }
  };
  const requireHash = value => {
    if (value === undefined) throw new TypeError('hash is required');
    return hashName(value);
  };
  // https://w3c.github.io/webcrypto/#hmac — the registered hash for HMAC and PBKDF2 is any digest, but the host computes SHA-256 only, so every other hash is refused rather than silently computed as SHA-256
  // https://w3c.github.io/webcrypto/#pbkdf2
  const requireSha256Hash = value => {
    const name = requireHash(value);
    if (name !== 'SHA-256') {
      throw new Exception('Unsupported hash: ' + name, 'NotSupportedError');
    }
    return name;
  };
  const keyOf = key => {
    const slots = keySlots.get(key);
    if (slots === undefined) throw new TypeError('key is not a CryptoKey');
    return slots;
  };
  const requireUsage = (slots, usage) => {
    if (!slots.usages.includes(usage)) {
      throw new Exception('The key is not a ' + usage + ' key', 'InvalidAccessError');
    }
  };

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
      if (typeof extractable !== 'boolean') throw new TypeError('extractable must be a boolean');
      const details = dictionary(algorithm);
      const name = algorithmName(details);
      const usages = usagesOf(keyUsages);
      // https://w3c.github.io/webcrypto/#ecdsa-operations-import-key
      if (name === 'ECDSA') {
        if (format !== 'spki' && format !== 'raw') {
          throw new Exception('Unsupported key format: ' + format, 'NotSupportedError');
        }
        if (details.namedCurve === undefined) throw new TypeError('namedCurve is required');
        if (details.namedCurve !== 'P-256') {
          throw new Exception('Unsupported named curve: ' + details.namedCurve, 'NotSupportedError');
        }
        requireUsages(usages, ['verify']);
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
      // https://w3c.github.io/webcrypto/#ecdh-operations-import-key — an imported ECDH key is the peer's public key, which takes no usages.
      if (name === 'ECDH') {
        if (format !== 'raw') {
          throw new Exception('Unsupported key format: ' + format, 'NotSupportedError');
        }
        if (details.namedCurve === undefined) throw new TypeError('namedCurve is required');
        if (details.namedCurve !== 'P-256') {
          throw new Exception('Unsupported named curve: ' + details.namedCurve, 'NotSupportedError');
        }
        requireUsages(usages, []);
        const publicKey = new __tbUint8Array(
          host.__tbCryptoImportEcdhP256(bufferSource(keyData)),
        );
        return cryptoKey({
          type: 'public',
          extractable,
          algorithm: { name: 'ECDH', namedCurve: 'P-256' },
          usages,
          material: publicKey,
        });
      }
      // https://w3c.github.io/webcrypto/#hmac-operations-import-key
      if (name === 'HMAC') {
        if (format !== 'raw') {
          throw new Exception('Unsupported key format: ' + format, 'NotSupportedError');
        }
        const hash = requireSha256Hash(details.hash);
        requireUsages(usages, ['sign', 'verify']);
        const material = new __tbUint8Array(bufferSource(keyData));
        return cryptoKey({
          type: 'secret',
          extractable,
          algorithm: { name: 'HMAC', hash, length: material.byteLength * 8 },
          usages,
          material,
        });
      }
      // https://w3c.github.io/webcrypto/#pbkdf2-operations-import-key
      if (name === 'PBKDF2') {
        if (format !== 'raw') {
          throw new Exception('Unsupported key format: ' + format, 'NotSupportedError');
        }
        // https://w3c.github.io/webcrypto/#pbkdf2-operations-import-key — the hash belongs to deriveBits params, so the imported key's algorithm is only its name and Chrome reports it that way
        requireUsages(usages, ['deriveBits', 'deriveKey']);
        const material = new __tbUint8Array(bufferSource(keyData));
        return cryptoKey({
          type: 'secret',
          extractable,
          algorithm: { name: 'PBKDF2' },
          usages,
          material,
        });
      }
      throw new Exception('Unsupported algorithm', 'NotSupportedError');
    }

    // https://w3c.github.io/webcrypto/#SubtleCrypto-method-generateKey
    async generateKey(algorithm, extractable, keyUsages) {
      if (!subtleSlots.has(this)) throw new TypeError('Illegal invocation');
      if (typeof extractable !== 'boolean') throw new TypeError('extractable must be a boolean');
      const details = dictionary(algorithm);
      if (algorithmName(details) !== 'ECDH') {
        throw new Exception('Unsupported algorithm', 'NotSupportedError');
      }
      if (details.namedCurve === undefined) throw new TypeError('namedCurve is required');
      if (details.namedCurve !== 'P-256') {
        throw new Exception('Unsupported named curve: ' + details.namedCurve, 'NotSupportedError');
      }
      const usages = usagesOf(keyUsages);
      if (usages.length === 0) throw new Exception('Key usages cannot be empty', 'SyntaxError');
      requireUsages(usages, ['deriveBits', 'deriveKey']);
      const bytes = new __tbUint8Array(host.__tbCryptoGenerateEcdhP256());
      const algorithmSlots = { name: 'ECDH', namedCurve: 'P-256' };
      return {
        publicKey: cryptoKey({
          type: 'public',
          extractable: true,
          algorithm: algorithmSlots,
          usages: [],
          material: bytes.slice(32),
        }),
        privateKey: cryptoKey({
          type: 'private',
          extractable,
          algorithm: algorithmSlots,
          usages,
          material: bytes.slice(0, 32),
        }),
      };
    }

    // https://w3c.github.io/webcrypto/#SubtleCrypto-method-exportKey
    async exportKey(format, key) {
      if (!subtleSlots.has(this)) throw new TypeError('Illegal invocation');
      if (format !== 'raw') {
        throw new Exception('Unsupported key format: ' + format, 'NotSupportedError');
      }
      const slots = keyOf(key);
      if (!slots.extractable) {
        throw new Exception('the key is not extractable', 'InvalidAccessError');
      }
      if (slots.type === 'private') {
        throw new Exception('a private key cannot be exported', 'InvalidAccessError');
      }
      return slots.material.slice().buffer;
    }

    // https://w3c.github.io/webcrypto/#SubtleCrypto-method-deriveBits
    async deriveBits(algorithm, baseKey, length) {
      if (!subtleSlots.has(this)) throw new TypeError('Illegal invocation');
      const details = dictionary(algorithm);
      const name = algorithmName(details);
      const slots = keyOf(baseKey);
      if (name === 'ECDH') {
        // https://w3c.github.io/webcrypto/#ecdh-operations-derive-bits
        if (slots.algorithm.name !== 'ECDH' || slots.type !== 'private') {
          throw new Exception('the key is not an ECDH private key', 'InvalidAccessError');
        }
        requireUsage(slots, 'deriveBits');
        if (!Number.isInteger(length) || length <= 0 || length > 256 || length % 8 !== 0) {
          throw new Exception('a random P-256 key derivation needs 256 bits', 'OperationError');
        }
        const peer = keyOf(details.public);
        if (peer.algorithm.name !== 'ECDH' || peer.type !== 'public') {
          throw new Exception('the peer key is not an ECDH public key', 'InvalidAccessError');
        }
        return new __tbUint8Array(
          host.__tbCryptoEcdhDeriveP256(slots.material, peer.material),
        ).buffer;
      }
      if (name === 'PBKDF2') {
        // https://w3c.github.io/webcrypto/#pbkdf2-operations-derive-bits
        if (slots.algorithm.name !== 'PBKDF2' || slots.type !== 'secret') {
          throw new Exception('the key is not a PBKDF2 key', 'InvalidAccessError');
        }
        requireUsage(slots, 'deriveBits');
        requireSha256Hash(details.hash);
        if (!Number.isInteger(length) || length <= 0 || length % 8 !== 0) {
          throw new Exception('the derived bit length must be a positive multiple of 8', 'OperationError');
        }
        if (!Number.isInteger(details.iterations) || details.iterations <= 0) {
          throw new Exception('iterations must be a positive integer', 'OperationError');
        }
        const salt = bufferSource(details.salt);
        return new __tbUint8Array(host.__tbCryptoPbkdf2Sha256(
          slots.material,
          salt,
          details.iterations,
          length / 8,
        )).buffer;
      }
      throw new Exception('Unsupported algorithm', 'NotSupportedError');
    }

    // https://w3c.github.io/webcrypto/#SubtleCrypto-method-sign
    async sign(algorithm, key, data) {
      if (!subtleSlots.has(this)) throw new TypeError('Illegal invocation');
      const details = dictionary(algorithm);
      if (algorithmName(details) !== 'HMAC') {
        throw new Exception('Unsupported algorithm', 'NotSupportedError');
      }
      const slots = keyOf(key);
      if (slots.algorithm.name !== 'HMAC' || slots.type !== 'secret') {
        throw new Exception('the key is not an HMAC key', 'InvalidAccessError');
      }
      requireUsage(slots, 'sign');
      return new __tbUint8Array(
        host.__tbCryptoHmacSha256(slots.material, bufferSource(data)),
      ).buffer;
    }

    // https://w3c.github.io/webcrypto/#SubtleCrypto-method-verify
    async verify(algorithm, key, signature, data) {
      if (!subtleSlots.has(this)) throw new TypeError('Illegal invocation');
      const details = dictionary(algorithm);
      const name = algorithmName(details);
      if (name === 'HMAC') {
        // https://w3c.github.io/webcrypto/#hmac-operations-verify
        const slots = keyOf(key);
        if (slots.algorithm.name !== 'HMAC' || slots.type !== 'secret') {
          throw new Exception('the key is not an HMAC key', 'InvalidAccessError');
        }
        requireUsage(slots, 'verify');
        const expected = new __tbUint8Array(
          host.__tbCryptoHmacSha256(slots.material, bufferSource(data)),
        );
        const actual = bufferSource(signature);
        if (actual.byteLength !== expected.byteLength) return false;
        let difference = 0;
        for (let index = 0; index < expected.byteLength; index++) {
          difference |= actual[index] ^ expected[index];
        }
        return difference === 0;
      }
      if (name !== 'ECDSA') {
        throw new Exception('Unsupported algorithm', 'NotSupportedError');
      }
      if (details.hash === undefined) throw new TypeError('hash is required');
      const hash = hashName(details.hash);
      const slots = keyOf(key);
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
