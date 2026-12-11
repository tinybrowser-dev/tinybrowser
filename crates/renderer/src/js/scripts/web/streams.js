// https://streams.spec.whatwg.org/#queue-with-sizes
const __tbEnqueueWithSize = (queue, sizes, chunk, size) => {
  const numeric = Number(size);
  if (!(numeric >= 0) || numeric === Infinity) {
    throw new RangeError('The chunk size must be a finite non-negative number');
  }
  __tbArray.push(queue, chunk);
  __tbArray.push(sizes, numeric);
  return numeric;
};
const __tbDequeueWithSize = (queue, sizes) => {
  const chunk = __tbArray.shift(queue);
  const size = __tbArray.shift(sizes);
  return { chunk, size };
};
const __tbExtractHighWaterMark = (strategy, fallback) => {
  // https://streams.spec.whatwg.org/#extract-high-water-mark
  const object = strategy === undefined ? {} : Object(strategy);
  const highWaterMark = object.highWaterMark;
  if (highWaterMark === undefined) return fallback;
  const value = Number(highWaterMark);
  if (Number.isNaN(value) || value < 0) throw new RangeError('The high water mark must be a non-negative number');
  return value;
};
const __tbExtractSizeAlgorithm = strategy => {
  // https://streams.spec.whatwg.org/#es-size-algorithm
  const object = strategy === undefined ? {} : Object(strategy);
  const size = object.size;
  if (size === undefined) return () => 1;
  if (typeof size !== 'function') throw new TypeError('The size property must be a function');
  return chunk => Number(__tbApply(size, undefined, [chunk]));
};
const __tbStreamDictionary = value => {
  // https://webidl.spec.whatwg.org/#es-dictionary
  if (value === undefined || value === null) return {};
  if (typeof value !== 'object' && typeof value !== 'function') throw new TypeError('The options argument must be an object');
  return value;
};
const __tbStreamResult = (value, done) => {
  // https://streams.spec.whatwg.org/#readable-stream-reader-read
  return { value, done };
};
const __tbStreamInternalResult = (value, done) => {
  const result = __tbObjectCreate(null);
  result.value = value;
  result.done = done;
  return result;
};
const __tbPromiseResolve = value => new Promise(resolve => resolve(value));
const __tbWaitAll = promises => new Promise((resolve, reject) => {
  // https://tc39.es/ecma262/#sec-promise.all — avoid resolving with the results array, which user code can observe.
  let remaining = promises.length;
  let failed = false;
  if (remaining === 0) {
    resolve();
    return;
  }
  for (let index = 0; index < promises.length; index++) {
    Promise.resolve(promises[index]).then(() => {
      remaining--;
      if (remaining === 0 && !failed) resolve();
    }, error => {
      if (!failed) {
        failed = true;
        reject(error);
      }
    });
  }
});
const __tbWaitActions = actions => new Promise((resolve, reject) => {
  // https://streams.spec.whatwg.org/#readable-stream-pipe-to — prefer the first action's rejection.
  const results = [];
  let remaining = actions.length;
  const finish = () => {
    for (let index = 0; index < results.length; index++) {
      if (results[index] !== undefined && results[index].failed) {
        reject(results[index].error);
        return;
      }
    }
    resolve();
  };
  if (remaining === 0) {
    resolve();
    return;
  }
  for (let index = 0; index < actions.length; index++) {
    Promise.resolve(actions[index]).then(() => {
      results[index] = { failed: false };
      remaining--;
      if (remaining === 0) finish();
    }, error => {
      results[index] = { failed: true, error };
      remaining--;
      if (remaining === 0) finish();
    });
  }
});
const __tbCallback = (object, name) => {
  const value = object[name];
  if (value === undefined) return null;
  if (typeof value !== 'function') throw new TypeError(name + ' must be a function');
  return value;
};

// https://streams.spec.whatwg.org/#readable-stream-transfer
const __tbStreamFromPort = port => {
  const pulls = [];
  let controller = null;
  let finished = false;
  const wake = () => {
    while (pulls.length > 0) {
      const resolve = __tbArray.shift(pulls);
      resolve();
    }
  };
  const stream = new __tbReadableStream({
    start(value) { controller = value; },
    pull() {
      if (finished) return undefined;
      return new Promise(resolve => {
        __tbArray.push(pulls, resolve);
        port.postMessage('pull');
      });
    },
    cancel(reason) {
      if (finished) return;
      finished = true;
      wake();
      try { port.postMessage(['cancel', reason]); } catch (error) { /* the peer is gone */ }
      port.close();
    },
  });
  port.onmessage = event => {
    const message = event.data;
    if (!__tbIsArray(message)) return;
    if (message[0] === 'chunk') {
      controller.enqueue(message[1]);
      wake();
    } else if (message[0] === 'close') {
      finished = true;
      controller.close();
      wake();
      port.close();
    } else if (message[0] === 'error') {
      finished = true;
      controller.error(message[1]);
      wake();
      port.close();
    }
  };
  return stream;
};

const __tbReadableData = host.slots('tinybrowser.readablestream.data');
const __tbReadableReaderData = host.slots('tinybrowser.readablestream.reader.data');
const __tbReadableControllerData = host.slots('tinybrowser.readablestream.controller.data');
const __tbByteControllerData = host.slots('tinybrowser.bytestream.controller.data');
const __tbBYOBRequestData = host.slots('tinybrowser.byobrequest.data');
const __tbWritableData = host.slots('tinybrowser.writable.data');
const __tbWritableWriterData = host.slots('tinybrowser.writable.writer.data');
const __tbWritableControllerData = host.slots('tinybrowser.writable.controller.data');
const __tbTransformData = host.slots('tinybrowser.transformstream.data');
const __tbTransformControllerData = host.slots('tinybrowser.transformcontroller.data');
const __tbReadableAsyncIteratorData = host.slots('tinybrowser.readablestream.asynciterator.data');
const __tbReadableBrand = value => __tbBrand(value, __tbReadableData);
const __tbWritableBrand = value => __tbBrand(value, __tbWritableData);
const __tbTransformBrand = value => __tbBrand(value, __tbTransformData);
const __tbTransformControllerBrand = value => __tbBrand(value, __tbTransformControllerData);
const __tbReaderOf = data => data.reader === null ? null : __tbReadableReaderData.get(data.reader);
const __tbWriterOf = data => data.writer === null ? null : __tbWritableWriterData.get(data.writer);
const __tbReadableControllerStream = value => {
  const info = __tbReadableControllerData.get(value);
  if (info === undefined) throw new TypeError('Illegal invocation');
  return info.stream;
};
const __tbByteControllerStream = value => {
  const info = __tbByteControllerData.get(value);
  if (info === undefined) throw new TypeError('Illegal invocation');
  return info.stream;
};
const __tbWritableControllerStream = value => {
  const info = __tbWritableControllerData.get(value);
  if (info === undefined) throw new TypeError('Illegal invocation');
  return info.stream;
};
const __tbDefineEnumerableMembers = prototype => {
  const names = __tbGetOwnPropertyNames(prototype);
  for (let index = 0; index < names.length; index++) {
    const name = names[index];
    if (name === 'constructor') continue;
    const descriptor = __tbGetOwnPropertyDescriptor(prototype, name);
    descriptor.enumerable = true;
    __tbDefineProperty(prototype, name, descriptor);
  }
};
const __tbInstallStreamGlobal = (name, constructor) => {
  // https://webidl.spec.whatwg.org/#es-interfaces
  __tbDefineEnumerableMembers(constructor.prototype);
  __tbDefineProperty(globalThis, name, {
    __proto__: null, value: constructor, writable: true, enumerable: false, configurable: true,
  });
};
const __tbSetFunctionLength = (functionObject, length) => {
  __tbDefineProperty(functionObject, 'length', { __proto__: null, value: length, configurable: true });
};

const __tbReadableQueueSize = data => data.queueTotalSize;
const __tbReadableDesiredSize = data => {
  if (data.state === 'errored') return null;
  if (data.state === 'closed') return 0;
  return data.highWaterMark - __tbReadableQueueSize(data);
};
const __tbReadableCanCloseOrEnqueue = data =>
  data.closeRequested === false && data.state === 'readable';
const __tbReadableHasBackpressure = data => !__tbReadableShouldCallPull(data);
const __tbReadableShouldCallPull = data => {
  // https://streams.spec.whatwg.org/#readable-stream-default-controller-should-call-pull
  if (!__tbReadableCanCloseOrEnqueue(data)) return false;
  if (!data.started) return false;
  const reader = __tbReaderOf(data);
  if (reader !== null && (reader.readRequests.length > 0 || reader.readIntoRequests.length > 0)) return true;
  return __tbReadableDesiredSize(data) > 0;
};
const __tbReadablePullIfNeeded = data => {
  // https://streams.spec.whatwg.org/#readable-stream-default-controller-call-pull-if-needed
  if (!__tbReadableShouldCallPull(data)) return;
  if (data.pulling) {
    data.pullAgain = true;
    return;
  }
  data.pulling = true;
  let result;
  try {
    result = data.pullAlgorithm();
  } catch (error) {
    data.pulling = false;
    __tbReadableError(data, error);
    return;
  }
  Promise.resolve(result).then(() => {
    data.pulling = false;
    if (data.pullAgain) {
      data.pullAgain = false;
      __tbReadablePullIfNeeded(data);
    }
  }, error => {
    data.pulling = false;
    __tbReadableError(data, error);
  });
};
const __tbReadableResetQueue = data => {
  data.chunks.length = 0;
  data.sizes.length = 0;
  data.queueTotalSize = 0;
};
const __tbReadableFulfillReadRequest = (data, chunk, done) => {
  const reader = __tbReaderOf(data);
  if (reader === null || reader.readRequests.length === 0) return false;
  const request = __tbArray.shift(reader.readRequests);
  request.settle(chunk, done);
  return true;
};
const __tbReadableClose = data => {
  // https://streams.spec.whatwg.org/#readable-stream-close — a byte stream's pending read-into request stays pending until its view is responded to.
  data.state = 'closed';
  const reader = __tbReaderOf(data);
  if (reader === null) return;
  reader.resolveClosed();
  const requests = reader.readRequests;
  reader.readRequests = [];
  for (let index = 0; index < requests.length; index++) requests[index].settle(undefined, true);
};
const __tbReadableError = (data, error) => {
  // https://streams.spec.whatwg.org/#readable-stream-error
  if (data.state !== 'readable') return;
  data.state = 'errored';
  data.storedError = error;
  __tbByteRequestInvalidate(data);
  __tbReadableResetQueue(data);
  const reader = __tbReaderOf(data);
  if (reader === null) return;
  reader.rejectClosed(error);
  const requests = reader.readRequests;
  reader.readRequests = [];
  for (let index = 0; index < requests.length; index++) requests[index].reject(error);
  const intoRequests = reader.readIntoRequests;
  reader.readIntoRequests = [];
  for (let index = 0; index < intoRequests.length; index++) intoRequests[index].reject(error);
};
const __tbReadableCancel = (data, reason) => {
  // https://streams.spec.whatwg.org/#readable-stream-cancel
  data.disturbed = true;
  if (data.state === 'closed') return Promise.resolve();
  if (data.state === 'errored') return Promise.reject(data.storedError);
  __tbReadableClose(data);
  __tbReadableResetQueue(data);
  __tbByteRequestInvalidate(data);
  const reader = __tbReaderOf(data);
  if (reader !== null) {
    const intoRequests = reader.readIntoRequests;
    reader.readIntoRequests = [];
    for (let index = 0; index < intoRequests.length; index++) intoRequests[index].resolve(__tbStreamResult(undefined, true));
  }
  let result;
  try {
    result = data.cancelAlgorithm(reason);
  } catch (error) {
    return Promise.reject(error);
  }
  return Promise.resolve(result).then(() => undefined);
};
const __tbReadableRead = (data, internal) => new Promise((resolve, reject) => {
  // https://streams.spec.whatwg.org/#readable-stream-default-reader-read
  const settle = (value, done) => {
    resolve(internal ? __tbStreamInternalResult(value, done) : __tbStreamResult(value, done));
  };
  data.disturbed = true;
  if (data.state === 'closed') {
    settle(undefined, true);
    return;
  }
  if (data.state === 'errored') {
    reject(data.storedError);
    return;
  }
  if (data.chunks.length > 0) {
    const entry = __tbArray.shift(data.chunks);
    data.queueTotalSize -= __tbArray.shift(data.sizes);
    if (data.queueTotalSize < 0) data.queueTotalSize = 0;
    if (data.closeRequested && data.chunks.length === 0) {
      __tbReadableClose(data);
      settle(entry, false);
      return;
    }
    settle(entry, false);
    __tbReadablePullIfNeeded(data);
    return;
  }
  __tbArray.push(__tbReaderOf(data).readRequests, { settle, reject });
  __tbReadablePullIfNeeded(data);
});
const __tbTransferChunk = (data, chunk, options) => {
  // https://streams.spec.whatwg.org/#readable-stream-default-controller-enqueue
  if (options === undefined) return chunk;
  const object = Object(options);
  const transfer = object.transfer;
  if (transfer === undefined) return chunk;
  const list = [];
  for (const item of transfer) __tbArray.push(list, item);
  if (list.length === 0) return chunk;
  if (data.type !== 'owning') throw new TypeError('A transfer list requires an owning stream');
  return structuredClone(chunk, { transfer: list });
};
const __tbReadableEnqueue = (data, chunk, options) => {
  // https://streams.spec.whatwg.org/#readable-stream-default-controller-enqueue
  if (!__tbReadableCanCloseOrEnqueue(data)) throw new TypeError('The stream is not in a state that permits enqueue');
  chunk = __tbTransferChunk(data, chunk, options);
  if (__tbReadableFulfillReadRequest(data, chunk, false)) {
    __tbReadablePullIfNeeded(data);
    return;
  }
  let size;
  try {
    size = data.type === 'bytes' ? __tbByteLength(chunk) : data.sizeAlgorithm(chunk);
  } catch (error) {
    __tbReadableError(data, error);
    throw error;
  }
  try {
    data.queueTotalSize += __tbEnqueueWithSize(data.chunks, data.sizes, chunk, size);
  } catch (error) {
    __tbReadableError(data, error);
    throw error;
  }
  const reader = __tbReaderOf(data);
  if (data.type === 'bytes' && reader !== null && reader.readIntoRequests.length > 0) {
    __tbReadableFillIntoRequest(data, __tbArray.shift(reader.readIntoRequests));
    return;
  }
  __tbReadablePullIfNeeded(data);
};
const __tbReadableControllerClose = data => {
  // https://streams.spec.whatwg.org/#readable-stream-default-controller-close
  if (!__tbReadableCanCloseOrEnqueue(data)) return;
  data.closeRequested = true;
  if (data.chunks.length === 0) __tbReadableClose(data);
};
const __tbReadableControllerError = (data, error) => {
  // https://streams.spec.whatwg.org/#readable-stream-default-controller-error
  if (data.state !== 'readable') return;
  __tbReadableResetQueue(data);
  __tbReadableError(data, error);
};
const __tbByteLength = value => {
  if (value === null || value === undefined) throw new TypeError('A byte stream chunk must be a BufferSource');
  if (__tbIsArrayBufferView(value)) return value.byteLength;
  if (value instanceof ArrayBuffer) return value.byteLength;
  throw new TypeError('A byte stream chunk must be a BufferSource');
};
const __tbReaderRelease = data => {
  // https://streams.spec.whatwg.org/#readable-stream-reader-generic-release
  const reader = __tbReaderOf(data);
  if (reader === null) return;
  const error = new TypeError('The reader was released');
  reader.stream = null;
  data.reader = null;
  if (data.state === 'readable') reader.rejectClosed(error);
  else reader.closedPromise = Promise.reject(error);
  reader.closedPromise.catch(() => {});
  const requests = reader.readRequests;
  reader.readRequests = [];
  for (let index = 0; index < requests.length; index++) requests[index].reject(error);
  const intoRequests = reader.readIntoRequests;
  reader.readIntoRequests = [];
  for (let index = 0; index < intoRequests.length; index++) intoRequests[index].reject(error);
  __tbByteRequestInvalidate(data);
};
const __tbReaderCancel = (data, reason) => {
  // https://streams.spec.whatwg.org/#readable-stream-reader-generic-cancel
  return __tbReadableCancel(data, reason);
};

const __tbIsAbortSignal = value => {
  // https://dom.spec.whatwg.org/#abortsignal — the brand is the abort state slot, not the prototype chain.
  return typeof value === 'object' && value !== null && host.slots('abort-state').has(value);
};
const __tbPipeStreams = (readable, readableData, writable, writableData, preventAbort, preventCancel, preventClose, signal) => {
  // https://streams.spec.whatwg.org/#readable-stream-pipe-to
  const reader = readable.getReader();
  const writer = writable.getWriter();
  let resolving = null;
  const finish = () => {
    try { reader.releaseLock(); } catch (error) {}
    try { writer.releaseLock(); } catch (error) {}
  };
  return new Promise((resolve, reject) => {
    resolving = { resolve, reject };
    let shuttingDown = false;
    let pendingWrites = [];
    let reading = false;
    let destroyed = false;
    const finalize = (fulfilled, error) => {
      if (resolving === null) return;
      shuttingDown = true;
      resolving = null;
      Promise.resolve().then(() => {
        finish();
        if (fulfilled) resolve();
        else reject(error);
      });
    };
    const shutdown = (action, error, fulfilled) => {
      if (shuttingDown || resolving === null) return;
      shuttingDown = true;
      const pending = pendingWrites;
      pendingWrites = [];
      const perform = () => {
        let result;
        try {
          result = action();
        } catch (newError) {
          finalize(false, newError);
          return;
        }
        Promise.resolve(result).then(() => finalize(fulfilled === true, error), newError => finalize(false, newError));
      };
      // https://streams.spec.whatwg.org/#rs-pipeTo-shutdown-with-action — wait for chunks that were already read.
      if (pending.length === 0) {
        perform();
        return;
      }
      __tbWaitAll(pending).then(perform);
    };
    const cancelSource = reason => preventCancel ? Promise.resolve() : reader.cancel(reason);
    const abortDestination = reason => preventAbort ? Promise.resolve() : writer.abort(reason);
    const closeDestination = () => {
      // https://streams.spec.whatwg.org/#writable-stream-default-writer-close-with-error-propagation
      if (__tbWritableCloseQueuedOrInFlight(writableData) || writableData.state === 'closed') return Promise.resolve();
      if (writableData.state === 'errored') return Promise.reject(writableData.storedError);
      return writer.close();
    };
    const abortActions = reason => {
      // https://streams.spec.whatwg.org/#readable-stream-pipe-to — the cancel action runs after the destination's abort algorithm, whose start promise is still pending.
      const actions = [];
      if (!preventAbort && writableData.state === 'writable') actions.push(writer.abort(reason));
      actions.push(Promise.resolve().then(() => {
        if (preventCancel || readableData.state !== 'readable') return undefined;
        return reader.cancel(reason);
      }));
      return __tbWaitActions(actions);
    };
    const waitForReady = () => {
      writer.ready.then(pump, error => shutdown(() => cancelSource(error), error));
    };
    const pump = () => {
      if (destroyed || shuttingDown || resolving === null || reading) return;
      if (writableData.state === 'errored') {
        shutdown(() => cancelSource(writableData.storedError), writableData.storedError);
        return;
      }
      if (__tbWritableCloseQueuedOrInFlight(writableData) || writableData.state === 'closed') {
        const destClosed = new TypeError('The destination is closing or closed and cannot be written to');
        shutdown(() => cancelSource(destClosed), destClosed);
        return;
      }
      if (__tbWritableDesiredSize(writableData) <= 0) {
        waitForReady();
        return;
      }
      reading = true;
      __tbReadableRead(readableData, true).then(step => {
        reading = false;
        if (shuttingDown || resolving === null) return;
        if (step.done) {
          shutdown(() => preventClose ? Promise.resolve() : closeDestination(), undefined, true);
          return;
        }
        let write;
        try {
          write = writer.write(step.value);
        } catch (error) {
          shutdown(() => cancelSource(error), error);
          return;
        }
        pendingWrites.push(Promise.resolve(write).then(() => {}, () => {}));
        Promise.resolve(write).then(pump, error => shutdown(() => cancelSource(error), error));
        pump();
      }, error => {
        reading = false;
        shutdown(() => abortDestination(error), error);
      });
    };
    const abort = () => {
      destroyed = true;
      const reason = signal.reason;
      shutdown(() => abortActions(reason), reason);
    };
    reader.closed.then(() => {
      if (reading) return;
      shutdown(() => preventClose ? Promise.resolve() : closeDestination(), undefined, true);
    }, error => shutdown(() => abortDestination(error), error));
    writer.closed.then(() => {
      const destClosed = new TypeError('The destination is closing or closed and cannot be written to');
      shutdown(() => cancelSource(destClosed), destClosed);
    }, error => shutdown(() => cancelSource(error), error));
    if (signal !== undefined && signal.aborted) {
      abort();
      return;
    }
    if (signal !== undefined) signal.addEventListener('abort', abort, { once: true });
    if (readableData.state === 'errored') {
      shutdown(() => abortDestination(readableData.storedError), readableData.storedError);
      return;
    }
    if (readableData.state === 'closed') {
      shutdown(() => preventClose ? Promise.resolve() : closeDestination(), undefined, true);
      return;
    }
    pump();
  });
};

class ReadableStreamBYOBRequest {
  constructor() {
    throw new TypeError('Illegal constructor');
  }
  get view() {
    const info = __tbBYOBRequestData.get(this);
    if (info === undefined) throw new TypeError('Illegal invocation');
    return info.view;
  }
  respond(bytesWritten) {
    // https://streams.spec.whatwg.org/#dom-readablestreambyobrequest-respond
    const info = __tbBYOBRequestData.get(this);
    if (info === undefined || info.stream === null) throw new TypeError('Illegal invocation');
    const view = info.view;
    if (view === null) throw new TypeError('The BYOB request is no longer active');
    if (view.buffer.detached) throw new TypeError('The BYOB request buffer has been detached');
    const data = info.stream;
    const written = __tbIDLUnsignedLongLong(bytesWritten);
    if (data.state === 'closed') {
      if (written !== 0) throw new TypeError('The stream is already closed');
      __tbByteRequestResolve(data, view.subarray(0, 0), true);
      return;
    }
    if (written === 0) throw new TypeError('bytesWritten must be greater than zero');
    if (written > view.byteLength) throw new RangeError('bytesWritten exceeds the size of the view');
    __tbByteRequestResolve(data, new __tbUint8Array(view.buffer, view.byteOffset, written));
  }
  respondWithNewView(view) {
    // https://streams.spec.whatwg.org/#dom-readablestreambyobrequest-respondwithnewview
    const info = __tbBYOBRequestData.get(this);
    if (info === undefined || info.stream === null) throw new TypeError('Illegal invocation');
    if (!__tbIsArrayBufferView(view)) throw new TypeError('respondWithNewView needs an ArrayBufferView');
    // https://streams.spec.whatwg.org/#readable-byte-stream-controller-respond-with-new-view — the view's buffer must still exist.
    if (view.buffer.detached) throw new TypeError('The view buffer has been detached');
    const data = info.stream;
    const bytes = view instanceof Uint8Array
      ? view
      : new __tbUint8Array(view.buffer, view.byteOffset, view.byteLength);
    if (data.state !== 'closed' && bytes.byteLength === 0) throw new TypeError('The view must not be empty');
    __tbByteRequestResolve(data, bytes);
  }
}

class ReadableStreamDefaultController {
  constructor() {
    throw new TypeError('Illegal constructor');
  }
  get desiredSize() {
    // https://streams.spec.whatwg.org/#dom-readablestreamdefaultcontroller-desiredsize
    return __tbReadableDesiredSize(__tbReadableControllerStream(this));
  }
  close() {
    // https://streams.spec.whatwg.org/#dom-readablestreamdefaultcontroller-close
    const data = __tbReadableControllerStream(this);
    if (!__tbReadableCanCloseOrEnqueue(data)) throw new TypeError('The stream is not in a state that permits close');
    __tbReadableControllerClose(data);
  }
  enqueue(chunk) {
    // https://streams.spec.whatwg.org/#dom-readablestreamdefaultcontroller-enqueue
    __tbReadableEnqueue(__tbReadableControllerStream(this), chunk);
  }
  error(error) {
    // https://streams.spec.whatwg.org/#dom-readablestreamdefaultcontroller-error
    __tbReadableControllerError(__tbReadableControllerStream(this), error);
  }
}

class ReadableByteStreamController {
  constructor() {
    throw new TypeError('Illegal constructor');
  }
  get byobRequest() {
    // https://streams.spec.whatwg.org/#dom-readablestreambytestreamcontroller-byobrequest
    return __tbByteControllerStream(this).byobRequest;
  }
  get desiredSize() {
    return __tbReadableDesiredSize(__tbByteControllerStream(this));
  }
  close() {
    // https://streams.spec.whatwg.org/#dom-readablestreamdefaultcontroller-close
    const data = __tbByteControllerStream(this);
    if (!__tbReadableCanCloseOrEnqueue(data)) throw new TypeError('The stream is not in a state that permits close');
    __tbReadableControllerClose(data);
  }
  enqueue(chunk) {
    // https://streams.spec.whatwg.org/#rbs-controller-enqueue
    const data = __tbByteControllerStream(this);
    if (!__tbIsArrayBufferView(chunk)) {
      throw new TypeError('A byte stream chunk must be an ArrayBufferView');
    }
    if (chunk.byteLength === 0) throw new TypeError('The chunk must not be empty');
    if (chunk.buffer.byteLength === 0) throw new TypeError('The chunk must not have an empty backing buffer');
    if (data.closeRequested) throw new TypeError('The stream is already closing');
    if (data.state !== 'readable') throw new TypeError('The stream is not readable');
    const request = data.byobRequest;
    if (request !== null) {
      const info = __tbBYOBRequestData.get(request);
      // https://streams.spec.whatwg.org/#readable-byte-stream-controller-enqueue — a pending read cannot be filled once its buffer is detached.
      if (info !== undefined && info.view !== null && info.view.buffer.detached) {
        throw new TypeError('A pending read has a detached buffer');
      }
    }
    // https://streams.spec.whatwg.org/#readable-byte-stream-controller-enqueue — the queue owns the chunk's bytes.
    if (typeof chunk.buffer.transfer !== 'function') throw new TypeError('A byte stream chunk must not be shared');
    const byteOffset = chunk.byteOffset;
    const byteLength = chunk.byteLength;
    const transferred = chunk.buffer.transfer();
    __tbReadableEnqueue(data, new __tbUint8Array(transferred, byteOffset, byteLength));
  }
  error(error) {
    __tbReadableControllerError(__tbByteControllerStream(this), error);
  }
}

const __tbByteRequestInvalidate = data => {
  // https://streams.spec.whatwg.org/#readable-byte-stream-controller-invalidate-byob-request
  const request = data.byobRequest;
  if (request === null) return;
  data.byobRequest = null;
  const info = __tbBYOBRequestData.get(request);
  if (info !== undefined) {
    info.stream = null;
    info.view = null;
  }
};
const __tbByteRequestCreate = (data, view) => {
  // https://streams.spec.whatwg.org/#readable-byte-stream-controller-get-byob-request
  const request = __tbObjectCreate(ReadableStreamBYOBRequest.prototype);
  __tbBYOBRequestData.set(request, { stream: data, view });
  data.byobRequest = request;
  return request;
};
const __tbByteRequestRefresh = data => {
  if (data.state !== 'readable') return;
  if (data.byobRequest !== null) return;
  const reader = __tbReaderOf(data);
  if (reader === null || reader.readIntoRequests.length === 0) return;
  if (data.chunks.length > 0) return;
  __tbByteRequestCreate(data, reader.readIntoRequests[0].view);
  __tbReadablePullIfNeeded(data);
};
const __tbByteRequestRespondClosed = data => {
  // https://streams.spec.whatwg.org/#readable-byte-stream-controller-respond — a closing branch hands its pending view back.
  const request = data.byobRequest;
  if (request === null) return;
  const info = __tbBYOBRequestData.get(request);
  __tbByteRequestResolve(data, info.view.subarray(0, 0), true);
};
const __tbCloneAsUint8Array = value => {
  // https://streams.spec.whatwg.org/#abstract-opdef-cloneasuint8array
  const bytes = value instanceof __tbUint8Array ? value : new __tbUint8Array(value.buffer, value.byteOffset, value.byteLength);
  const copy = new __tbUint8Array(bytes.byteLength);
  copy.set(bytes);
  return copy;
};
const __tbByteRequestResolve = (data, chunk, done) => {
  __tbByteRequestInvalidate(data);
  const reader = __tbReaderOf(data);
  if (reader !== null && reader.readIntoRequests.length > 0) {
    const request = __tbArray.shift(reader.readIntoRequests);
    request.resolve(__tbStreamResult(chunk, done === true));
    if (data.closeRequested && data.chunks.length === 0 && reader.readIntoRequests.length === 0) {
      __tbReadableClose(data);
      return;
    }
    __tbByteRequestRefresh(data);
    return;
  }
  __tbReadableEnqueue(data, chunk);
};

const __tbSetUpReader = (reader, kind, stream) => {
  // https://streams.spec.whatwg.org/#set-up-readable-stream-default-reader
  // https://streams.spec.whatwg.org/#set-up-readable-stream-byob-reader
  const data = __tbReadableBrand(stream);
  if (data.reader !== null) throw new TypeError('The stream is locked to a reader');
  if (kind === 'byob' && data.type !== 'bytes') throw new TypeError('A BYOB reader requires a byte stream');
  let resolveClosed;
  let rejectClosed;
  const closedPromise = new Promise((resolve, reject) => {
    resolveClosed = resolve;
    rejectClosed = reject;
  });
  closedPromise.catch(() => {});
  if (data.state === 'errored') rejectClosed(data.storedError);
  else if (data.state === 'closed') resolveClosed();
  __tbReadableReaderData.set(reader, {
    stream: data, kind, closedPromise, resolveClosed, rejectClosed,
    readRequests: [], readIntoRequests: [],
  });
  data.reader = reader;
};

const __tbReadableBYOBRead = (data, view) => new Promise((resolve, reject) => {
  // https://streams.spec.whatwg.org/#readable-stream-byob-reader-read
  if (!__tbIsArrayBufferView(view) || !(view instanceof Uint8Array)) {
    reject(new TypeError('BYOB read needs a Uint8Array view'));
    return;
  }
  if (view.byteLength === 0) {
    reject(new TypeError('The view must not be empty'));
    return;
  }
  data.disturbed = true;
  if (data.state === 'errored') {
    reject(data.storedError);
    return;
  }
  if (data.state === 'closed') {
    resolve(__tbStreamResult(view.subarray(0, 0), true));
    return;
  }
  const reader = __tbReaderOf(data);
  const request = { view, resolve, reject };
  if (data.chunks.length > 0) {
    __tbReadableFillIntoRequest(data, request);
    return;
  }
  __tbArray.push(reader.readIntoRequests, request);
  __tbByteRequestRefresh(data);
});

class ReadableStreamDefaultReader {
  constructor(stream) {
    // https://streams.spec.whatwg.org/#dom-readablestreamdefaultreader
    __tbSetUpReader(this, 'default', stream);
  }
  get closed() {
    // https://streams.spec.whatwg.org/#readablestreamgenericreader-closed
    const reader = __tbReadableReaderData.get(this);
    if (reader === undefined) return Promise.reject(new TypeError('Illegal invocation'));
    return reader.closedPromise;
  }
  cancel(reason) {
    // https://streams.spec.whatwg.org/#readablestreamgenericreader-cancel
    const reader = __tbReadableReaderData.get(this);
    if (reader === undefined || reader.stream === null) return Promise.reject(new TypeError('The reader has no stream'));
    return __tbReaderCancel(reader.stream, reason);
  }
  read() {
    // https://streams.spec.whatwg.org/#dom-readablestreamdefaultreader-read
    const reader = __tbReadableReaderData.get(this);
    if (reader === undefined || reader.stream === null) return Promise.reject(new TypeError('The reader has no stream'));
    return __tbReadableRead(reader.stream);
  }
  releaseLock() {
    // https://streams.spec.whatwg.org/#dom-readablestreamdefaultreader-releaselock
    const reader = __tbReadableReaderData.get(this);
    if (reader === undefined) throw new TypeError('Illegal invocation');
    if (reader.stream === null) return;
    __tbReaderRelease(reader.stream);
  }
}

class ReadableStreamBYOBReader {
  constructor(stream) {
    // https://streams.spec.whatwg.org/#dom-readablestreambyobreader
    __tbSetUpReader(this, 'byob', stream);
  }
  get closed() {
    const reader = __tbReadableReaderData.get(this);
    if (reader === undefined) return Promise.reject(new TypeError('Illegal invocation'));
    return reader.closedPromise;
  }
  cancel(reason) {
    const reader = __tbReadableReaderData.get(this);
    if (reader === undefined || reader.stream === null) return Promise.reject(new TypeError('The reader has no stream'));
    return __tbReaderCancel(reader.stream, reason);
  }
  read(view) {
    // https://streams.spec.whatwg.org/#dom-readablestreambyobreader-read
    const reader = __tbReadableReaderData.get(this);
    if (reader === undefined || reader.stream === null) return Promise.reject(new TypeError('The reader has no stream'));
    return __tbReadableBYOBRead(reader.stream, view);
  }
  releaseLock() {
    const reader = __tbReadableReaderData.get(this);
    if (reader === undefined) throw new TypeError('Illegal invocation');
    if (reader.stream === null) return;
    __tbReaderRelease(reader.stream);
  }
}

class ReadableStream {
  constructor(source, strategy) {
    // https://streams.spec.whatwg.org/#readable-stream-initialize
    // https://streams.spec.whatwg.org/#readable-stream-constructor
    if (source === null) throw new TypeError('The source argument must be an object');
    const sourceObject = source === undefined ? {} : Object(source);
    let type = 'default';
    const declaredType = sourceObject.type;
    if (declaredType !== undefined) {
      const name = __tbIDLString(declaredType);
      if (name === 'bytes') type = 'bytes';
      else if (name === 'owning') type = 'owning';
      else throw new TypeError('The source type must be "bytes" or "owning"');
    }
    let highWaterMark;
    let sizeAlgorithm = () => 1;
    if (type === 'bytes') {
      highWaterMark = __tbExtractHighWaterMark(strategy, 0);
      if (strategy !== undefined && Object(strategy).size !== undefined) throw new RangeError('A byte stream cannot have a size function');
    } else {
      sizeAlgorithm = __tbExtractSizeAlgorithm(strategy);
      highWaterMark = __tbExtractHighWaterMark(strategy, 1);
    }
    const data = {
      state: 'readable', storedError: undefined, disturbed: false, reader: null,
      chunks: [], sizes: [], queueTotalSize: 0, highWaterMark, sizeAlgorithm, type,
      started: false, closeRequested: false, pulling: false, pullAgain: false,
      source: sourceObject, controller: null, byobRequest: null,
    };
    __tbReadableData.set(this, data);
    data.controller = type === 'bytes'
      ? __tbObjectCreate(ReadableByteStreamController.prototype)
      : __tbObjectCreate(ReadableStreamDefaultController.prototype);
    if (type === 'bytes') __tbByteControllerData.set(data.controller, { stream: data });
    else __tbReadableControllerData.set(data.controller, { stream: data });
    const pull = __tbCallback(sourceObject, 'pull');
    const cancel = __tbCallback(sourceObject, 'cancel');
    data.pullAlgorithm = pull === null ? () => undefined : () => __tbApply(pull, sourceObject, [data.controller]);
    data.cancelAlgorithm = cancel === null ? () => undefined : reason => __tbApply(cancel, sourceObject, [reason]);
    const start = __tbCallback(sourceObject, 'start');
    let startResult;
    if (start !== null) startResult = __tbApply(start, sourceObject, [data.controller]);
    __tbPromiseResolve(startResult).then(() => {
      data.started = true;
      __tbReadablePullIfNeeded(data);
    }, error => {
      data.started = true;
      __tbReadableControllerError(data, error);
    });
  }
  get locked() { return __tbReadableBrand(this).reader !== null; }
  static from(asyncIterable) {
    // https://streams.spec.whatwg.org/#readable-stream-from-iterable
    if (asyncIterable === null || (typeof asyncIterable !== 'object' && typeof asyncIterable !== 'function')) {
      throw new TypeError('ReadableStream.from needs an iterable object');
    }
    const asyncMethod = asyncIterable[Symbol.asyncIterator];
    let iterator;
    let sync = false;
    if (asyncMethod !== undefined && asyncMethod !== null) {
      if (typeof asyncMethod !== 'function') throw new TypeError('The @@asyncIterator method must be callable');
      iterator = __tbApply(asyncMethod, asyncIterable, []);
    } else {
      const syncMethod = asyncIterable[Symbol.iterator];
      if (typeof syncMethod !== 'function') throw new TypeError('The value is not iterable');
      iterator = __tbApply(syncMethod, asyncIterable, []);
      sync = true;
    }
    if (iterator === null || (typeof iterator !== 'object' && typeof iterator !== 'function')) {
      throw new TypeError('The iterator method must return an object');
    }
    if (typeof iterator.next !== 'function') throw new TypeError('The iterator must have a next method');
    const stream = new __tbReadableStream({
      pull(controller) {
        return Promise.resolve(__tbApply(iterator.next, iterator, [])).then(result => {
          if (result === null || (typeof result !== 'object' && typeof result !== 'function')) {
            throw new TypeError('The iterator result must be an object');
          }
          if (result.done) {
            controller.close();
            return;
          }
          if (!sync) {
            controller.enqueue(result.value);
            return;
          }
          return Promise.resolve(result.value).then(value => controller.enqueue(value));
        });
      },
      cancel(reason) {
        const returnMethod = iterator.return;
        if (returnMethod === undefined || returnMethod === null) return undefined;
        if (typeof returnMethod !== 'function') throw new TypeError('The iterator return method must be callable');
        return Promise.resolve(__tbApply(returnMethod, iterator, [reason])).then(result => {
          if (result === null || (typeof result !== 'object' && typeof result !== 'function')) {
            throw new TypeError('The iterator result must be an object');
          }
        });
      },
    }, { highWaterMark: 0 });
    return stream;
  }
  getReader(options) {
    // https://streams.spec.whatwg.org/#dom-readablestream-getreader
    const data = __tbReadableBrand(this);
    if (data.reader !== null) throw new TypeError('The stream is locked to a reader');
    if (options === undefined || options === null) return new ReadableStreamDefaultReader(this);
    const object = __tbStreamDictionary(options);
    const mode = object.mode;
    if (mode === undefined) return new ReadableStreamDefaultReader(this);
    const name = __tbIDLString(mode);
    if (name !== 'byob') throw new TypeError('Invalid reader mode');
    return new ReadableStreamBYOBReader(this);
  }
  cancel(reason) {
    let data;
    try {
      data = __tbReadableBrand(this);
    } catch (error) {
      return Promise.reject(error);
    }
    if (data.reader !== null) return Promise.reject(new TypeError('The stream is locked to a reader'));
    return __tbReadableCancel(data, reason);
  }
  pipeTo(destination, options) {
    // https://streams.spec.whatwg.org/#readable-stream-pipe-to
    let data;
    try {
      data = __tbReadableBrand(this);
    } catch (error) {
      return Promise.reject(error);
    }
    if (data.reader !== null) return Promise.reject(new TypeError('The stream is locked to a reader'));
    let destinationData;
    try {
      destinationData = __tbWritableBrand(destination);
    } catch (error) {
      return Promise.reject(error);
    }
    // https://streams.spec.whatwg.org/#readable-stream-pipe-to — browsers read the options in this order.
    let preventClose, preventAbort, preventCancel, signal;
    try {
      const object = options === undefined ? {} : Object(options);
      preventAbort = Boolean(object.preventAbort);
      preventCancel = Boolean(object.preventCancel);
      preventClose = Boolean(object.preventClose);
      signal = object.signal;
    } catch (error) {
      return Promise.reject(error);
    }
    if (signal !== undefined && !__tbIsAbortSignal(signal)) {
      return Promise.reject(new TypeError('The signal option must be an AbortSignal'));
    }
    if (destinationData.writer !== null) return Promise.reject(new TypeError('The destination is locked to a writer'));
    try {
      return __tbPipeStreams(this, data, destination, destinationData, preventAbort, preventCancel, preventClose, signal);
    } catch (error) {
      return Promise.reject(error);
    }
  }
  pipeThrough(transform, options) {
    // https://streams.spec.whatwg.org/#readable-stream-pipe-through
    const data = __tbReadableBrand(this);
    if (data.reader !== null) throw new TypeError('The stream is locked to a reader');
    if (transform === null) throw new TypeError('The transform argument must be an object');
    const pair = transform === undefined ? {} : Object(transform);
    const readable = pair.readable;
    if (__tbReadableData.get(readable) === undefined) throw new TypeError('The readable property must be a ReadableStream');
    const writable = pair.writable;
    let destinationData;
    try {
      destinationData = __tbWritableBrand(writable);
    } catch (error) {
      throw new TypeError('The writable property must be a WritableStream');
    }
    if (destinationData.writer !== null) throw new TypeError('The destination is locked to a writer');
    // https://streams.spec.whatwg.org/#readable-stream-pipe-to — browsers read the options in this order.
    const object = options === undefined ? {} : Object(options);
    const preventAbort = Boolean(object.preventAbort);
    const preventCancel = Boolean(object.preventCancel);
    const preventClose = Boolean(object.preventClose);
    const signal = object.signal;
    if (signal !== undefined && !__tbIsAbortSignal(signal)) throw new TypeError('The signal option must be an AbortSignal');
    const promise = __tbPipeStreams(this, data, writable, destinationData, preventAbort, preventCancel, preventClose, signal);
    promise.catch(() => {});
    return readable;
  }
  tee() {
    // https://streams.spec.whatwg.org/#readable-stream-tee
    const data = __tbReadableBrand(this);
    if (data.reader !== null) throw new TypeError('The stream is locked to a reader');
    if (data.type === 'bytes') return __tbReadableByteTee(this, data);
    // https://streams.spec.whatwg.org/#readable-stream-default-tee
    const reader = this.getReader();
    let reading = false;
    let readAgain = false;
    let canceled1 = false;
    let canceled2 = false;
    let reason1;
    let reason2;
    let branchData1 = null;
    let branchData2 = null;
    let resolveCancel = () => {};
    let rejectCancel = () => {};
    const cancelPromise = new Promise((resolve, reject) => {
      resolveCancel = resolve;
      rejectCancel = reject;
    });
    cancelPromise.catch(() => {});
    const pullAlgorithm = () => {
      if (reading) {
        readAgain = true;
        return Promise.resolve();
      }
      reading = true;
      __tbReadableRead(data, true).then(step => {
        Promise.resolve().then(() => {
          readAgain = false;
          if (step.done) {
            reading = false;
            if (!canceled1) __tbReadableControllerClose(branchData1);
            if (!canceled2) __tbReadableControllerClose(branchData2);
            if (!canceled1 || !canceled2) resolveCancel();
            return;
          }
          if (!canceled1 && __tbReadableCanCloseOrEnqueue(branchData1)) __tbReadableEnqueue(branchData1, step.value, undefined);
          if (!canceled2 && __tbReadableCanCloseOrEnqueue(branchData2)) {
            let chunk = step.value;
            if (data.type === 'bytes' || data.type === 'owning') {
              // https://streams.spec.whatwg.org/#readable-stream-tee — clone the chunk for the second branch.
              try {
                chunk = structuredClone(step.value);
              } catch (error) {
                __tbReadableControllerError(branchData1, error);
                __tbReadableControllerError(branchData2, error);
                __tbReadableCancel(data, error).then(resolveCancel, rejectCancel);
                return;
              }
            }
            __tbReadableEnqueue(branchData2, chunk, undefined);
          }
          reading = false;
          if (readAgain) pullAlgorithm();
        });
      }, () => {
        reading = false;
      });
      return Promise.resolve();
    };
    const cancelAlgorithm = (index, reason) => {
      if (index === 0) {
        canceled1 = true;
        reason1 = reason;
      } else {
        canceled2 = true;
        reason2 = reason;
      }
      if (canceled1 && canceled2) {
        const compositeReason = [reason1, reason2];
        __tbReadableCancel(data, compositeReason).then(resolveCancel, rejectCancel);
      }
      return cancelPromise;
    };
    const branch = index => {
      let branchData;
      const stream = new __tbReadableStream({
        start(controller) {
          branchData = __tbReadableControllerStream(controller);
        },
        pull() { return pullAlgorithm(); },
        cancel(reason) { return cancelAlgorithm(index, reason); },
      });
      if (index === 0) branchData1 = branchData;
      else branchData2 = branchData;
      return stream;
    };
    const branch1 = branch(0);
    const branch2 = branch(1);
    reader.closed.then(undefined, reason => {
      Promise.resolve().then(() => {
        Promise.resolve().then(() => {
          __tbReadableControllerError(branchData1, reason);
          __tbReadableControllerError(branchData2, reason);
          if (!canceled1 || !canceled2) resolveCancel();
        });
      });
    });
    return [branch1, branch2];
  }
  values(options) {
    // https://streams.spec.whatwg.org/#rs-asynciterator
    const object = __tbStreamDictionary(options);
    const preventCancel = Boolean(object.preventCancel);
    const reader = this.getReader();
    const iterator = __tbObjectCreate(__tbReadableAsyncIteratorPrototype);
    __tbReadableAsyncIteratorData.set(iterator, { reader, preventCancel, done: false, busy: false, waiting: [] });
    return iterator;
  }
  [Symbol.asyncIterator](options) {
    // https://streams.spec.whatwg.org/#rs-asynciterator
    return this.values(options);
  }
}
__tbInstallStreamGlobal('ReadableStream', ReadableStream);
__tbInstallStreamGlobal('ReadableStreamDefaultReader', ReadableStreamDefaultReader);
__tbInstallStreamGlobal('ReadableStreamBYOBReader', ReadableStreamBYOBReader);
__tbInstallStreamGlobal('ReadableStreamDefaultController', ReadableStreamDefaultController);
__tbInstallStreamGlobal('ReadableByteStreamController', ReadableByteStreamController);
__tbInstallStreamGlobal('ReadableStreamBYOBRequest', ReadableStreamBYOBRequest);

const __tbReadableAsyncIteratorPrototype = __tbObjectCreate(
  // https://tc39.es/ecma262/#sec-asynciteratorprototype
  Object.getPrototypeOf(Object.getPrototypeOf((async function* () {}).prototype)),
);
const __tbAsyncIteratorInfo = value => {
  const info = __tbReadableAsyncIteratorData.get(value);
  if (info === undefined) throw new TypeError('Illegal invocation');
  return info;
};
const __tbAsyncIteratorDrain = info => {
  if (info.busy || info.waiting.length === 0) return;
  const entry = __tbArray.shift(info.waiting);
  info.busy = true;
  Promise.resolve().then(entry.operation).then(value => {
    info.busy = false;
    entry.resolve(value);
    __tbAsyncIteratorDrain(info);
  }, error => {
    info.busy = false;
    entry.reject(error);
    __tbAsyncIteratorDrain(info);
  });
};
const __tbAsyncIteratorRun = (info, operation) => {
  if (info.busy) {
    return new Promise((resolve, reject) => {
      __tbArray.push(info.waiting, { operation, resolve, reject });
    });
  }
  info.busy = true;
  return Promise.resolve(operation()).then(value => {
    info.busy = false;
    Promise.resolve().then(() => __tbAsyncIteratorDrain(info));
    return value;
  }, error => {
    info.busy = false;
    Promise.resolve().then(() => __tbAsyncIteratorDrain(info));
    throw error;
  });
};
const __tbAsyncIteratorNext = value => {
  const info = __tbAsyncIteratorInfo(value);
  return __tbAsyncIteratorRun(info, () => {
    if (info.done) return __tbStreamResult(undefined, true);
    return Promise.resolve(info.reader.read()).then(result => {
      if (result.done) {
        info.done = true;
        info.reader.releaseLock();
      }
      return result;
    }, error => {
      info.done = true;
      info.reader.releaseLock();
      throw error;
    });
  });
};
const __tbAsyncIteratorReturn = (value, arg) => {
  const info = __tbAsyncIteratorInfo(value);
  return __tbAsyncIteratorRun(info, () => {
    const result = __tbStreamResult(arg, true);
    if (info.done) return result;
    info.done = true;
    const reader = info.reader;
    if (info.preventCancel) {
      reader.releaseLock();
      return result;
    }
    const cancelResult = reader.cancel(arg);
    reader.releaseLock();
    return Promise.resolve(cancelResult).then(() => result);
  });
};
const __tbAsyncIteratorNextMethod = function () { return __tbAsyncIteratorNext(this); };
const __tbAsyncIteratorReturnMethod = function (value) { return __tbAsyncIteratorReturn(this, value); };
__tbDefineProperty(__tbAsyncIteratorNextMethod, 'name', { __proto__: null, value: 'next', configurable: true });
__tbDefineProperty(__tbAsyncIteratorReturnMethod, 'name', { __proto__: null, value: 'return', configurable: true });
__tbDefineProperty(__tbReadableAsyncIteratorPrototype, 'next', {
  __proto__: null, value: __tbAsyncIteratorNextMethod, writable: true, enumerable: true, configurable: true,
});
__tbDefineProperty(__tbReadableAsyncIteratorPrototype, 'return', {
  __proto__: null, value: __tbAsyncIteratorReturnMethod, writable: true, enumerable: true, configurable: true,
});
Object.defineProperty(ReadableStream.prototype, Symbol.toStringTag, { value: 'ReadableStream', writable: false, enumerable: false, configurable: true });
Object.defineProperty(ReadableStreamDefaultReader.prototype, Symbol.toStringTag, { value: 'ReadableStreamDefaultReader', writable: false, enumerable: false, configurable: true });
Object.defineProperty(ReadableStreamBYOBReader.prototype, Symbol.toStringTag, { value: 'ReadableStreamBYOBReader', writable: false, enumerable: false, configurable: true });
Object.defineProperty(ReadableStreamDefaultController.prototype, Symbol.toStringTag, { value: 'ReadableStreamDefaultController', writable: false, enumerable: false, configurable: true });
Object.defineProperty(ReadableByteStreamController.prototype, Symbol.toStringTag, { value: 'ReadableByteStreamController', writable: false, enumerable: false, configurable: true });
Object.defineProperty(ReadableStreamBYOBRequest.prototype, Symbol.toStringTag, { value: 'ReadableStreamBYOBRequest', writable: false, enumerable: false, configurable: true });
__tbSetFunctionLength(ReadableStream, 0);
{
  const descriptor = __tbGetOwnPropertyDescriptor(ReadableStream, 'from');
  descriptor.enumerable = true;
  __tbDefineProperty(ReadableStream, 'from', descriptor);
}
__tbSetFunctionLength(ReadableStream.prototype.cancel, 0);
__tbSetFunctionLength(ReadableStream.prototype.getReader, 0);
__tbSetFunctionLength(ReadableStream.prototype.pipeThrough, 1);
__tbSetFunctionLength(ReadableStream.prototype.pipeTo, 1);
__tbSetFunctionLength(ReadableStreamDefaultReader.prototype.cancel, 0);
__tbSetFunctionLength(ReadableStreamBYOBReader.prototype.cancel, 0);
__tbSetFunctionLength(ReadableStreamDefaultController.prototype.enqueue, 0);
__tbSetFunctionLength(ReadableStreamDefaultController.prototype.error, 0);
__tbSetFunctionLength(ReadableByteStreamController.prototype.error, 0);
const __tbReadableStream = ReadableStream;
const __tbReadableByteTee = (stream, data) => {
  // https://streams.spec.whatwg.org/#abstract-opdef-readablebytestreamtee
  let reader = stream.getReader();
  let reading = false;
  let readAgainForBranch1 = false;
  let readAgainForBranch2 = false;
  let canceled1 = false;
  let canceled2 = false;
  let reason1;
  let reason2;
  let branchData1 = null;
  let branchData2 = null;
  let resolveCancel = () => {};
  let rejectCancel = () => {};
  const cancelPromise = new Promise((resolve, reject) => {
    resolveCancel = resolve;
    rejectCancel = reject;
  });
  cancelPromise.catch(() => {});
  const forwardReaderError = thisReader => {
    thisReader.closed.then(undefined, reason => {
      // https://streams.spec.whatwg.org/#abstract-opdef-readablebytestreamtee — only the current reader reports errors.
      if (reader !== thisReader) return;
      __tbReadableControllerError(branchData1, reason);
      __tbReadableControllerError(branchData2, reason);
      if (!canceled1 || !canceled2) resolveCancel();
    });
  };
  const failClone = error => {
    __tbReadableControllerError(branchData1, error);
    __tbReadableControllerError(branchData2, error);
    __tbReadableCancel(data, error).then(resolveCancel, rejectCancel);
  };
  const pullAgain = () => {
    // https://streams.spec.whatwg.org/#abstract-opdef-readablebytestreamtee — serve the read that arrived while this pull was in flight.
    reading = false;
    if (readAgainForBranch1) pull1Algorithm();
    else if (readAgainForBranch2) pull2Algorithm();
  };
  const pullWithDefaultReader = () => {
    // https://streams.spec.whatwg.org/#abstract-opdef-readablebytestreamtee
    if (__tbReadableReaderData.get(reader).kind === 'byob') {
      reader.releaseLock();
      reader = stream.getReader();
      forwardReaderError(reader);
    }
    __tbReadableRead(data, true).then(step => {
      Promise.resolve().then(() => {
        readAgainForBranch1 = false;
        readAgainForBranch2 = false;
        if (step.done) {
          reading = false;
          if (!canceled1) {
            __tbReadableControllerClose(branchData1);
            __tbByteRequestRespondClosed(branchData1);
          }
          if (!canceled2) {
            __tbReadableControllerClose(branchData2);
            __tbByteRequestRespondClosed(branchData2);
          }
          if (!canceled1 || !canceled2) resolveCancel();
          return;
        }
        const chunk1 = step.value;
        let chunk2 = step.value;
        if (!canceled1 && !canceled2) {
          try {
            chunk2 = __tbCloneAsUint8Array(step.value);
          } catch (error) {
            failClone(error);
            return;
          }
        }
        if (!canceled1) __tbReadableEnqueue(branchData1, chunk1);
        if (!canceled2) __tbReadableEnqueue(branchData2, chunk2);
        pullAgain();
      });
    }, () => {
      reading = false;
    });
  };
  const pullWithBYOBReader = (view, forBranch2) => {
    // https://streams.spec.whatwg.org/#abstract-opdef-readablebytestreamtee
    if (__tbReadableReaderData.get(reader).kind === 'default') {
      reader.releaseLock();
      reader = stream.getReader({ mode: 'byob' });
      forwardReaderError(reader);
    }
    const byobBranch = forBranch2 ? branchData2 : branchData1;
    const otherBranch = forBranch2 ? branchData1 : branchData2;
    __tbReadableBYOBRead(data, view).then(step => {
      Promise.resolve().then(() => {
        readAgainForBranch1 = false;
        readAgainForBranch2 = false;
        const byobCanceled = forBranch2 ? canceled2 : canceled1;
        const otherCanceled = forBranch2 ? canceled1 : canceled2;
        if (step.done) {
          reading = false;
          if (!byobCanceled) {
            __tbReadableControllerClose(byobBranch);
            __tbByteRequestRespondClosed(byobBranch);
          }
          if (!otherCanceled) {
            __tbReadableControllerClose(otherBranch);
            __tbByteRequestRespondClosed(otherBranch);
          }
          if (!byobCanceled || !otherCanceled) resolveCancel();
          return;
        }
        let clonedChunk;
        if (!otherCanceled) {
          try {
            clonedChunk = __tbCloneAsUint8Array(step.value);
          } catch (error) {
            failClone(error);
            return;
          }
        }
        if (!byobCanceled) __tbByteRequestResolve(byobBranch, step.value);
        if (!otherCanceled) __tbReadableEnqueue(otherBranch, clonedChunk);
        pullAgain();
      });
    }, () => {
      reading = false;
    });
  };
  const pullAlgorithm = forBranch2 => {
    // https://streams.spec.whatwg.org/#abstract-opdef-readablebytestreamtee
    if (reading) {
      if (forBranch2) readAgainForBranch2 = true;
      else readAgainForBranch1 = true;
      return Promise.resolve();
    }
    reading = true;
    const request = (forBranch2 ? branchData2 : branchData1).byobRequest;
    const view = request === null ? null : __tbBYOBRequestData.get(request).view;
    if (view === null) pullWithDefaultReader();
    else pullWithBYOBReader(view, forBranch2);
    return Promise.resolve();
  };
  const pull1Algorithm = () => pullAlgorithm(false);
  const pull2Algorithm = () => pullAlgorithm(true);
  const cancelAlgorithm = (forBranch2, reason) => {
    // https://streams.spec.whatwg.org/#abstract-opdef-readablebytestreamtee
    if (forBranch2) {
      canceled2 = true;
      reason2 = reason;
    } else {
      canceled1 = true;
      reason1 = reason;
    }
    if (canceled1 && canceled2) {
      __tbReadableCancel(data, [reason1, reason2]).then(resolveCancel, rejectCancel);
    }
    return cancelPromise;
  };
  const branch = forBranch2 => new __tbReadableStream({
    type: 'bytes',
    pull() { return pullAlgorithm(forBranch2); },
    cancel(reason) { return cancelAlgorithm(forBranch2, reason); },
  });
  const branch1 = branch(false);
  const branch2 = branch(true);
  branchData1 = __tbReadableBrand(branch1);
  branchData2 = __tbReadableBrand(branch2);
  forwardReaderError(reader);
  return [branch1, branch2];
};
const __tbReadableFillIntoRequest = (data, request) => {
  __tbByteRequestInvalidate(data);
  const chunk = __tbArray.shift(data.chunks);
  const size = __tbArray.shift(data.sizes);
  data.queueTotalSize -= size;
  if (data.queueTotalSize < 0) data.queueTotalSize = 0;
  const bytes = chunk instanceof Uint8Array
    ? chunk
    : ArrayBuffer.isView(chunk)
      ? new Uint8Array(chunk.buffer, chunk.byteOffset, chunk.byteLength)
      : chunk instanceof ArrayBuffer
        ? new Uint8Array(chunk)
        : null;
  if (bytes === null) {
    const error = new TypeError('A body stream chunk must be a BufferSource');
    __tbReadableControllerError(data, error);
    request.reject(error);
    return;
  }
  const length = Math.min(bytes.length, request.view.byteLength);
  request.view.set(bytes.subarray(0, length));
  if (length < bytes.length) {
    __tbArray.splice(data.chunks, 0, 0, bytes.subarray(length));
    __tbArray.splice(data.sizes, 0, 0, size - length);
    data.queueTotalSize += size - length;
  }
  if (data.closeRequested && data.chunks.length === 0) {
    __tbReadableClose(data);
  } else {
    __tbByteRequestRefresh(data);
    __tbReadablePullIfNeeded(data);
  }
  request.resolve(__tbStreamResult(request.view.subarray(0, length), false));
};
const __tbStreamDisturbed = stream => __tbReadableBrand(stream).disturbed;
const __tbDrainClosedStream = stream => {
  const data = __tbReadableBrand(stream);
  if (data.state !== 'closed') return null;
  data.disturbed = true;
  const chunks = data.chunks;
  data.chunks = [];
  data.sizes = [];
  data.queueTotalSize = 0;
  return chunks;
};

const __tbWritableDesiredSize = data => {
  if (data.state === 'errored' || data.state === 'erroring') return null;
  if (data.state === 'closed') return 0;
  return data.highWaterMark - data.queueTotalSize;
};
const __tbWritableBackpressure = data => __tbWritableDesiredSize(data) <= 0;
const __tbWritableCloseQueuedOrInFlight = data =>
  data.closeRequest !== null || data.inFlightClose !== null;
const __tbWritableUpdateReady = (data, ready) => {
  const writer = __tbWriterOf(data);
  if (writer === null) return;
  if (ready) {
    writer.resolveReady();
  } else {
    writer.readyPromise = new Promise((resolve, reject) => {
      writer._resolveReady = resolve;
      writer._rejectReady = reject;
    });
    writer.readyPromise.catch(() => {});
    writer.readyState = 'pending';
  }
};
const __tbWritableUpdateBackpressure = (data, backpressure) => {
  // https://streams.spec.whatwg.org/#writable-stream-update-backpressure
  if (data.writer !== null && backpressure !== data.backpressure) __tbWritableUpdateReady(data, !backpressure);
  data.backpressure = backpressure;
};
const __tbWritableRejectCloseAndClosed = data => {
  if (data.closeRequest !== null) {
    data.closeRequest.reject(data.storedError);
    data.closeRequest = null;
  }
  const writer = __tbWriterOf(data);
  if (writer !== null) {
    writer.rejectClosed(data.storedError);
  }
};
const __tbWritableFinishErroring = data => {
  // https://streams.spec.whatwg.org/#writable-stream-finish-erroring
  data.state = 'errored';
  const storedError = data.storedError;
  const queue = data.queue;
  data.queue = [];
  data.queueTotalSize = 0;
  for (let index = 0; index < queue.length; index++) {
    if (queue[index].isClose) continue;
    queue[index].reject(storedError);
  }
  const abort = data.pendingAbort;
  if (abort === null) {
    __tbWritableRejectCloseAndClosed(data);
    return;
  }
  data.pendingAbort = null;
  if (abort.wasAlreadyErroring) {
    abort.reject(storedError);
    __tbWritableRejectCloseAndClosed(data);
    return;
  }
  let result;
  try {
    result = data.abortAlgorithm(abort.reason);
  } catch (error) {
    result = Promise.reject(error);
  }
  Promise.resolve(result).then(() => {
    abort.resolve();
    __tbWritableRejectCloseAndClosed(data);
  }, error => {
    abort.reject(error);
    __tbWritableRejectCloseAndClosed(data);
  });
};
const __tbWritableStartErroring = (data, reason) => {
  // https://streams.spec.whatwg.org/#writable-stream-start-erroring
  if (data.state !== 'writable') return;
  data.state = 'erroring';
  data.storedError = reason;
  const writer = __tbWriterOf(data);
  if (writer !== null) __tbWriterEnsureReadyPromiseRejected(writer, reason);
  if (data.inFlightWrite === null && data.inFlightClose === null && data.started) __tbWritableFinishErroring(data);
};
const __tbWritableDealWithRejection = (data, error) => {
  // https://streams.spec.whatwg.org/#writable-stream-deal-with-rejection
  if (data.state === 'writable') {
    __tbWritableStartErroring(data, error);
    return;
  }
  __tbWritableFinishErroring(data);
};
const __tbWritableControllerErrorIfNeeded = (data, error) => {
  // https://streams.spec.whatwg.org/#writable-stream-default-controller-error-if-needed
  if (data.state === 'writable') {
    data.writeAlgorithm = null;
    data.closeAlgorithm = null;
    data.abortAlgorithm = null;
    __tbWritableStartErroring(data, error);
  }
};
const __tbWritableFinishInFlightClose = data => {
  // https://streams.spec.whatwg.org/#writable-stream-finish-in-flight-close
  const request = data.inFlightClose;
  data.inFlightClose = null;
  if (request !== null) request.resolve();
  if (data.state === 'erroring') {
    data.storedError = undefined;
    if (data.pendingAbort !== null) {
      data.pendingAbort.resolve();
      data.pendingAbort = null;
    }
  }
  data.state = 'closed';
  const writer = __tbWriterOf(data);
  if (writer !== null) writer.resolveClosed();
};
const __tbWritableFinishInFlightCloseWithError = (data, error) => {
  const request = data.inFlightClose;
  data.inFlightClose = null;
  if (request !== null && !request.isClose) request.reject(error);
  if (data.pendingAbort !== null) {
    data.pendingAbort.reject(error);
    data.pendingAbort = null;
  }
  __tbWritableDealWithRejection(data, error);
};
const __tbWritableAdvanceQueue = data => {
  // https://streams.spec.whatwg.org/#writable-stream-default-controller-advance-queue-if-needed
  if (!data.started) return;
  if (data.inFlightWrite !== null || data.inFlightClose !== null) return;
  if (data.state === 'closed' || data.state === 'errored') return;
  if (data.state === 'erroring') {
    __tbWritableFinishErroring(data);
    return;
  }
  if (data.queue.length === 0) return;
  const request = data.queue[0];
  if (request.isClose) {
    __tbWritableProcessClose(data);
    return;
  }
  __tbWritableProcessWrite(data, request);
};
const __tbWritableProcessWrite = (data, request) => {
  // https://streams.spec.whatwg.org/#writable-stream-default-controller-process-write
  data.inFlightWrite = request;
  let result;
  try {
    result = data.writeAlgorithm(request.chunk);
  } catch (error) {
    result = Promise.reject(error);
  }
  Promise.resolve(result).then(() => {
    __tbWritableFinishInFlightWrite(data);
    request.resolve();
    __tbArray.shift(data.queue);
    data.queueTotalSize -= __tbArray.shift(data.queueSizes);
    if (data.queueTotalSize < 0) data.queueTotalSize = 0;
    if (!__tbWritableCloseQueuedOrInFlight(data) && data.state === 'writable') {
      __tbWritableUpdateBackpressure(data, __tbWritableBackpressure(data));
    }
    __tbWritableAdvanceQueue(data);
  }, error => {
    if (data.state === 'writable') {
      data.writeAlgorithm = null;
      data.closeAlgorithm = null;
      data.abortAlgorithm = null;
    }
    __tbWritableFinishInFlightWriteWithError(data, error);
  });
};
const __tbWritableFinishInFlightWrite = data => {
  data.inFlightWrite = null;
};
const __tbWritableFinishInFlightWriteWithError = (data, error) => {
  const request = data.inFlightWrite;
  data.inFlightWrite = null;
  if (request !== null) request.reject(error);
  __tbWritableDealWithRejection(data, error);
};
const __tbWritableProcessClose = data => {
  // https://streams.spec.whatwg.org/#writable-stream-default-controller-process-close
  data.inFlightClose = data.closeRequest;
  data.closeRequest = null;
  __tbArray.shift(data.queue);
  __tbArray.shift(data.queueSizes);
  let result;
  try {
    result = data.closeAlgorithm();
  } catch (error) {
    result = Promise.reject(error);
  }
  data.writeAlgorithm = null;
  data.closeAlgorithm = null;
  data.abortAlgorithm = null;
  Promise.resolve(result).then(() => {
    __tbWritableFinishInFlightClose(data);
  }, error => {
    __tbWritableFinishInFlightCloseWithError(data, error);
  });
};
const __tbWritableClose = data => {
  // https://streams.spec.whatwg.org/#writable-stream-close
  if (data.state === 'closed' || data.state === 'errored') {
    return Promise.reject(new TypeError('The stream is closed or errored'));
  }
  let resolveClose;
  let rejectClose;
  const promise = new Promise((resolve, reject) => {
    resolveClose = resolve;
    rejectClose = reject;
  });
  data.closeRequest = { resolve: resolveClose, reject: rejectClose };
  const writer = __tbWriterOf(data);
  if (writer !== null && data.backpressure && data.state === 'writable') writer.resolveReady();
  if (!data.closeAlgorithm) return promise;
  __tbArray.push(data.queue, { isClose: true, chunk: undefined, size: 0 });
  __tbArray.push(data.queueSizes, 0);
  __tbWritableAdvanceQueue(data);
  return promise;
};
const __tbWritableAbort = (data, reason) => {
  // https://streams.spec.whatwg.org/#writable-stream-abort
  if (data.state === 'closed' || data.state === 'errored') return Promise.resolve();
  data.abortController.abort(reason);
  if (data.state === 'closed' || data.state === 'errored') return Promise.resolve();
  if (data.pendingAbort !== null) return data.pendingAbort.promise;
  let wasAlreadyErroring = data.state === 'erroring';
  if (wasAlreadyErroring) reason = undefined;
  let resolveAbort;
  let rejectAbort;
  const promise = new Promise((resolve, reject) => {
    resolveAbort = resolve;
    rejectAbort = reject;
  });
  data.pendingAbort = { promise, reason, wasAlreadyErroring, resolve: resolveAbort, reject: rejectAbort };
  if (!wasAlreadyErroring) __tbWritableStartErroring(data, reason);
  return promise;
};
const __tbWritableWrite = (writer, chunk) => {
  // https://streams.spec.whatwg.org/#writable-stream-default-writer-write
  const data = writer.stream;
  if (data === null) return Promise.reject(new TypeError('The writer has no stream'));
  let size;
  try {
    size = Number(data.sizeAlgorithm(chunk));
    if (!(size >= 0) || size === Infinity) throw new RangeError('The chunk size must be a finite non-negative number');
  } catch (error) {
    __tbWritableControllerErrorIfNeeded(data, error);
    return Promise.reject(data.storedError);
  }
  if (data !== writer.stream) return Promise.reject(new TypeError('The writer was released while calculating the chunk size'));
  if (data.state === 'errored') return Promise.reject(data.storedError);
  if (__tbWritableCloseQueuedOrInFlight(data) || data.state === 'closed') {
    return Promise.reject(new TypeError('The stream is closing or closed'));
  }
  if (data.state === 'erroring') return Promise.reject(data.storedError);
  let resolveWrite;
  let rejectWrite;
  const promise = new Promise((resolve, reject) => {
    resolveWrite = resolve;
    rejectWrite = reject;
  });
  const request = { chunk, size, resolve: resolveWrite, reject: rejectWrite };
  __tbArray.push(data.queue, request);
  __tbArray.push(data.queueSizes, size);
  data.queueTotalSize += size;
  if (!__tbWritableCloseQueuedOrInFlight(data) && data.state === 'writable') {
    __tbWritableUpdateBackpressure(data, __tbWritableBackpressure(data));
  }
  __tbWritableAdvanceQueue(data);
  return promise;
};

class WritableStreamDefaultController {
  constructor() {
    throw new TypeError('Illegal constructor');
  }
  get signal() {
    // https://streams.spec.whatwg.org/#dom-writablestreamdefaultcontroller-signal
    return __tbWritableControllerStream(this).abortController.signal;
  }
  error(error) {
    // https://streams.spec.whatwg.org/#dom-writablestreamdefaultcontroller-error
    __tbWritableControllerErrorIfNeeded(__tbWritableControllerStream(this), error);
  }
}

const __tbWriterEnsureReadyPromiseRejected = (writer, error) => {
  // https://streams.spec.whatwg.org/#writable-stream-default-writer-ensure-ready-promise-rejected
  if (writer.readyState === 'pending') {
    writer.rejectReady(error);
    return;
  }
  writer.readyPromise = Promise.reject(error);
  writer.readyPromise.catch(() => {});
  writer.readyState = 'rejected';
};
const __tbWriterEnsureClosedPromiseRejected = (writer, error) => {
  // https://streams.spec.whatwg.org/#writable-stream-default-writer-ensure-closed-promise-rejected
  if (writer.closedState === 'pending') {
    writer.rejectClosed(error);
    return;
  }
  writer.closedPromise = Promise.reject(error);
  writer.closedPromise.catch(() => {});
  writer.closedState = 'rejected';
};

const __tbSetUpWriter = (writer, stream) => {
  // https://streams.spec.whatwg.org/#set-up-writable-stream-default-writer
  const data = __tbWritableBrand(stream);
  if (data.writer !== null) throw new TypeError('The stream is locked to a writer');
  let resolveClosed;
  let rejectClosed;
  const closedPromise = new Promise((resolve, reject) => {
    resolveClosed = resolve;
    rejectClosed = reject;
  });
  closedPromise.catch(() => {});
  let resolveReady = () => {};
  let rejectReady = () => {};
  let readyPromise;
  let readyState;
  let closedState = 'pending';
  if (data.state === 'writable') {
    if (!__tbWritableCloseQueuedOrInFlight(data) && data.backpressure) {
      readyPromise = new Promise((resolve, reject) => {
        resolveReady = resolve;
        rejectReady = reject;
      });
      readyPromise.catch(() => {});
      readyState = 'pending';
    } else {
      readyPromise = Promise.resolve();
      readyState = 'resolved';
    }
  } else if (data.state === 'erroring') {
    readyPromise = Promise.reject(data.storedError);
    readyPromise.catch(() => {});
    readyState = 'rejected';
  } else if (data.state === 'closed') {
    readyPromise = Promise.resolve();
    readyState = 'resolved';
    resolveClosed();
    closedState = 'resolved';
  } else {
    readyPromise = Promise.reject(data.storedError);
    readyPromise.catch(() => {});
    readyState = 'rejected';
    rejectClosed(data.storedError);
    closedState = 'rejected';
  }
  const writerData = {
    stream: data, closedPromise, readyPromise, readyState, closedState,
    _resolveClosed: resolveClosed,
    _rejectClosed: rejectClosed,
    _resolveReady: resolveReady,
    _rejectReady: rejectReady,
    resolveClosed: () => {
      writerData.closedState = 'resolved';
      writerData._resolveClosed();
    },
    rejectClosed: error => {
      writerData.closedState = 'rejected';
      writerData._rejectClosed(error);
    },
    resolveReady: () => {
      writerData.readyState = 'resolved';
      writerData._resolveReady();
    },
    rejectReady: error => {
      writerData.readyState = 'rejected';
      writerData._rejectReady(error);
    },
  };
  __tbWritableWriterData.set(writer, writerData);
  data.writer = writer;
};

const __tbWriterRelease = data => {
  // https://streams.spec.whatwg.org/#writable-stream-default-writer-release
  const writer = __tbWriterOf(data);
  if (writer === null) return;
  const error = new TypeError('The writer was released');
  __tbWriterEnsureReadyPromiseRejected(writer, error);
  __tbWriterEnsureClosedPromiseRejected(writer, error);
  writer.stream = null;
  data.writer = null;
};

class WritableStreamDefaultWriter {
  constructor(stream) {
    // https://streams.spec.whatwg.org/#dom-writablestreamdefaultwriter
    __tbSetUpWriter(this, stream);
  }
  get closed() {
    // https://streams.spec.whatwg.org/#dom-writablestreamdefaultwriter-closed
    const writer = __tbWritableWriterData.get(this);
    if (writer === undefined) return Promise.reject(new TypeError('Illegal invocation'));
    return writer.closedPromise;
  }
  get desiredSize() {
    // https://streams.spec.whatwg.org/#dom-writablestreamdefaultwriter-desiredsize
    const writer = __tbWritableWriterData.get(this);
    if (writer === undefined || writer.stream === null) throw new TypeError('The writer has no stream');
    return __tbWritableDesiredSize(writer.stream);
  }
  get ready() {
    // https://streams.spec.whatwg.org/#dom-writablestreamdefaultwriter-ready
    const writer = __tbWritableWriterData.get(this);
    if (writer === undefined) return Promise.reject(new TypeError('Illegal invocation'));
    return writer.readyPromise;
  }
  abort(reason) {
    // https://streams.spec.whatwg.org/#dom-writablestreamdefaultwriter-abort
    const writer = __tbWritableWriterData.get(this);
    if (writer === undefined || writer.stream === null) return Promise.reject(new TypeError('The writer has no stream'));
    return __tbWritableAbort(writer.stream, reason);
  }
  close() {
    // https://streams.spec.whatwg.org/#dom-writablestreamdefaultwriter-close
    const writer = __tbWritableWriterData.get(this);
    if (writer === undefined || writer.stream === null) return Promise.reject(new TypeError('The writer has no stream'));
    const data = writer.stream;
    if (__tbWritableCloseQueuedOrInFlight(data)) return Promise.reject(new TypeError('The stream is closing or closed'));
    return __tbWritableClose(data);
  }
  releaseLock() {
    // https://streams.spec.whatwg.org/#dom-writablestreamdefaultwriter-releaselock
    const writer = __tbWritableWriterData.get(this);
    if (writer === undefined) throw new TypeError('Illegal invocation');
    if (writer.stream === null) return;
    __tbWriterRelease(writer.stream);
  }
  write(chunk) {
    // https://streams.spec.whatwg.org/#dom-writablestreamdefaultwriter-write
    const writer = __tbWritableWriterData.get(this);
    if (writer === undefined || writer.stream === null) return Promise.reject(new TypeError('The writer has no stream'));
    return __tbWritableWrite(writer, chunk);
  }
}

class WritableStream {
  constructor(sink, strategy) {
    // https://streams.spec.whatwg.org/#writable-stream-constructor
    if (sink === null) throw new TypeError('The sink argument must be an object');
    const sinkObject = sink === undefined ? {} : Object(sink);
    if (sinkObject.type !== undefined) throw new RangeError('The sink type is not supported');
    const sizeAlgorithm = __tbExtractSizeAlgorithm(strategy);
    const highWaterMark = __tbExtractHighWaterMark(strategy, 1);
    const data = {
      state: 'writable', storedError: undefined, writer: null,
      queue: [], queueSizes: [], queueTotalSize: 0, highWaterMark, sizeAlgorithm,
      started: false, inFlightWrite: null, inFlightClose: null, closeRequest: null,
      pendingAbort: null, backpressure: false, sink: sinkObject, controller: null,
      abortController: new globalThis.AbortController(),
      writeAlgorithm: null, closeAlgorithm: null, abortAlgorithm: null,
    };
    __tbWritableData.set(this, data);
    data.controller = __tbObjectCreate(WritableStreamDefaultController.prototype);
    __tbWritableControllerData.set(data.controller, { stream: data });
    const write = __tbCallback(sinkObject, 'write');
    const close = __tbCallback(sinkObject, 'close');
    const abort = __tbCallback(sinkObject, 'abort');
    data.writeAlgorithm = write === null ? () => undefined : chunk => __tbApply(write, sinkObject, [chunk, data.controller]);
    data.closeAlgorithm = close === null ? () => undefined : () => __tbApply(close, sinkObject, []);
    data.abortAlgorithm = abort === null ? () => undefined : reason => __tbApply(abort, sinkObject, [reason]);
    const start = __tbCallback(sinkObject, 'start');
    let startResult;
    if (start !== null) startResult = __tbApply(start, sinkObject, [data.controller]);
    data.backpressure = __tbWritableBackpressure(data);
    __tbPromiseResolve(startResult).then(() => {
      data.started = true;
      __tbWritableAdvanceQueue(data);
    }, error => {
      data.started = true;
      __tbWritableDealWithRejection(data, error);
    });
  }
  get locked() { return __tbWritableBrand(this).writer !== null; }
  getWriter() {
    // https://streams.spec.whatwg.org/#dom-writablestream-getwriter
    const data = __tbWritableBrand(this);
    if (data.writer !== null) throw new TypeError('The stream is locked to a writer');
    return new WritableStreamDefaultWriter(this);
  }
  abort(reason) {
    let data;
    try {
      data = __tbWritableBrand(this);
    } catch (error) {
      return Promise.reject(error);
    }
    if (data.writer !== null) return Promise.reject(new TypeError('The stream is locked to a writer'));
    return __tbWritableAbort(data, reason);
  }
  close() {
    let data;
    try {
      data = __tbWritableBrand(this);
    } catch (error) {
      return Promise.reject(error);
    }
    if (data.writer !== null) return Promise.reject(new TypeError('The stream is locked to a writer'));
    if (__tbWritableCloseQueuedOrInFlight(data)) return Promise.reject(new TypeError('The stream is already closing'));
    return __tbWritableClose(data);
  }
}
__tbInstallStreamGlobal('WritableStream', WritableStream);
__tbInstallStreamGlobal('WritableStreamDefaultWriter', WritableStreamDefaultWriter);
__tbInstallStreamGlobal('WritableStreamDefaultController', WritableStreamDefaultController);
Object.defineProperty(WritableStream.prototype, Symbol.toStringTag, { value: 'WritableStream', writable: false, enumerable: false, configurable: true });
Object.defineProperty(WritableStreamDefaultWriter.prototype, Symbol.toStringTag, { value: 'WritableStreamDefaultWriter', writable: false, enumerable: false, configurable: true });
Object.defineProperty(WritableStreamDefaultController.prototype, Symbol.toStringTag, { value: 'WritableStreamDefaultController', writable: false, enumerable: false, configurable: true });
__tbSetFunctionLength(WritableStream, 0);
__tbSetFunctionLength(WritableStream.prototype.abort, 0);
__tbSetFunctionLength(WritableStreamDefaultWriter.prototype.abort, 0);
__tbSetFunctionLength(WritableStreamDefaultWriter.prototype.write, 0);
__tbSetFunctionLength(WritableStreamDefaultController.prototype.error, 0);
const __tbWritableStream = WritableStream;

const __tbQueuingStrategyData = host.slots('tinybrowser.queuingstrategy.data');
const __tbQueuingStrategyHighWaterMark = value => {
  const data = __tbQueuingStrategyData.get(value);
  if (data === undefined) throw new TypeError('Illegal invocation');
  return data.highWaterMark;
};
const __tbByteLengthQueuingStrategySizeFunction = chunk => {
  // https://streams.spec.whatwg.org/#byte-length-queuing-strategy-size-function
  if (chunk === null || chunk === undefined) throw new TypeError('Cannot read a byteLength from a nullish chunk');
  return chunk.byteLength;
};
__tbDefineProperty(__tbByteLengthQueuingStrategySizeFunction, 'name', { __proto__: null, value: 'size', configurable: true });
const __tbCountQueuingStrategySizeFunction = () => 1;
__tbDefineProperty(__tbCountQueuingStrategySizeFunction, 'name', { __proto__: null, value: 'size', configurable: true });
class ByteLengthQueuingStrategy {
  constructor(init) {
    // https://streams.spec.whatwg.org/#blqs-constructor
    const object = init === undefined ? {} : Object(init);
    if (object.highWaterMark === undefined) throw new TypeError('highWaterMark is required');
    __tbQueuingStrategyData.set(this, { highWaterMark: Number(object.highWaterMark) });
  }
  get highWaterMark() { return __tbQueuingStrategyHighWaterMark(this); }
  get size() {
    // https://streams.spec.whatwg.org/#blqs-size
    __tbBrand(this, __tbQueuingStrategyData, 'Illegal invocation');
    return __tbByteLengthQueuingStrategySizeFunction;
  }
}
class CountQueuingStrategy {
  constructor(init) {
    // https://streams.spec.whatwg.org/#cqs-constructor
    const object = init === undefined ? {} : Object(init);
    if (object.highWaterMark === undefined) throw new TypeError('highWaterMark is required');
    __tbQueuingStrategyData.set(this, { highWaterMark: Number(object.highWaterMark) });
  }
  get highWaterMark() { return __tbQueuingStrategyHighWaterMark(this); }
  get size() {
    // https://streams.spec.whatwg.org/#cqs-size
    __tbBrand(this, __tbQueuingStrategyData, 'Illegal invocation');
    return __tbCountQueuingStrategySizeFunction;
  }
}
__tbInstallStreamGlobal('ByteLengthQueuingStrategy', ByteLengthQueuingStrategy);
__tbInstallStreamGlobal('CountQueuingStrategy', CountQueuingStrategy);
Object.defineProperty(ByteLengthQueuingStrategy.prototype, Symbol.toStringTag, { value: 'ByteLengthQueuingStrategy', writable: false, enumerable: false, configurable: true });
Object.defineProperty(CountQueuingStrategy.prototype, Symbol.toStringTag, { value: 'CountQueuingStrategy', writable: false, enumerable: false, configurable: true });

const __tbTransformSetBackpressure = (data, backpressure) => {
  // https://streams.spec.whatwg.org/#transform-stream-set-backpressure
  if (data.backpressureChangePromise !== undefined) data.backpressureChangePromise.resolve();
  let resolve;
  const promise = new Promise(value => { resolve = value; });
  data.backpressureChangePromise = { promise, resolve };
  data.backpressure = backpressure;
};
const __tbTransformUnblockWrite = data => {
  // https://streams.spec.whatwg.org/#transform-stream-unblock-write
  if (data.backpressure === true) __tbTransformSetBackpressure(data, false);
};
const __tbTransformErrorWritableAndUnblockWrite = (data, error) => {
  // https://streams.spec.whatwg.org/#transform-stream-error-writable-and-unblock-write
  data.transformAlgorithm = null;
  data.flushAlgorithm = null;
  data.cancelAlgorithm = null;
  if (data.writableState.state === 'writable') __tbWritableControllerErrorIfNeeded(data.writableState, error);
  __tbTransformUnblockWrite(data);
};
const __tbTransformError = (data, error) => {
  // https://streams.spec.whatwg.org/#transform-stream-error
  __tbReadableControllerError(data.readableState, error);
  __tbTransformErrorWritableAndUnblockWrite(data, error);
};
const __tbTransformPerformTransform = (data, chunk) => {
  // https://streams.spec.whatwg.org/#transform-stream-default-controller-perform-transform
  let result;
  try {
    result = data.transformAlgorithm(chunk);
  } catch (error) {
    __tbTransformError(data, error);
    return Promise.reject(error);
  }
  return Promise.resolve(result).then(() => undefined, error => {
    __tbTransformError(data, error);
    throw error;
  });
};

const __tbTransformControllerEnqueue = (data, chunk) => {
  // https://streams.spec.whatwg.org/#transform-stream-default-controller-enqueue
  const readableController = data.readableState;
  if (!__tbReadableCanCloseOrEnqueue(readableController)) {
    throw new TypeError('The readable side is not in a state that permits enqueue');
  }
  try {
    __tbReadableEnqueue(readableController, chunk);
  } catch (error) {
    __tbTransformErrorWritableAndUnblockWrite(data, error);
    throw readableController.storedError;
  }
  const backpressure = __tbReadableHasBackpressure(readableController);
  if (backpressure !== data.backpressure) __tbTransformSetBackpressure(data, true);
};

class TransformStreamDefaultController {
  constructor() {
    throw new TypeError('Illegal constructor');
  }
  get desiredSize() { return __tbReadableDesiredSize(__tbTransformControllerBrand(this).readableState); }
  enqueue(chunk) {
    __tbTransformControllerEnqueue(__tbTransformControllerBrand(this), chunk);
  }
  error(error) {
    __tbTransformError(__tbTransformControllerBrand(this), error);
  }
  terminate() {
    // https://streams.spec.whatwg.org/#transform-stream-default-controller-terminate
    const data = __tbTransformControllerBrand(this);
    __tbReadableControllerClose(data.readableState);
    __tbTransformErrorWritableAndUnblockWrite(data, new TypeError('The stream has been terminated'));
  }
};
__tbInstallStreamGlobal('TransformStreamDefaultController', TransformStreamDefaultController);
Object.defineProperty(TransformStreamDefaultController.prototype, Symbol.toStringTag, { value: 'TransformStreamDefaultController', writable: false, enumerable: false, configurable: true });
const __tbTransformControllerPrototype = TransformStreamDefaultController.prototype;

class TransformStream {
  constructor(transformer, writableStrategy, readableStrategy) {
    // https://streams.spec.whatwg.org/#transform-stream-constructor
    const transformerObject = transformer === undefined ? {} : Object(transformer);
    if (transformerObject.readableType !== undefined) throw new RangeError('readableType is not supported');
    if (transformerObject.writableType !== undefined) throw new RangeError('writableType is not supported');
    const readableHighWaterMark = __tbExtractHighWaterMark(readableStrategy, 0);
    const readableSizeAlgorithm = __tbExtractSizeAlgorithm(readableStrategy);
    const writableHighWaterMark = __tbExtractHighWaterMark(writableStrategy, 1);
    const writableSizeAlgorithm = __tbExtractSizeAlgorithm(writableStrategy);
    let resolveStart;
    const startPromise = new Promise(resolve => {
      resolveStart = resolve;
    });
    startPromise.catch(() => {});
    const data = {
      readable: null, writable: null, readableState: null, writableState: null,
      backpressure: undefined, backpressureChangePromise: undefined,
      transformAlgorithm: null, flushAlgorithm: null, cancelAlgorithm: null,
      finishPromise: undefined, controller: null,
    };
    __tbTransformData.set(this, data);
    const startAlgorithm = () => startPromise;
    const readable = new __tbReadableStream({
      start() { return startAlgorithm(); },
      pull() {
        // https://streams.spec.whatwg.org/#transform-stream-default-source-pull-algorithm
        __tbTransformSetBackpressure(data, false);
        return data.backpressureChangePromise.promise;
      },
      cancel(reason) {
        // https://streams.spec.whatwg.org/#transform-stream-default-source-cancel-algorithm
        if (data.finishPromise !== undefined) return data.finishPromise;
        let resolveFinish;
        let rejectFinish;
        data.finishPromise = new Promise((resolve, reject) => {
          resolveFinish = resolve;
          rejectFinish = reject;
        });
        data.finishPromise.catch(() => {});
        let result;
        try {
          result = data.cancelAlgorithm === null ? undefined : data.cancelAlgorithm(reason);
        } catch (error) {
          result = Promise.reject(error);
        }
        data.transformAlgorithm = null;
        data.flushAlgorithm = null;
        data.cancelAlgorithm = null;
        // https://streams.spec.whatwg.org/#transform-stream-default-source-cancel-algorithm — WebIDL adopts the callback's promise, so its settlement lands one reaction later than the raw promise.
        __tbPromiseResolve(result).then(() => {
          if (data.writableState.state === 'errored') {
            rejectFinish(data.writableState.storedError);
          } else {
            __tbWritableControllerErrorIfNeeded(data.writableState, reason);
            __tbTransformUnblockWrite(data);
            resolveFinish();
          }
        }, error => {
          __tbWritableControllerErrorIfNeeded(data.writableState, error);
          __tbTransformUnblockWrite(data);
          rejectFinish(error);
        });
        return data.finishPromise;
      },
    }, { highWaterMark: readableHighWaterMark, size: readableSizeAlgorithm });
    const writable = new __tbWritableStream({
      start() { return startAlgorithm(); },
      write(chunk) {
        // https://streams.spec.whatwg.org/#transform-stream-default-sink-write-algorithm
        if (data.backpressure === true) {
          return data.backpressureChangePromise.promise.then(() => {
            if (data.writableState.state === 'erroring') throw data.writableState.storedError;
            return __tbTransformPerformTransform(data, chunk);
          });
        }
        return __tbTransformPerformTransform(data, chunk);
      },
      close() {
        // https://streams.spec.whatwg.org/#transform-stream-default-sink-close-algorithm
        if (data.finishPromise !== undefined) return data.finishPromise;
        let resolveFinish;
        let rejectFinish;
        data.finishPromise = new Promise((resolve, reject) => {
          resolveFinish = resolve;
          rejectFinish = reject;
        });
        data.finishPromise.catch(() => {});
        let result;
        try {
          result = data.flushAlgorithm === null ? undefined : data.flushAlgorithm();
        } catch (error) {
          result = Promise.reject(error);
        }
        data.transformAlgorithm = null;
        data.flushAlgorithm = null;
        data.cancelAlgorithm = null;
        Promise.resolve(result).then(() => {
          if (data.readableState.state === 'errored') {
            rejectFinish(data.readableState.storedError);
          } else {
            __tbReadableControllerClose(data.readableState);
            resolveFinish();
          }
        }, error => {
          __tbReadableControllerError(data.readableState, error);
          rejectFinish(error);
        });
        return data.finishPromise;
      },
      abort(reason) {
        // https://streams.spec.whatwg.org/#transform-stream-default-sink-abort-algorithm
        if (data.finishPromise !== undefined) return data.finishPromise;
        let resolveFinish;
        let rejectFinish;
        data.finishPromise = new Promise((resolve, reject) => {
          resolveFinish = resolve;
          rejectFinish = reject;
        });
        data.finishPromise.catch(() => {});
        let result;
        try {
          result = data.cancelAlgorithm === null ? undefined : data.cancelAlgorithm(reason);
        } catch (error) {
          result = Promise.reject(error);
        }
        data.transformAlgorithm = null;
        data.flushAlgorithm = null;
        data.cancelAlgorithm = null;
        Promise.resolve(result).then(() => {
          if (data.readableState.state === 'errored') {
            rejectFinish(data.readableState.storedError);
          } else {
            __tbReadableControllerError(data.readableState, reason);
            resolveFinish();
          }
        }, error => {
          __tbReadableControllerError(data.readableState, error);
          rejectFinish(error);
        });
        return data.finishPromise;
      },
    }, { highWaterMark: writableHighWaterMark, size: writableSizeAlgorithm });
    data.readable = readable;
    data.writable = writable;
    data.readableState = __tbReadableData.get(readable);
    data.writableState = __tbWritableData.get(writable);
    __tbTransformSetBackpressure(data, true);
    const controller = __tbObjectCreate(__tbTransformControllerPrototype);
    __tbTransformControllerData.set(controller, data);
    data.controller = controller;
    const transform = __tbCallback(transformerObject, 'transform');
    const flush = __tbCallback(transformerObject, 'flush');
    const cancel = __tbCallback(transformerObject, 'cancel');
    data.transformAlgorithm = transform === null
      ? chunk => {
        try {
          __tbTransformControllerEnqueue(data, chunk);
          return Promise.resolve();
        } catch (error) {
          return Promise.reject(error);
        }
      }
      : chunk => __tbApply(transform, transformerObject, [chunk, controller]);
    data.flushAlgorithm = flush === null ? null : () => __tbApply(flush, transformerObject, [controller]);
    data.cancelAlgorithm = cancel === null ? null : reason => __tbApply(cancel, transformerObject, [reason]);
    const start = __tbCallback(transformerObject, 'start');
    if (start === null) {
      resolveStart();
      return;
    }
    const result = __tbApply(start, transformerObject, [controller]);
    resolveStart(result);
  }
  get readable() { return __tbTransformBrand(this).readable; }
  get writable() { return __tbTransformBrand(this).writable; }
}
__tbInstallStreamGlobal('TransformStream', TransformStream);
Object.defineProperty(TransformStream.prototype, Symbol.toStringTag, { value: 'TransformStream', writable: false, enumerable: false, configurable: true });
__tbSetFunctionLength(TransformStream, 0);
__tbSetFunctionLength(TransformStreamDefaultController.prototype.enqueue, 0);
__tbSetFunctionLength(TransformStreamDefaultController.prototype.error, 0);
