import {
  __tbBrand, __tbDefineEnumerableMembers, __tbDefineInterface, __tbIDLEnum,
} from '../bindings.js';
import { Symbol, __tbDefineProperty } from '../primordials.js';
import { __tbBufferSource, __tbBufferSourceBytes } from './encoding.js';
import { TransformStream, __tbTransformControllerEnqueue, __tbTransformData } from './streams.js';

// https://compression.spec.whatwg.org/
{
  const formats = ['brotli', 'deflate', 'deflate-raw', 'gzip'];
  const transforms = host.slots('tinybrowser.compression.transform');
  // https://compression.spec.whatwg.org/#compress-and-enqueue-a-chunk
  // https://compression.spec.whatwg.org/#compress-flush-and-enqueue
  // https://compression.spec.whatwg.org/#decompress-and-enqueue-a-chunk
  // https://compression.spec.whatwg.org/#decompress-flush-and-enqueue
  const enqueueOutput = (codec, stream, finish) => {
    while (true) {
      const bytes = host.__tbCodecRead(codec, finish);
      if (bytes === null || bytes === undefined) return;
      __tbTransformControllerEnqueue(__tbTransformData.get(stream), bytes);
    }
  };
  // https://streams.spec.whatwg.org/#transformstream-set-up
  const setUpTransform = codec => {
    const stream = new TransformStream({
      __proto__: null,
      transform(chunk) {
        host.__tbCodecWrite(codec, __tbBufferSourceBytes(__tbBufferSource(chunk)));
        enqueueOutput(codec, stream, false);
      },
      flush() {
        enqueueOutput(codec, stream, true);
      },
    });
    return __tbTransformData.get(stream);
  };
  // https://compression.spec.whatwg.org/#compression-stream
  class CompressionStream {
    constructor(format) {
      transforms.set(this, setUpTransform(host.__tbCompressor(__tbIDLEnum(format, formats))));
    }
    get readable() { return __tbBrand(this, transforms).readable; }
    get writable() { return __tbBrand(this, transforms).writable; }
  }
  // https://compression.spec.whatwg.org/#decompression-stream
  class DecompressionStream {
    constructor(format) {
      transforms.set(this, setUpTransform(host.__tbDecompressor(__tbIDLEnum(format, formats))));
    }
    get readable() { return __tbBrand(this, transforms).readable; }
    get writable() { return __tbBrand(this, transforms).writable; }
  }
  for (const constructor of [CompressionStream, DecompressionStream]) {
    __tbDefineEnumerableMembers(constructor.prototype);
    __tbDefineProperty(constructor.prototype, Symbol.toStringTag, {
      __proto__: null, value: constructor.name, writable: false, enumerable: false, configurable: true,
    });
  }
  __tbDefineInterface('CompressionStream', CompressionStream);
  __tbDefineInterface('DecompressionStream', DecompressionStream);
}
