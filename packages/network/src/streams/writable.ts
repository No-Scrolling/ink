// WritableStream, and piping into one from a ReadableStream.
import {
  clear, deferred, dequeueSized, dictionary, enqueueSized, failed, handled, later, method, noop, Queue, rejected,
  resetQueue, resolved, starter, strategy, tag, then, upon, type Deferred, type Sized, type Sizer,
} from "./common";
import type { QueuingStrategy, UnderlyingSink } from "./types";
import { cancelStream, extensions, ReadableStream, ReadableStreamDefaultReader, readDefault, INTERNAL } from "./readable";

/** Marks the end of the queue. */
const CLOSE = {};

type Abort = Deferred & { reason: unknown; erroring: boolean };

export class WritableStream<W = any> {
  _state: "writable" | "erroring" | "errored" | "closed" = "writable";
  _error: unknown = undefined;
  _writer: WritableStreamDefaultWriter | undefined = undefined;
  declare _controller: WritableStreamDefaultController;
  _writes = new Queue<Deferred>();
  _inFlightWrite: Deferred | undefined = undefined;
  _closeRequest: Deferred | undefined = undefined;
  _inFlightClose: Deferred | undefined = undefined;
  _abortRequest: Abort | undefined = undefined;
  _backpressure = false;

  constructor(underlyingSink?: UnderlyingSink<W, WritableStreamDefaultController>, queuingStrategy?: QueuingStrategy<W>) {
    if ((underlyingSink as unknown) === INTERNAL) return;
    const sizing = strategy(queuingStrategy);
    const sink = dictionary(underlyingSink, "underlyingSink");
    if (underlyingSink === null) throw new TypeError("underlyingSink must be an object");
    const abort = method(sink, "abort");
    const close = method(sink, "close");
    const start = starter(sink);
    const type = sink.type;
    const write = method(sink, "write");
    if (type !== undefined) throw new RangeError("Unsupported stream type");
    const size = sizing.size();
    new WritableStreamDefaultController(this, start, write, close, abort, sizing.highWaterMark(1), size);
  }

  get locked() { return this._writer !== undefined; }
  abort(reason?: unknown): Promise<void> {
    if (this._writer) return rejected(new TypeError("Cannot abort a locked stream"));
    return abortStream(this, reason);
  }
  close(): Promise<void> {
    if (this._writer) return rejected(new TypeError("Cannot close a locked stream"));
    if (closing(this)) return rejected(new TypeError("The stream is already closing"));
    return closeStream(this);
  }
  getWriter(): WritableStreamDefaultWriter<W> { return new WritableStreamDefaultWriter(this); }
}
tag(WritableStream, "WritableStream");

export function createWritable(
  start: () => unknown, write: (chunk: any) => Promise<any>, close: () => Promise<any>,
  abort: (reason: unknown) => Promise<any>, highWaterMark: number, size: Sizer,
) {
  const stream = new WritableStream<any>(INTERNAL as any);
  new WritableStreamDefaultController(stream, start, write, close, abort, highWaterMark, size);
  return stream;
}

const closing = (stream: WritableStream) => stream._closeRequest !== undefined || stream._inFlightClose !== undefined;

function abortStream(stream: WritableStream, reason: unknown): Promise<any> {
  if (stream._state === "closed" || stream._state === "errored") return resolved();
  stream._controller._abort.abort(reason);
  // Aborting the signal runs the sink's listeners, which may have changed the state.
  const state = stream._state as WritableStream["_state"];
  if (state === "closed" || state === "errored") return resolved();
  if (stream._abortRequest) return stream._abortRequest.promise;
  const erroring = state === "erroring";
  if (erroring) reason = undefined;
  const request = deferred() as Abort;
  request.reason = reason;
  request.erroring = erroring;
  stream._abortRequest = request;
  if (!erroring) startErroring(stream, reason);
  return request.promise;
}

function closeStream(stream: WritableStream): Promise<any> {
  const state = stream._state;
  if (state === "closed" || state === "errored") return rejected(new TypeError(`Cannot close a ${state} stream`));
  const request = stream._closeRequest = deferred();
  const writer = stream._writer;
  if (writer && stream._backpressure && state === "writable") writer._ready.resolve();
  const controller = stream._controller;
  enqueueSized(controller, CLOSE, 0);
  controller._advance();
  return request.promise;
}

function startErroring(stream: WritableStream, reason: unknown) {
  stream._state = "erroring";
  stream._error = reason;
  const writer = stream._writer;
  if (writer) rejectReady(writer, reason);
  if (!stream._inFlightWrite && !stream._inFlightClose && stream._controller._started) finishErroring(stream);
}

function finishErroring(stream: WritableStream) {
  stream._state = "errored";
  resetQueue(stream._controller);
  const error = stream._error;
  for (const write of stream._writes.take()) write.reject(error);
  const request = stream._abortRequest;
  if (!request) return rejectClose(stream);
  stream._abortRequest = undefined;
  if (request.erroring) {
    request.reject(error);
    return rejectClose(stream);
  }
  const controller = stream._controller;
  const abort = controller._onAbort;
  const aborted = abort ? abort(request.reason) : resolved();
  controller[clear]();
  upon(aborted, () => {
    request.resolve();
    rejectClose(stream);
  }, reason => {
    request.reject(reason);
    rejectClose(stream);
  });
}

function rejectClose(stream: WritableStream) {
  if (stream._closeRequest) {
    stream._closeRequest.reject(stream._error);
    stream._closeRequest = undefined;
  }
  const writer = stream._writer;
  if (writer) {
    writer._closed.reject(stream._error);
    handled(writer._closed.promise);
  }
}

function dealWithRejection(stream: WritableStream, error: unknown) {
  if (stream._state === "writable") startErroring(stream, error);
  else finishErroring(stream);
}

function rejectReady(writer: WritableStreamDefaultWriter, error: unknown) {
  if (writer._ready.settled) writer._ready = failed(error);
  else {
    writer._ready.reject(error);
    handled(writer._ready.promise);
  }
}

function updateBackpressure(stream: WritableStream, backpressure: boolean) {
  const writer = stream._writer;
  if (writer && backpressure !== stream._backpressure) {
    if (backpressure) writer._ready = deferred();
    else writer._ready.resolve();
  }
  stream._backpressure = backpressure;
}

export class WritableStreamDefaultController {
  _queue = new Queue<Sized>();
  _total = 0;
  _started = false;
  _abort = new AbortController();
  declare _write: ((chunk: any) => Promise<any>) | undefined;
  declare _close: (() => Promise<any>) | undefined;
  declare _onAbort: ((reason: unknown) => Promise<any>) | undefined;
  declare _size: Sizer | undefined;

  constructor(
    public _stream: WritableStream, start: (controller: any) => unknown,
    write: ((chunk: any, controller: any) => Promise<any>) | undefined, close: (() => Promise<any>) | undefined,
    abort: ((reason: unknown) => Promise<any>) | undefined, public _highWaterMark: number, size: Sizer,
  ) {
    _stream._controller = this;
    this._write = write && (chunk => write(chunk, this));
    this._close = close;
    this._onAbort = abort;
    this._size = size;
    updateBackpressure(_stream, this._desired() <= 0);
    upon(resolved(start(this)), () => {
      this._started = true;
      this._advance();
    }, error => {
      this._started = true;
      dealWithRejection(_stream, error);
    });
  }
  get signal() { return this._abort.signal; }
  error(error?: unknown) {
    if (this._stream._state === "writable") this._error(error);
  }
  _error(error: unknown) {
    this[clear]();
    startErroring(this._stream, error);
  }
  _errorIfNeeded(error: unknown) {
    if (this._stream._state === "writable") this._error(error);
  }
  [clear]() {
    this._write = undefined;
    this._close = undefined;
    this._onAbort = undefined;
    this._size = undefined;
  }
  _desired() { return this._highWaterMark - this._total; }
  _chunkSize(chunk: unknown): number {
    if (!this._size) return 1;
    try { return this._size(chunk); }
    catch (error) {
      this._errorIfNeeded(error);
      return 1;
    }
  }
  _enqueue(chunk: unknown, size: number) {
    try { enqueueSized(this, chunk, size); }
    catch (error) {
      this._errorIfNeeded(error);
      return;
    }
    const stream = this._stream;
    if (!closing(stream) && stream._state === "writable") updateBackpressure(stream, this._desired() <= 0);
    this._advance();
  }
  _advance() {
    const stream = this._stream;
    if (!this._started || stream._inFlightWrite) return;
    if (stream._state === "erroring") return finishErroring(stream);
    if (!this._queue.length) return;
    const chunk = this._queue.peek().value;
    if (chunk === CLOSE) this._processClose();
    else this._processWrite(chunk);
  }
  _processClose() {
    const stream = this._stream;
    stream._inFlightClose = stream._closeRequest;
    stream._closeRequest = undefined;
    dequeueSized(this);
    const closed = this._close ? this._close() : resolved();
    this[clear]();
    upon(closed, () => {
      stream._inFlightClose!.resolve();
      stream._inFlightClose = undefined;
      if (stream._state === "erroring") {
        stream._error = undefined;
        stream._abortRequest?.resolve();
        stream._abortRequest = undefined;
      }
      stream._state = "closed";
      stream._writer?._closed.resolve();
    }, error => {
      stream._inFlightClose!.reject(error);
      stream._inFlightClose = undefined;
      stream._abortRequest?.reject(error);
      stream._abortRequest = undefined;
      dealWithRejection(stream, error);
    });
  }
  _processWrite(chunk: unknown) {
    const stream = this._stream;
    stream._inFlightWrite = stream._writes.shift();
    upon(this._write ? this._write(chunk) : resolved(), () => {
      stream._inFlightWrite!.resolve();
      stream._inFlightWrite = undefined;
      const state = stream._state;
      dequeueSized(this);
      if (!closing(stream) && state === "writable") updateBackpressure(stream, this._desired() <= 0);
      this._advance();
    }, error => {
      if (stream._state === "writable") this[clear]();
      stream._inFlightWrite!.reject(error);
      stream._inFlightWrite = undefined;
      dealWithRejection(stream, error);
    });
  }
}
tag(WritableStreamDefaultController, "WritableStreamDefaultController");

export class WritableStreamDefaultWriter<W = any> {
  declare _ready: Deferred;
  declare _closed: Deferred;
  _stream: WritableStream | undefined;

  constructor(stream: WritableStream<W>) {
    if (!(stream instanceof WritableStream)) throw new TypeError("Expected a WritableStream");
    if (stream._writer) throw new TypeError("The stream is already locked to a writer");
    this._stream = stream;
    stream._writer = this;
    const state = stream._state;
    if (state === "writable" && !closing(stream) && stream._backpressure) this._ready = deferred();
    else if (state === "erroring") this._ready = failed(stream._error);
    else if (state === "errored") this._ready = failed(stream._error);
    else {
      this._ready = deferred();
      this._ready.resolve();
    }
    if (state === "errored") this._closed = failed(stream._error);
    else {
      this._closed = deferred();
      if (state === "closed") this._closed.resolve();
    }
  }
  get closed(): Promise<void> { return this._closed.promise; }
  get ready(): Promise<void> { return this._ready.promise; }
  get desiredSize(): number | null {
    const stream = this._stream;
    if (!stream) throw new TypeError("The writer has been released");
    const state = stream._state;
    return state === "errored" || state === "erroring" ? null : state === "closed" ? 0 : stream._controller._desired();
  }
  abort(reason?: unknown): Promise<void> {
    if (!this._stream) return rejected(new TypeError("The writer has been released"));
    return abortStream(this._stream, reason);
  }
  close(): Promise<void> {
    const stream = this._stream;
    if (!stream) return rejected(new TypeError("The writer has been released"));
    if (closing(stream)) return rejected(new TypeError("The stream is already closing"));
    return closeStream(stream);
  }
  releaseLock() {
    const stream = this._stream;
    if (!stream) return;
    const released = new TypeError("The writer was released");
    rejectReady(this, released);
    if (this._closed.settled) this._closed = failed(released);
    else {
      this._closed.reject(released);
      handled(this._closed.promise);
    }
    stream._writer = undefined;
    this._stream = undefined;
  }
  write(chunk?: W): Promise<void> {
    const stream = this._stream;
    if (!stream) return rejected(new TypeError("The writer has been released"));
    const controller = stream._controller;
    const size = controller._chunkSize(chunk);
    if (stream !== this._stream) return rejected(new TypeError("The writer has been released"));
    const state = stream._state;
    if (state === "errored") return rejected(stream._error);
    if (closing(stream) || state === "closed") return rejected(new TypeError("The stream is closing or closed"));
    if (state === "erroring") return rejected(stream._error);
    const request = deferred();
    stream._writes.push(request);
    controller._enqueue(chunk, size);
    return request.promise;
  }
}
tag(WritableStreamDefaultWriter, "WritableStreamDefaultWriter");

function pipe(source: ReadableStream<any>, destination: WritableStream, preventClose: boolean, preventAbort: boolean, preventCancel: boolean, signal: AbortSignal | undefined): Promise<void> {
  const reader = new ReadableStreamDefaultReader(source);
  const writer = new WritableStreamDefaultWriter(destination);
  source._disturbed = true;
  let shuttingDown = false;
  let current: Promise<any> = resolved();
  const result = deferred();
  let abort: (() => void) | undefined;

  const finish = (failure?: { error: unknown }) => {
    writer.releaseLock();
    reader.releaseLock();
    if (abort) signal!.removeEventListener("abort", abort);
    if (failure) result.reject(failure.error);
    else result.resolve();
  };
  // Every chunk that was read must be written before the pipe ends.
  const written = (): Promise<any> => {
    const before = current;
    return then(current, () => before !== current ? written() : undefined);
  };
  const shutdown = (action?: () => Promise<any>, failure?: { error: unknown }) => {
    if (shuttingDown) return;
    shuttingDown = true;
    const act = () => {
      if (!action) return finish(failure);
      upon(action(), () => finish(failure), error => finish({ error }));
    };
    if (destination._state === "writable" && !closing(destination)) upon(written(), act);
    else act();
  };

  if (signal) {
    abort = () => {
      const error = signal.reason !== undefined ? signal.reason : new DOMException("Aborted", "AbortError");
      shutdown(() => {
        const actions: Promise<any>[] = [];
        if (!preventAbort) actions.push(destination._state === "writable" ? abortStream(destination, error) : resolved());
        if (!preventCancel) actions.push(source._state === "readable" ? cancelStream(source, error) : resolved());
        return Promise.all(actions);
      }, { error });
    };
    if (signal.aborted) {
      abort();
      return result.promise;
    }
    signal.addEventListener("abort", abort);
  }

  const step = (): Promise<boolean> => {
    if (shuttingDown) return resolved(true);
    return then(writer._ready.promise, () => new Promise((resolve, reject) => readDefault(reader, {
      chunk: chunk => {
        current = then(writer.write(chunk), undefined, noop);
        resolve(false);
      },
      close: () => resolve(true),
      error: reject,
    })));
  };
  const loop = new Promise<void>((resolve, reject) => {
    const next = (done: boolean) => {
      if (done) resolve();
      else then(step(), next, reject);
    };
    next(false);
  });

  const errored = (stream: ReadableStream<any> | WritableStream, closed: Promise<any>, run: (error: unknown) => void) => {
    if (stream._state === "errored") run(stream._error);
    else then(closed, undefined, run);
  };
  errored(source, reader._closed.promise, error => {
    if (!preventAbort) shutdown(() => abortStream(destination, error), { error });
    else shutdown(undefined, { error });
  });
  errored(destination, writer._closed.promise, error => {
    if (!preventCancel) shutdown(() => cancelStream(source, error), { error });
    else shutdown(undefined, { error });
  });
  const sourceClosed = () => {
    if (!preventClose) {
      shutdown(() => {
        if (closing(destination) || destination._state === "closed") return resolved();
        if (destination._state === "errored") return rejected(destination._error);
        return closeStream(destination);
      });
    } else shutdown();
  };
  if (source._state === "closed") sourceClosed();
  else handled(then(reader._closed.promise, sourceClosed));
  if (closing(destination) || destination._state === "closed") {
    const error = new TypeError("The destination closed before all data could be piped to it");
    if (!preventCancel) shutdown(() => cancelStream(source, error), { error });
    else shutdown(undefined, { error });
  }
  handled(loop);
  return result.promise;
}

function pipeOptions(value: unknown) {
  const options = dictionary(value, "options");
  const preventAbort = Boolean(options.preventAbort);
  const preventCancel = Boolean(options.preventCancel);
  const preventClose = Boolean(options.preventClose);
  const signal = options.signal;
  // Reading `aborted` fails on an object which only inherits from AbortSignal.
  if (signal !== undefined && !(signal instanceof AbortSignal && typeof signal.aborted === "boolean")) throw new TypeError("signal must be an AbortSignal");
  return { preventAbort, preventCancel, preventClose, signal: signal as AbortSignal | undefined };
}

// An object which only inherits from a stream class has no controller.
const isWritable = (value: unknown): value is WritableStream => value instanceof WritableStream && value._controller !== undefined;

extensions.pipeTo = (source, destination, options) => {
  if (!source._controller) return rejected(new TypeError("Not a ReadableStream"));
  if (!isWritable(destination)) return rejected(new TypeError("The destination is not a WritableStream"));
  let read: ReturnType<typeof pipeOptions>;
  try { read = pipeOptions(options); } catch (error) { return rejected(error); }
  if (source._reader) return rejected(new TypeError("Cannot pipe a locked stream"));
  if (destination._writer) return rejected(new TypeError("Cannot pipe to a locked stream"));
  return pipe(source, destination, read.preventClose, read.preventAbort, read.preventCancel, read.signal);
};
extensions.pipeThrough = (source, transform, options) => {
  if (!source._controller) throw new TypeError("Not a ReadableStream");
  if (transform === null || typeof transform !== "object") throw new TypeError("Expected a pair of streams");
  const readable = transform.readable;
  if (!(readable instanceof ReadableStream) || !readable._controller) throw new TypeError("readable is not a ReadableStream");
  const writable = transform.writable;
  if (!isWritable(writable)) throw new TypeError("writable is not a WritableStream");
  const read = pipeOptions(options);
  if (source._reader) throw new TypeError("Cannot pipe a locked stream");
  if (writable._writer) throw new TypeError("Cannot pipe to a locked stream");
  handled(pipe(source, writable, read.preventClose, read.preventAbort, read.preventCancel, read.signal));
  return readable;
};
