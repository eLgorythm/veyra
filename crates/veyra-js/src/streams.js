// Streams Tier 1 (M253) — evaluated lazily once per realm by
// streams_bindings.rs on first access to any stream global.
// Returns the internal helper object to Rust; installs the
// public constructors as data properties (writable,
// configurable, non-enumerable — the WebIDL shape).
(() => {
  const TOKEN = {};
  const rsState = new WeakMap(), rdState = new WeakMap(), rcState = new WeakMap();
  const wsState = new WeakMap(), wrState = new WeakMap(), wcState = new WeakMap();
  const tsState = new WeakMap(), tcState = new WeakMap();
  const teState = new WeakMap(), tdState = new WeakMap();
  const brand = (map, self, name) => {
    const s = map.get(self);
    if (!s) throw new TypeError(`method called on a non-${name} object`);
    return s;
  };
  const deferred = () => {
    let resolve, reject;
    const promise = new Promise((res, rej) => { resolve = res; reject = rej; });
    return { promise, resolve, reject };
  };
  const tag = (cls, name) => Object.defineProperty(cls.prototype, Symbol.toStringTag,
    { value: name, writable: false, enumerable: false, configurable: true });
  const strategyOf = (strategy, defHwm) => {
    let hwm = defHwm, size = () => 1;
    if (strategy !== undefined && strategy !== null) {
      if (strategy.highWaterMark !== undefined) hwm = Number(strategy.highWaterMark);
      if (strategy.size !== undefined) {
        if (typeof strategy.size !== 'function') throw new TypeError('strategy.size is not a function');
        const f = strategy.size; size = (c) => f(c);
      }
    }
    if (!(hwm >= 0)) throw new RangeError('highWaterMark must be non-negative');
    return { hwm, size };
  };

  // ---------------- ReadableStream ----------------
  function rsError(s, e) {
    if (s.state !== 'readable') return;
    s.state = 'errored'; s.storedError = e; s.queue.length = 0; s.queueTotal = 0;
    if (s.reader) {
      const r = rdState.get(s.reader);
      for (const req of r.readRequests.splice(0)) req.reject(e);
      r.closed.reject(e);
    }
  }
  function rsClose(s) {
    if (s.state !== 'readable') return;
    s.state = 'closed';
    if (s.reader) {
      const r = rdState.get(s.reader);
      for (const req of r.readRequests.splice(0)) req.resolve({ value: undefined, done: true });
      r.closed.resolve(undefined);
    }
  }
  function rsPull(s) {
    if (s.state !== 'readable' || s.closeRequested || !s.started) return;
    if (s.queueTotal >= s.hwm && !(s.reader && rdState.get(s.reader).readRequests.length)) return;
    if (s.pulling) { s.pullAgain = true; return; }
    s.pulling = true;
    let result;
    try { result = s.pull ? s.pull(s.controller) : undefined; }
    catch (e) { s.pulling = false; rsError(s, e); return; }
    Promise.resolve(result).then(() => {
      s.pulling = false;
      if (s.pullAgain) { s.pullAgain = false; rsPull(s); }
    }, (e) => { s.pulling = false; rsError(s, e); });
  }
  function rsEnqueue(s, chunk) {
    if (s.closeRequested || s.state !== 'readable')
      throw new TypeError('cannot enqueue into a closed or errored stream');
    if (s.reader) {
      const r = rdState.get(s.reader);
      if (r.readRequests.length) {
        s.disturbed = true;
        r.readRequests.shift().resolve({ value: chunk, done: false });
        rsPull(s);
        return;
      }
    }
    let size;
    try { size = s.size(chunk); } catch (e) { rsError(s, e); throw e; }
    s.queue.push(chunk); s.queueTotal += size;
    if (s.pulling) s.pullAgain = true;
  }
  class ReadableStreamDefaultController {
    constructor(token, s) {
      if (token !== TOKEN) throw new TypeError('Illegal constructor');
      rcState.set(this, s);
    }
    get desiredSize() {
      const s = brand(rcState, this, 'ReadableStreamDefaultController');
      if (s.state === 'errored') return null;
      if (s.state === 'closed') return 0;
      return s.hwm - s.queueTotal;
    }
    enqueue(chunk) { rsEnqueue(brand(rcState, this, 'ReadableStreamDefaultController'), chunk); }
    close() {
      const s = brand(rcState, this, 'ReadableStreamDefaultController');
      if (s.closeRequested || s.state !== 'readable')
        throw new TypeError('cannot close a closed or errored stream');
      s.closeRequested = true;
      if (!s.queue.length) rsClose(s);
    }
    error(e) { rsError(brand(rcState, this, 'ReadableStreamDefaultController'), e); }
  }
  class ReadableStreamDefaultReader {
    constructor(token, stream) {
      if (token !== TOKEN) throw new TypeError('Illegal constructor');
      const closed = deferred();
      closed.promise.catch(() => {}); // spec: closed is pre-handled
      rdState.set(this, { stream, readRequests: [], closed });
    }
    get closed() { return brand(rdState, this, 'ReadableStreamDefaultReader').closed.promise; }
    read() {
      const r = brand(rdState, this, 'ReadableStreamDefaultReader');
      if (!r.stream) return Promise.reject(new TypeError('reader has been released'));
      const s = rsState.get(r.stream);
      s.disturbed = true;
      if (s.queue.length) {
        const chunk = s.queue.shift();
        try { s.queueTotal -= s.size(chunk); } catch (_) { s.queueTotal = 0; }
        if (s.closeRequested && !s.queue.length) rsClose(s); else rsPull(s);
        return Promise.resolve({ value: chunk, done: false });
      }
      if (s.state === 'closed') return Promise.resolve({ value: undefined, done: true });
      if (s.state === 'errored') return Promise.reject(s.storedError);
      const d = deferred();
      r.readRequests.push(d);
      rsPull(s);
      return d.promise;
    }
    cancel(reason) {
      const r = brand(rdState, this, 'ReadableStreamDefaultReader');
      if (!r.stream) return Promise.reject(new TypeError('reader has been released'));
      return rsCancel(rsState.get(r.stream), reason);
    }
    releaseLock() {
      const r = brand(rdState, this, 'ReadableStreamDefaultReader');
      if (!r.stream) return;
      if (r.readRequests.length)
        throw new TypeError('cannot release a reader with pending read requests');
      const s = rsState.get(r.stream);
      if (s.reader === this) s.reader = null;
      r.stream = null;
      r.closed.reject(new TypeError('reader has been released'));
    }
  }
  function rsCancel(s, reason) {
    s.disturbed = true;
    if (s.state === 'closed') return Promise.resolve(undefined);
    if (s.state === 'errored') return Promise.reject(s.storedError);
    s.queue.length = 0; s.queueTotal = 0;
    rsClose(s);
    let result;
    try { result = s.cancel ? s.cancel(reason) : undefined; }
    catch (e) { return Promise.reject(e); }
    return Promise.resolve(result).then(() => undefined);
  }
  class ReadableStream {
    constructor(source, strategy) {
      if (source && source.type === 'bytes')
        throw new TypeError('byte streams (BYOB) are not supported');
      const { hwm, size } = strategyOf(strategy, 1);
      const s = {
        state: 'readable', queue: [], queueTotal: 0, storedError: undefined,
        reader: null, disturbed: false, closeRequested: false,
        pulling: false, pullAgain: false, started: false,
        hwm, size, controller: null,
        pull: source && typeof source.pull === 'function' ? (c) => source.pull(c) : null,
        cancel: source && typeof source.cancel === 'function' ? (r) => source.cancel(r) : null,
      };
      rsState.set(this, s);
      s.controller = new ReadableStreamDefaultController(TOKEN, s);
      let startResult;
      try { startResult = source && typeof source.start === 'function' ? source.start(s.controller) : undefined; }
      catch (e) { rsError(s, e); return; }
      Promise.resolve(startResult).then(() => { s.started = true; rsPull(s); },
        (e) => rsError(s, e));
    }
    get locked() { return brand(rsState, this, 'ReadableStream').reader !== null; }
    cancel(reason) {
      const s = brand(rsState, this, 'ReadableStream');
      if (s.reader) return Promise.reject(new TypeError('stream is locked'));
      return rsCancel(s, reason);
    }
    getReader(options) {
      const s = brand(rsState, this, 'ReadableStream');
      if (options && options.mode === 'byob')
        throw new TypeError('BYOB readers are not supported');
      if (options && options.mode !== undefined)
        throw new TypeError(`invalid reader mode: ${options.mode}`);
      if (s.reader) throw new TypeError('stream is already locked');
      const reader = new ReadableStreamDefaultReader(TOKEN, this);
      s.reader = reader;
      if (s.state === 'closed') rdState.get(reader).closed.resolve(undefined);
      if (s.state === 'errored') rdState.get(reader).closed.reject(s.storedError);
      return reader;
    }
    tee() {
      const s = brand(rsState, this, 'ReadableStream');
      if (s.reader) throw new TypeError('stream is already locked');
      const reader = this.getReader();
      let cancelled = [false, false], cancelReason = [undefined, undefined];
      const branches = [0, 1].map((i) => {
        let controller;
        const branch = new ReadableStream({
          start(c) { controller = c; },
          pull() {
            return reader.read().then(({ value, done }) => {
              if (done) {
                if (!cancelled[0]) branches[0] && bc[0].close();
                if (!cancelled[1]) branches[1] && bc[1].close();
                return;
              }
              if (!cancelled[0]) bc[0].enqueue(value);
              if (!cancelled[1]) bc[1].enqueue(value);
            }, (e) => { bc[0].error(e); bc[1].error(e); });
          },
          cancel(reason) {
            cancelled[i] = true; cancelReason[i] = reason;
            if (cancelled[0] && cancelled[1]) return reader.cancel(cancelReason);
            return undefined;
          },
        });
        return branch;
      });
      const bc = branches.map((b) => rsState.get(b).controller);
      return branches;
    }
    pipeThrough(transform, options) {
      brand(rsState, this, 'ReadableStream');
      this.pipeTo(transform.writable, options).catch(() => {});
      return transform.readable;
    }
    pipeTo(dest, options) {
      const s = brand(rsState, this, 'ReadableStream');
      options = options || {};
      if (s.reader) return Promise.reject(new TypeError('stream is already locked'));
      if (!wsState.has(dest)) return Promise.reject(new TypeError('pipeTo destination is not a WritableStream'));
      if (wsState.get(dest).writer) return Promise.reject(new TypeError('destination stream is already locked'));
      const reader = this.getReader();
      const writer = dest.getWriter();
      const signal = options.signal;
      return new Promise((resolve, reject) => {
        let finished = false;
        const fail = (e) => {
          if (finished) return; finished = true;
          if (!options.preventAbort) writer.abort(e).catch(() => {});
          if (!options.preventCancel) reader.cancel(e).catch(() => {});
          reader.releaseLock(); writer.releaseLock();
          reject(e);
        };
        if (signal) {
          if (signal.aborted) { fail(signal.reason); return; }
          signal.addEventListener('abort', () => fail(signal.reason), { once: true });
        }
        const pump = () => {
          reader.read().then(({ value, done }) => {
            if (finished) return;
            if (done) {
              finished = true;
              const closeP = options.preventClose ? Promise.resolve() : writer.close();
              closeP.then(() => { reader.releaseLock(); writer.releaseLock(); resolve(undefined); },
                (e) => { reader.releaseLock(); writer.releaseLock(); reject(e); });
              return;
            }
            writer.write(value).then(pump, fail);
          }, fail);
        };
        pump();
      });
    }
    values(options) {
      brand(rsState, this, 'ReadableStream');
      const reader = this.getReader();
      const preventCancel = !!(options && options.preventCancel);
      const iterator = {
        next() {
          return reader.read().then(({ value, done }) =>
            done ? { value: undefined, done: true } : { value, done: false });
        },
        return(reason) {
          const p = preventCancel ? Promise.resolve() : reader.cancel(reason);
          return p.then(() => { reader.releaseLock(); return { value: undefined, done: true }; });
        },
        [Symbol.asyncIterator]() { return this; },
      };
      return iterator;
    }
    [Symbol.asyncIterator](options) { return this.values(options); }
    static from(iterable) {
      const iterator = iterable[Symbol.asyncIterator]
        ? iterable[Symbol.asyncIterator]() : iterable[Symbol.iterator]();
      return new ReadableStream({
        pull(controller) {
          return Promise.resolve(iterator.next()).then(({ value, done }) => {
            if (done) controller.close(); else controller.enqueue(value);
          });
        },
        cancel(reason) { return iterator.return ? iterator.return(reason) : undefined; },
      });
    }
  }

  // ---------------- WritableStream ----------------
  function wsError(s, e) {
    if (s.state !== 'writable') return;
    s.state = 'errored'; s.storedError = e;
    for (const w of s.queue.splice(0)) w.reject(e);
    if (s.writer) {
      const w = wrState.get(s.writer);
      w.ready.reject(e); w.closed.reject(e);
    }
    if (s.closeRequest) { s.closeRequest.reject(e); s.closeRequest = null; }
  }
  function wsProcess(s) {
    if (s.writing || s.state !== 'writable') return;
    const head = s.queue[0];
    if (!head) {
      if (s.closeRequested) {
        s.state = 'closed';
        let result;
        try { result = s.sinkClose ? s.sinkClose() : undefined; }
        catch (e) { s.state = 'errored'; s.storedError = e; }
        Promise.resolve(result).then(() => {
          if (s.writer) wrState.get(s.writer).closed.resolve(undefined);
          if (s.closeRequest) { s.closeRequest.resolve(undefined); s.closeRequest = null; }
        }, (e) => {
          if (s.writer) wrState.get(s.writer).closed.reject(e);
          if (s.closeRequest) { s.closeRequest.reject(e); s.closeRequest = null; }
        });
      }
      return;
    }
    s.writing = true;
    let result;
    try { result = s.sinkWrite ? s.sinkWrite(head.chunk, s.controller) : undefined; }
    catch (e) { s.writing = false; wsError(s, e); return; }
    Promise.resolve(result).then(() => {
      s.writing = false;
      s.queue.shift(); s.queueTotal -= head.size;
      head.resolve(undefined);
      wsBackpressure(s);
      wsProcess(s);
    }, (e) => { s.writing = false; wsError(s, e); });
  }
  function wsBackpressure(s) {
    if (!s.writer) return;
    const w = wrState.get(s.writer);
    const bp = s.queueTotal >= s.hwm;
    if (bp && !s.backpressure) { s.backpressure = true; w.ready = deferred(); w.ready.promise.catch(() => {}); }
    if (!bp && s.backpressure) { s.backpressure = false; w.ready.resolve(undefined); }
  }
  class WritableStreamDefaultController {
    constructor(token, s) {
      if (token !== TOKEN) throw new TypeError('Illegal constructor');
      wcState.set(this, s);
      this.signal = typeof AbortController !== 'undefined'
        ? new AbortController().signal : undefined;
    }
    error(e) { wsError(brand(wcState, this, 'WritableStreamDefaultController'), e); }
  }
  class WritableStreamDefaultWriter {
    constructor(token, stream) {
      if (token !== TOKEN) throw new TypeError('Illegal constructor');
      const ready = deferred(), closed = deferred();
      ready.promise.catch(() => {}); closed.promise.catch(() => {});
      wrState.set(this, { stream, ready, closed });
    }
    get closed() { return brand(wrState, this, 'WritableStreamDefaultWriter').closed.promise; }
    get ready() { return brand(wrState, this, 'WritableStreamDefaultWriter').ready.promise; }
    get desiredSize() {
      const w = brand(wrState, this, 'WritableStreamDefaultWriter');
      if (!w.stream) return null;
      const s = wsState.get(w.stream);
      if (s.state === 'errored') return null;
      if (s.state === 'closed') return 0;
      return s.hwm - s.queueTotal;
    }
    write(chunk) {
      const w = brand(wrState, this, 'WritableStreamDefaultWriter');
      if (!w.stream) return Promise.reject(new TypeError('writer has been released'));
      const s = wsState.get(w.stream);
      if (s.state === 'errored') return Promise.reject(s.storedError);
      if (s.closeRequested || s.state === 'closed')
        return Promise.reject(new TypeError('stream is closed'));
      let size;
      try { size = s.size(chunk); } catch (e) { wsError(s, e); return Promise.reject(e); }
      const d = deferred();
      s.queue.push({ chunk, size, resolve: d.resolve, reject: d.reject });
      s.queueTotal += size;
      wsBackpressure(s);
      wsProcess(s);
      return d.promise;
    }
    close() {
      const w = brand(wrState, this, 'WritableStreamDefaultWriter');
      if (!w.stream) return Promise.reject(new TypeError('writer has been released'));
      return wsClose(wsState.get(w.stream));
    }
    abort(reason) {
      const w = brand(wrState, this, 'WritableStreamDefaultWriter');
      if (!w.stream) return Promise.reject(new TypeError('writer has been released'));
      return wsAbort(wsState.get(w.stream), reason);
    }
    releaseLock() {
      const w = brand(wrState, this, 'WritableStreamDefaultWriter');
      if (!w.stream) return;
      const s = wsState.get(w.stream);
      if (s.writer === this) s.writer = null;
      w.stream = null;
      w.ready.reject(new TypeError('writer has been released'));
      w.closed.reject(new TypeError('writer has been released'));
    }
  }
  function wsClose(s) {
    if (s.state === 'errored') return Promise.reject(s.storedError);
    if (s.state === 'closed' || s.closeRequested)
      return s.closeRequest ? s.closeRequest.promise : Promise.resolve(undefined);
    s.closeRequested = true;
    s.closeRequest = deferred();
    wsProcess(s);
    return s.closeRequest.promise;
  }
  function wsAbort(s, reason) {
    if (s.state === 'closed') return Promise.resolve(undefined);
    if (s.state === 'errored') return Promise.resolve(undefined);
    const e = reason !== undefined ? reason : new TypeError('stream aborted');
    wsError(s, e);
    let result;
    try { result = s.sinkAbort ? s.sinkAbort(reason) : undefined; }
    catch (err) { return Promise.reject(err); }
    return Promise.resolve(result).then(() => undefined);
  }
  class WritableStream {
    constructor(sink, strategy) {
      const { hwm, size } = strategyOf(strategy, 1);
      const s = {
        state: 'writable', queue: [], queueTotal: 0, storedError: undefined,
        writer: null, writing: false, closeRequested: false, closeRequest: null,
        backpressure: false, hwm, size, controller: null,
        sinkWrite: sink && typeof sink.write === 'function' ? (c, ctl) => sink.write(c, ctl) : null,
        sinkClose: sink && typeof sink.close === 'function' ? () => sink.close() : null,
        sinkAbort: sink && typeof sink.abort === 'function' ? (r) => sink.abort(r) : null,
      };
      wsState.set(this, s);
      s.controller = new WritableStreamDefaultController(TOKEN, s);
      let startResult;
      try { startResult = sink && typeof sink.start === 'function' ? sink.start(s.controller) : undefined; }
      catch (e) { wsError(s, e); return; }
      Promise.resolve(startResult).then(() => wsProcess(s), (e) => wsError(s, e));
    }
    get locked() { return brand(wsState, this, 'WritableStream').writer !== null; }
    abort(reason) {
      const s = brand(wsState, this, 'WritableStream');
      if (s.writer) return Promise.reject(new TypeError('stream is locked'));
      return wsAbort(s, reason);
    }
    close() {
      const s = brand(wsState, this, 'WritableStream');
      if (s.writer) return Promise.reject(new TypeError('stream is locked'));
      return wsClose(s);
    }
    getWriter() {
      const s = brand(wsState, this, 'WritableStream');
      if (s.writer) throw new TypeError('stream is already locked');
      const writer = new WritableStreamDefaultWriter(TOKEN, this);
      s.writer = writer;
      const w = wrState.get(writer);
      if (s.state === 'closed') w.closed.resolve(undefined);
      if (s.state === 'errored') { w.ready.reject(s.storedError); w.closed.reject(s.storedError); }
      else if (s.backpressure) { w.ready = deferred(); w.ready.promise.catch(() => {}); }
      else w.ready.resolve(undefined);
      return writer;
    }
  }

  // ---------------- TransformStream ----------------
  class TransformStreamDefaultController {
    constructor(token, s) {
      if (token !== TOKEN) throw new TypeError('Illegal constructor');
      tcState.set(this, s);
    }
    get desiredSize() {
      const s = brand(tcState, this, 'TransformStreamDefaultController');
      return rsState.get(s.readable).controller.desiredSize;
    }
    enqueue(chunk) {
      const s = brand(tcState, this, 'TransformStreamDefaultController');
      s.readableController.enqueue(chunk);
    }
    error(e) {
      const s = brand(tcState, this, 'TransformStreamDefaultController');
      rsError(rsState.get(s.readable), e);
      wsError(wsState.get(s.writable), e);
    }
    terminate() {
      const s = brand(tcState, this, 'TransformStreamDefaultController');
      try { s.readableController.close(); } catch (_) {}
      wsError(wsState.get(s.writable), new TypeError('transform terminated'));
    }
  }
  class TransformStream {
    constructor(transformer, writableStrategy, readableStrategy) {
      transformer = transformer || {};
      const s = { readable: null, writable: null, readableController: null, controller: null };
      tsState.set(this, s);
      s.controller = new TransformStreamDefaultController(TOKEN, s);
      const rs = strategyOf(readableStrategy, 0);
      const ws = strategyOf(writableStrategy, 1);
      s.readable = new ReadableStream({
        start(c) { s.readableController = c; },
      }, { highWaterMark: rs.hwm, size: rs.size });
      s.writable = new WritableStream({
        write(chunk) {
          if (typeof transformer.transform !== 'function') {
            s.readableController.enqueue(chunk);
            return undefined;
          }
          return transformer.transform(chunk, s.controller);
        },
        close() {
          const flush = typeof transformer.flush === 'function'
            ? transformer.flush(s.controller) : undefined;
          return Promise.resolve(flush).then(() => {
            try { s.readableController.close(); } catch (_) {}
          });
        },
        abort(reason) {
          rsError(rsState.get(s.readable), reason);
          return undefined;
        },
      }, { highWaterMark: ws.hwm, size: ws.size });
      if (typeof transformer.start === 'function') {
        try {
          const r = transformer.start(s.controller);
          if (r && typeof r.then === 'function')
            r.then(undefined, (e) => s.controller.error(e));
        } catch (e) { s.controller.error(e); }
      }
    }
    get readable() { return brand(tsState, this, 'TransformStream').readable; }
    get writable() { return brand(tsState, this, 'TransformStream').writable; }
  }

  // ---------------- Text streams ----------------
  class TextEncoderStream {
    constructor() {
      const encoder = new TextEncoder();
      const ts = new TransformStream({
        transform(chunk, controller) {
          const text = String(chunk);
          if (text.length) controller.enqueue(encoder.encode(text));
        },
      });
      teState.set(this, ts);
    }
    get readable() { return brand(teState, this, 'TextEncoderStream').readable; }
    get writable() { return brand(teState, this, 'TextEncoderStream').writable; }
    get encoding() { brand(teState, this, 'TextEncoderStream'); return 'utf-8'; }
  }
  class TextDecoderStream {
    constructor(label, options) {
      const decoder = new TextDecoder(label, options);
      const ts = new TransformStream({
        transform(chunk, controller) {
          const text = decoder.decode(chunk, { stream: true });
          if (text.length) controller.enqueue(text);
        },
        flush(controller) {
          const text = decoder.decode();
          if (text.length) controller.enqueue(text);
        },
      });
      tdState.set(this, { ts, decoder });
    }
    get readable() { return brand(tdState, this, 'TextDecoderStream').ts.readable; }
    get writable() { return brand(tdState, this, 'TextDecoderStream').ts.writable; }
    get encoding() { return brand(tdState, this, 'TextDecoderStream').decoder.encoding; }
    get fatal() { return brand(tdState, this, 'TextDecoderStream').decoder.fatal; }
    get ignoreBOM() { return brand(tdState, this, 'TextDecoderStream').decoder.ignoreBOM; }
  }

  // ---------------- Queuing strategies ----------------
  class CountQueuingStrategy {
    constructor(init) {
      if (!init || init.highWaterMark === undefined)
        throw new TypeError('CountQueuingStrategy requires highWaterMark');
      this.highWaterMark = Number(init.highWaterMark);
    }
    size() { return 1; }
  }
  class ByteLengthQueuingStrategy {
    constructor(init) {
      if (!init || init.highWaterMark === undefined)
        throw new TypeError('ByteLengthQueuingStrategy requires highWaterMark');
      this.highWaterMark = Number(init.highWaterMark);
    }
    size(chunk) { return chunk.byteLength; }
  }

  for (const [cls, name] of [
    [ReadableStream, 'ReadableStream'], [WritableStream, 'WritableStream'],
    [TransformStream, 'TransformStream'], [TextEncoderStream, 'TextEncoderStream'],
    [TextDecoderStream, 'TextDecoderStream'], [CountQueuingStrategy, 'CountQueuingStrategy'],
    [ByteLengthQueuingStrategy, 'ByteLengthQueuingStrategy'],
    [ReadableStreamDefaultReader, 'ReadableStreamDefaultReader'],
    [WritableStreamDefaultWriter, 'WritableStreamDefaultWriter'],
    [ReadableStreamDefaultController, 'ReadableStreamDefaultController'],
    [WritableStreamDefaultController, 'WritableStreamDefaultController'],
    [TransformStreamDefaultController, 'TransformStreamDefaultController'],
  ]) {
    tag(cls, name);
    Object.defineProperty(globalThis, name,
      { value: cls, writable: true, enumerable: false, configurable: true });
  }

  return {
    makeBytesStream(buffer) {
      const bytes = new Uint8Array(buffer);
      let offset = 0;
      return new ReadableStream({
        pull(controller) {
          if (offset >= bytes.length) { controller.close(); return; }
          const end = Math.min(offset + 65536, bytes.length);
          controller.enqueue(bytes.slice(offset, end));
          offset = end;
          if (offset >= bytes.length) controller.close();
        },
      });
    },
    isReadableStream(v) { return rsState.has(v); },
    isDisturbed(v) { const s = rsState.get(v); return !!(s && s.disturbed); },
  };
})()
