// ReadableStream with default readers. Byte streams and piping are added by their own modules,
// which a release leaves out unless the app can reach them.
import {
  clear, deferred, dequeueSized, dictionary, enqueueSized, failed, handled, isObject, later, method, noop, Queue,
  rejected, resetQueue, resolved, starter, strategy, tag, then, upon, type Deferred, type Sized, type Sizer,
} from "./common";
import type { PipeOptions, QueuingStrategy, ReadResult, TransformPair, UnderlyingByteSource, UnderlyingSource } from "./types";
import type { ReadableByteStreamController, ReadableStreamBYOBReader } from "./bytes";
import type { WritableStream } from "./writable";

export type ReadRequest = { chunk: (chunk: any) => void; close: (chunk?: any) => void; error: (error: unknown) => void };

/** What the other modules add. */
export const extensions: {
  bytes?: (stream: ReadableStream<any>, source: any, sizing: ReturnType<typeof strategy>) => void;
  byobReader?: (stream: ReadableStream<any>) => any;
  pipeTo?: (source: ReadableStream<any>, destination: any, options: any) => Promise<void>;
  pipeThrough?: (source: ReadableStream<any>, transform: any, options: any) => any;
} = {};

export const pullSteps = Symbol(), cancelSteps = Symbol(), releaseSteps = Symbol(), teeSteps = Symbol();
export interface Controller {
  [pullSteps](request: ReadRequest): void;
  [cancelSteps](reason: unknown): Promise<any>;
  [releaseSteps](): void;
  [teeSteps](): [ReadableStream<any>, ReadableStream<any>];
}

export class ReadableStream<R = any> {
  _state: "readable" | "closed" | "errored" = "readable";
  _reader: Reader | undefined = undefined;
  _error: unknown = undefined;
  _disturbed = false;
  declare _controller: Controller;

  constructor(underlyingSource: UnderlyingByteSource<ReadableByteStreamController>, queuingStrategy?: { highWaterMark?: number });
  constructor(underlyingSource?: UnderlyingSource<R, ReadableStreamDefaultController<R>>, queuingStrategy?: QueuingStrategy<R>);
  constructor(underlyingSource?: any, queuingStrategy?: QueuingStrategy<any>) {
    if ((underlyingSource as unknown) === INTERNAL) return;
    const sizing = strategy(queuingStrategy);
    const source = dictionary(underlyingSource, "underlyingSource");
    if (underlyingSource === null) throw new TypeError("underlyingSource must be an object");
    const type = source.type;
    if (type !== undefined) {
      if (`${type}` !== "bytes" || !extensions.bytes) throw new TypeError("Unsupported stream type");
      extensions.bytes(this, source, sizing);
      return;
    }
    const size = sizing.size();
    const highWaterMark = sizing.highWaterMark(1);
    const cancel = method(source, "cancel");
    const pull = method(source, "pull");
    const start = starter(source);
    new ReadableStreamDefaultController(this, start, pull, cancel, highWaterMark, size);
  }

  get locked() { return this._reader !== undefined; }
  cancel(reason?: unknown): Promise<void> {
    if (this._reader) return rejected(new TypeError("Cannot cancel a locked stream"));
    return cancelStream(this, reason);
  }
  getReader(): ReadableStreamDefaultReader<R>;
  getReader(options: { mode: "byob" }): ReadableStreamBYOBReader;
  getReader(options?: { mode?: undefined }): ReadableStreamDefaultReader<R>;
  getReader(options?: { mode?: "byob" }): any {
    const mode = dictionary(options, "options").mode;
    if (mode === undefined) return new ReadableStreamDefaultReader(this);
    if (`${mode}` !== "byob" || !extensions.byobReader) throw new TypeError("Unsupported reader mode");
    return extensions.byobReader(this);
  }
  tee(): [ReadableStream<R>, ReadableStream<R>] { return this._controller[teeSteps](); }
  pipeTo(destination: WritableStream<R>, options?: PipeOptions): Promise<void> {
    if (!extensions.pipeTo) return rejected(new TypeError("The destination is not a WritableStream"));
    return extensions.pipeTo(this, destination, options);
  }
  pipeThrough<T extends ReadableStream<any>>(transform: TransformPair<WritableStream<R>, T>, options?: PipeOptions): T {
    if (!extensions.pipeThrough) throw new TypeError("The transform is not a pair of streams");
    return extensions.pipeThrough(this, transform, options);
  }
  values(options?: { preventCancel?: boolean }): AsyncIterableIterator<R> {
    const preventCancel = Boolean(dictionary(options, "options").preventCancel);
    return new StreamIterator(new ReadableStreamDefaultReader(this), preventCancel) as unknown as AsyncIterableIterator<R>;
  }
  static from<T>(iterable: Iterable<T | PromiseLike<T>> | AsyncIterable<T>): ReadableStream<T> { return from(iterable); }
}
export interface ReadableStream<R = any> {
  [Symbol.asyncIterator](options?: { preventCancel?: boolean }): AsyncIterableIterator<R>;
}
Object.defineProperty(ReadableStream.prototype, Symbol.asyncIterator, {
  value: ReadableStream.prototype.values, writable: true, configurable: true,
});
tag(ReadableStream, "ReadableStream");

export const INTERNAL = Symbol();
/** A stream whose controller the caller sets up. */
export const emptyStream = () => new ReadableStream<any>(INTERNAL as any);

export function createReadable(start: () => unknown, pull: () => Promise<any>, cancel: (reason: unknown) => Promise<any>, highWaterMark = 1, size: Sizer = () => 1) {
  const stream = emptyStream();
  new ReadableStreamDefaultController(stream, start, pull, cancel, highWaterMark, size);
  return stream;
}

export function cancelStream(stream: ReadableStream<any>, reason: unknown): Promise<any> {
  stream._disturbed = true;
  if (stream._state === "closed") return resolved();
  if (stream._state === "errored") return rejected(stream._error);
  closeStream(stream);
  // A pending BYOB read learns that no bytes will follow.
  const reader = stream._reader;
  if (reader?._byob) for (const request of reader._requests.take()) request.close(undefined);
  return then(stream._controller[cancelSteps](reason), noop);
}
export function closeStream(stream: ReadableStream<any>) {
  stream._state = "closed";
  const reader = stream._reader;
  if (!reader) return;
  reader._closed.resolve();
  if (!reader._byob) for (const request of reader._requests.take()) request.close();
}
export function errorStream(stream: ReadableStream<any>, error: unknown) {
  stream._state = "errored";
  stream._error = error;
  const reader = stream._reader;
  if (!reader) return;
  reader._closed.reject(error);
  handled(reader._closed.promise);
  for (const request of reader._requests.take()) request.error(error);
}

export class Reader {
  _stream: ReadableStream<any> | undefined;
  _requests = new Queue<ReadRequest>();
  _closed: Deferred;
  declare _byob: boolean;
  constructor(stream: ReadableStream<any>) {
    if (!(stream instanceof ReadableStream)) throw new TypeError("Expected a ReadableStream");
    if (stream._reader) throw new TypeError("The stream is already locked to a reader");
    this._stream = stream;
    stream._reader = this;
    if (stream._state === "errored") this._closed = failed(stream._error);
    else {
      this._closed = deferred();
      if (stream._state === "closed") this._closed.resolve();
    }
  }
  get closed(): Promise<void> { return this._closed.promise; }
  cancel(reason?: unknown): Promise<void> {
    if (!this._stream) return rejected(new TypeError("The reader has been released"));
    return cancelStream(this._stream, reason);
  }
  releaseLock() { releaseReader(this); }
}

// Streams' own steps do not call methods which an app may have replaced.
export function releaseReader(reader: Reader) {
  const stream = reader._stream;
  if (!stream) return;
  const released = new TypeError("The reader was released");
  if (stream._state === "readable") {
    reader._closed.reject(released);
    handled(reader._closed.promise);
  } else reader._closed = failed(released);
  stream._controller[releaseSteps]();
  stream._reader = undefined;
  reader._stream = undefined;
  for (const request of reader._requests.take()) request.error(new TypeError("The reader was released"));
}

export class ReadableStreamDefaultReader<R = any> extends Reader {
  read(): Promise<ReadResult<R>> {
    if (!this._stream) return rejected(new TypeError("The reader has been released"));
    return new Promise((resolve, reject) => readDefault(this, {
      chunk: value => resolve({ value, done: false }),
      close: () => resolve({ value: undefined, done: true }),
      error: reject,
    }));
  }
}
tag(ReadableStreamDefaultReader, "ReadableStreamDefaultReader");

export function readDefault(reader: Reader, request: ReadRequest) {
  const stream = reader._stream!;
  stream._disturbed = true;
  if (stream._state === "closed") request.close();
  else if (stream._state === "errored") request.error(stream._error);
  else stream._controller[pullSteps](request);
}

/** The pull bookkeeping which both kinds of controller share. */
export abstract class Puller {
  declare _stream: ReadableStream<any>;
  _started = false;
  _closing = false;
  _pulling = false;
  _again = false;
  declare _source: (() => Promise<any>) | undefined;
  declare _onCancel: ((reason: unknown) => Promise<any>) | undefined;
  declare _highWaterMark: number;
  _total = 0;

  _canClose() { return !this._closing && this._stream._state === "readable"; }
  abstract get desiredSize(): number | null;
  _wanted(): number | null {
    const state = this._stream._state;
    return state === "errored" ? null : state === "closed" ? 0 : this._highWaterMark - this._total;
  }
  _shouldPull() {
    if (!this._canClose() || !this._started) return false;
    const reader = this._stream._reader;
    return Boolean(reader && reader._requests.length > 0) || this.desiredSize! > 0;
  }
  _pullIfNeeded() {
    if (!this._shouldPull()) return;
    if (this._pulling) {
      this._again = true;
      return;
    }
    this._pulling = true;
    upon(this._source ? this._source() : resolved(), () => {
      this._pulling = false;
      if (this._again) {
        this._again = false;
        this._pullIfNeeded();
      }
    }, error => this.error(error));
  }
  _begin(controller: unknown, start: (controller: any) => unknown) {
    upon(resolved(start(controller)), () => {
      this._started = true;
      this._pullIfNeeded();
    }, error => this.error(error));
  }
  _finish(reason: unknown): Promise<any> {
    const cancel = this._onCancel;
    this[clear]();
    return cancel ? cancel(reason) : resolved();
  }
  [clear]() {
    this._source = undefined;
    this._onCancel = undefined;
  }
  abstract error(error?: unknown): void;
}

export class ReadableStreamDefaultController<R = any> extends Puller implements Controller {
  _queue = new Queue<Sized>();
  declare _size: Sizer | undefined;
  constructor(
    stream: ReadableStream<R>, start: (controller: any) => unknown,
    pull: ((controller: any) => Promise<any>) | undefined, cancel: ((reason: unknown) => Promise<any>) | undefined,
    highWaterMark: number, size: Sizer,
  ) {
    super();
    this._stream = stream;
    stream._controller = this;
    this._source = pull && (() => pull(this));
    this._onCancel = cancel;
    this._highWaterMark = highWaterMark;
    this._size = size;
    this._begin(this, start);
  }
  get desiredSize() { return this._wanted(); }
  [clear]() {
    super[clear]();
    this._size = undefined;
  }
  close() {
    if (!this._canClose()) throw new TypeError("The stream cannot be closed");
    this._closing = true;
    if (!this._queue.length) {
      this[clear]();
      closeStream(this._stream);
    }
  }
  enqueue(chunk?: R) {
    if (!this._canClose()) throw new TypeError("The stream does not accept chunks");
    const reader = this._stream._reader;
    if (reader && reader._requests.length > 0) reader._requests.shift().chunk(chunk);
    else {
      try { enqueueSized(this, chunk, this._size!(chunk)); }
      catch (error) {
        this.error(error);
        throw error;
      }
    }
    this._pullIfNeeded();
  }
  error(error?: unknown) {
    if (this._stream._state !== "readable") return;
    resetQueue(this);
    this[clear]();
    errorStream(this._stream, error);
  }
  [pullSteps](request: ReadRequest) {
    if (this._queue.length) {
      const chunk = dequeueSized(this);
      if (this._closing && !this._queue.length) {
        this[clear]();
        closeStream(this._stream);
      } else this._pullIfNeeded();
      request.chunk(chunk);
    } else {
      this._stream._reader!._requests.push(request);
      this._pullIfNeeded();
    }
  }
  [cancelSteps](reason: unknown) {
    resetQueue(this);
    return this._finish(reason);
  }
  [releaseSteps]() {}
  [teeSteps](): [ReadableStream<any>, ReadableStream<any>] {
    const reader = new ReadableStreamDefaultReader(this._stream);
    const branches: ReadableStream<any>[] = [];
    const canceled = [false, false], reasons: unknown[] = [];
    let reading = false, again = false;
    const cancelled = deferred();
    const each = (run: (controller: ReadableStreamDefaultController) => void) => {
      for (let index = 0; index < 2; index++) if (!canceled[index]) run(branches[index]._controller as ReadableStreamDefaultController);
    };
    const pull = () => {
      if (reading) {
        again = true;
        return resolved();
      }
      reading = true;
      readDefault(reader, {
        chunk: chunk => later(() => {
          again = false;
          each(controller => { if (controller._canClose()) controller.enqueue(chunk); });
          reading = false;
          if (again) void pull();
        }),
        close: () => {
          reading = false;
          each(controller => { if (controller._canClose()) controller.close(); });
          if (!canceled[0] || !canceled[1]) cancelled.resolve();
        },
        error: () => { reading = false; },
      });
      return resolved();
    };
    for (let index = 0; index < 2; index++) {
      branches.push(createReadable(noop, pull, reason => {
        canceled[index] = true;
        reasons[index] = reason;
        if (canceled[1 - index]) cancelled.resolve(cancelStream(this._stream, [reasons[0], reasons[1]]));
        return cancelled.promise;
      }));
    }
    upon(reader._closed.promise, noop, error => {
      for (let index = 0; index < 2; index++) (branches[index]._controller as ReadableStreamDefaultController).error(error);
      if (!canceled[0] || !canceled[1]) cancelled.resolve();
    });
    return [branches[0], branches[1]];
  }
}
tag(ReadableStreamDefaultController, "ReadableStreamDefaultController");

class StreamIterator {
  _ongoing: Promise<any> | undefined;
  _done = false;
  constructor(public _reader: ReadableStreamDefaultReader, public _preventCancel: boolean) {}
  _chain(steps: () => Promise<any>): Promise<any> {
    return this._ongoing = this._ongoing ? then(this._ongoing, steps, steps) : steps();
  }
  _end() {
    this._ongoing = undefined;
    this._done = true;
    releaseReader(this._reader);
  }
  next() {
    return this._chain(() => {
      if (this._done) return resolved({ value: undefined, done: true });
      return new Promise((resolve, reject) => readDefault(this._reader, {
        chunk: value => {
          this._ongoing = undefined;
          later(() => resolve({ value, done: false }));
        },
        close: () => {
          this._end();
          resolve({ value: undefined, done: true });
        },
        error: error => {
          this._end();
          reject(error);
        },
      }));
    });
  }
  return(value?: unknown) {
    return this._chain(() => {
      if (this._done) return resolved({ value, done: true });
      this._done = true;
      const cancelled = this._preventCancel ? resolved() : cancelStream(this._reader._stream!, value);
      releaseReader(this._reader);
      return then(cancelled, () => ({ value, done: true }));
    });
  }
}
// So that iterators are async iterables, as the built-in ones are.
Object.setPrototypeOf(StreamIterator.prototype, Object.getPrototypeOf(Object.getPrototypeOf(async function* () {}).prototype));

function from(input: any): ReadableStream<any> {
  let next: () => Promise<any>, cancel: (reason: unknown) => Promise<any>;
  if (isObject(input) && typeof (input as any).getReader === "function") {
    const reader = (input as any).getReader();
    next = () => resolved(reader.read());
    cancel = reason => resolved(reader.cancel(reason));
  } else {
    const iterator = asyncIterator(input);
    const step = iterator.next;
    next = () => {
      try { return resolved(Reflect.apply(step, iterator, [])); } catch (error) { return rejected(error); }
    };
    cancel = reason => {
      try {
        const finish = iterator.return;
        if (finish === undefined || finish === null) return resolved();
        return then(resolved(Reflect.apply(finish, iterator, [reason])), result => {
          if (!isObject(result)) throw new TypeError("The iterator's return() must fulfil with an object");
        });
      } catch (error) { return rejected(error); }
    };
  }
  const stream: ReadableStream<any> = createReadable(noop, () => then(next(), result => {
    if (!isObject(result)) throw new TypeError("The iterator's next() must fulfil with an object");
    const controller = stream._controller as ReadableStreamDefaultController;
    if ((result as any).done) controller.close();
    else controller.enqueue((result as any).value);
  }), cancel, 0);
  return stream;
}

function asyncIterator(input: any): any {
  if (input === undefined || input === null) throw new TypeError("Expected an iterable");
  const method = input[Symbol.asyncIterator];
  if (method !== undefined && method !== null) {
    const iterator = Reflect.apply(method, input, []);
    if (!isObject(iterator)) throw new TypeError("The iterator must be an object");
    return iterator;
  }
  const iterator = Reflect.apply(input[Symbol.iterator], input, []);
  if (!isObject(iterator)) throw new TypeError("The iterator must be an object");
  // A synchronous iterator's values may be promises.
  const wrap = (result: any) => {
    if (!isObject(result)) throw new TypeError("The iterator result must be an object");
    const done = Boolean((result as any).done);
    return then(Promise.resolve((result as any).value), value => ({ value, done }));
  };
  const step = (iterator as any).next;
  return {
    next() {
      try { return wrap(Reflect.apply(step, iterator, [])); } catch (error) { return rejected(error); }
    },
    return(value: unknown) {
      try {
        const finish = (iterator as any).return;
        if (finish === undefined || finish === null) return resolved({ done: true, value });
        return wrap(Reflect.apply(finish, iterator, [value]));
      } catch (error) { return rejected(error); }
    },
  };
}
