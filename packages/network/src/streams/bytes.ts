// Readable byte streams and BYOB readers. https://streams.spec.whatwg.org/#rbs-controller-class
import { clear, deferred, later, method, noop, Queue, rejected, resetQueue, resolved, starter, strategy, tag, upon } from "./common";
import {
  cancelStream, closeStream, emptyStream, errorStream, extensions, Puller, Reader, readDefault, ReadableStream,
  ReadableStreamDefaultReader, releaseReader, cancelSteps, pullSteps, releaseSteps, teeSteps, type Controller, type ReadRequest,
} from "./readable";

type ViewType = { new(buffer: ArrayBufferLike, byteOffset?: number, length?: number): ArrayBufferView; BYTES_PER_ELEMENT?: number };
type Chunk = { buffer: ArrayBuffer; byteOffset: number; byteLength: number };
type PullInto = Chunk & {
  bufferByteLength: number; bytesFilled: number; minimumFill: number; elementSize: number;
  view: ViewType; reader: "default" | "byob" | "none";
};
type ReadIntoRequest = { chunk: (view: any) => void; close: (view: any) => void; error: (error: unknown) => void };

/** Moves the bytes to a new buffer, detaching the caller's. */
const transfer = (buffer: ArrayBuffer): ArrayBuffer => {
  if ((buffer as any).detached) throw new TypeError("The buffer is detached");
  return (buffer as any).transfer();
};
const emptyView = (view: ArrayBufferView, buffer = view.buffer as ArrayBuffer) =>
  new (view.constructor as ViewType)(buffer, view.byteOffset, 0);

function checkView(view: unknown): asserts view is ArrayBufferView {
  if (!ArrayBuffer.isView(view)) throw new TypeError("Expected a view of an ArrayBuffer");
  if (view.byteLength === 0 && !(view.buffer as any).detached) throw new TypeError("The view is empty");
  if (view.buffer.byteLength === 0) throw new TypeError("The view's buffer is empty or detached");
}

export class ReadableStreamBYOBRequest {
  _controller: ReadableByteStreamController | undefined;
  _view: Uint8Array | null;
  constructor(controller: ReadableByteStreamController, view: Uint8Array) {
    this._controller = controller;
    this._view = view;
  }
  get view() { return this._view; }
  respond(bytesWritten: number) {
    if (arguments.length < 1) throw new TypeError("respond requires the number of bytes written");
    bytesWritten = Number(bytesWritten);
    if (!(bytesWritten >= 0) || bytesWritten === Infinity) throw new TypeError("Invalid number of bytes");
    bytesWritten = Math.trunc(bytesWritten);
    const controller = this._controller;
    if (!controller) throw new TypeError("This BYOB request has been invalidated");
    if ((this._view!.buffer as any).detached) throw new TypeError("The view's buffer is detached");
    controller._respond(bytesWritten);
  }
  respondWithNewView(view: ArrayBufferView) {
    if (!ArrayBuffer.isView(view)) throw new TypeError("Expected a view of an ArrayBuffer");
    const controller = this._controller;
    if (!controller) throw new TypeError("This BYOB request has been invalidated");
    if ((view.buffer as any).detached) throw new TypeError("The view's buffer is detached");
    controller._respondWithNewView(view);
  }
}
tag(ReadableStreamBYOBRequest, "ReadableStreamBYOBRequest");

export class ReadableByteStreamController extends Puller implements Controller {
  _queue = new Queue<Chunk>();
  _pending: PullInto[] = [];
  _byobRequest: ReadableStreamBYOBRequest | null = null;
  declare _autoAllocate: number | undefined;

  constructor(
    stream: ReadableStream<any>, start: (controller: any) => unknown,
    pull: ((controller: any) => Promise<any>) | undefined, cancel: ((reason: unknown) => Promise<any>) | undefined,
    highWaterMark: number, autoAllocate: number | undefined,
  ) {
    super();
    this._stream = stream;
    stream._controller = this;
    this._source = pull && (() => pull(this));
    this._onCancel = cancel;
    this._highWaterMark = highWaterMark;
    this._autoAllocate = autoAllocate;
    this._begin(this, start);
  }
  get desiredSize() { return this._wanted(); }
  get byobRequest() {
    if (!this._byobRequest && this._pending.length) {
      const first = this._pending[0];
      this._byobRequest = new ReadableStreamBYOBRequest(
        this, new Uint8Array(first.buffer, first.byteOffset + first.bytesFilled, first.byteLength - first.bytesFilled));
    }
    return this._byobRequest;
  }
  _invalidate() {
    const request = this._byobRequest;
    if (!request) return;
    request._controller = undefined;
    request._view = null;
    this._byobRequest = null;
  }
  _byobReader(): ReadableStreamBYOBReader | undefined {
    const reader = this._stream._reader;
    return reader?._byob ? reader as unknown as ReadableStreamBYOBReader : undefined;
  }
  _defaultRequests(): number {
    const reader = this._stream._reader;
    return reader && !reader._byob ? reader._requests.length : 0;
  }
  _intoRequests(): number { return this._byobReader()?._requests.length ?? 0; }
  _shouldPull() {
    if (!this._canClose() || !this._started) return false;
    return this._defaultRequests() > 0 || this._intoRequests() > 0 || this.desiredSize! > 0;
  }
  close() {
    if (this._closing) throw new TypeError("The stream is already closing");
    if (this._stream._state !== "readable") throw new TypeError("The stream is not readable");
    if (this._total > 0) {
      this._closing = true;
      return;
    }
    const first = this._pending[0];
    if (first && first.bytesFilled % first.elementSize !== 0) {
      const error = new TypeError("Insufficient bytes to fill elements");
      this.error(error);
      throw error;
    }
    this[clear]();
    closeStream(this._stream);
  }
  enqueue(chunk: ArrayBufferView) {
    checkView(chunk);
    if (this._closing) throw new TypeError("The stream is closing");
    if (this._stream._state !== "readable") throw new TypeError("The stream is not readable");
    const byteOffset = chunk.byteOffset, byteLength = chunk.byteLength;
    const buffer = transfer(chunk.buffer as ArrayBuffer);
    const first = this._pending[0];
    if (first) {
      if ((first.buffer as any).detached) throw new TypeError("The BYOB request's buffer is detached");
      this._invalidate();
      first.buffer = transfer(first.buffer);
      if (first.reader === "none") this._enqueueDetached(first);
    }
    const reader = this._stream._reader;
    if (reader && !reader._byob) {
      // Fills the reads which the queue can serve first.
      while (reader._requests.length > 0 && this._total > 0) this._fill(reader._requests.shift());
      if (!reader._requests.length) this._push(buffer, byteOffset, byteLength);
      else {
        if (this._pending.length) this._shift();
        reader._requests.shift().chunk(new Uint8Array(buffer, byteOffset, byteLength));
      }
    } else if (reader) {
      this._push(buffer, byteOffset, byteLength);
      this._commit(this._process());
    } else this._push(buffer, byteOffset, byteLength);
    this._pullIfNeeded();
  }
  error(error?: unknown) {
    if (this._stream._state !== "readable") return;
    this._invalidate();
    this._pending = [];
    resetQueue(this as any);
    this[clear]();
    errorStream(this._stream, error);
  }
  _push(buffer: ArrayBuffer, byteOffset: number, byteLength: number) {
    this._queue.push({ buffer, byteOffset, byteLength });
    this._total += byteLength;
  }
  _pushCopy(buffer: ArrayBuffer, byteOffset: number, byteLength: number) {
    let copy: ArrayBuffer;
    try { copy = buffer.slice(byteOffset, byteOffset + byteLength); }
    catch (error) {
      this.error(error);
      throw error;
    }
    this._push(copy, 0, byteLength);
  }
  _enqueueDetached(into: PullInto) {
    if (into.bytesFilled > 0) this._pushCopy(into.buffer, into.byteOffset, into.bytesFilled);
    this._shift();
  }
  _shift() { return this._pending.shift()!; }
  _drained() {
    if (this._total === 0 && this._closing) {
      this[clear]();
      closeStream(this._stream);
    } else this._pullIfNeeded();
  }
  _fill(request: ReadRequest) {
    const chunk = this._queue.shift();
    this._total -= chunk.byteLength;
    this._drained();
    request.chunk(new Uint8Array(chunk.buffer, chunk.byteOffset, chunk.byteLength));
  }
  /** Copies queued bytes into a pending read. True when the read has its minimum. */
  _fillFromQueue(into: PullInto): boolean {
    let remaining = Math.min(this._total, into.byteLength - into.bytesFilled);
    const filled = into.bytesFilled + remaining;
    let ready = false;
    const whole = filled - filled % into.elementSize;
    if (whole >= into.minimumFill) {
      remaining = whole - into.bytesFilled;
      ready = true;
    }
    while (remaining > 0) {
      const head = this._queue.peek();
      const count = Math.min(remaining, head.byteLength);
      new Uint8Array(into.buffer, into.byteOffset + into.bytesFilled, count).set(new Uint8Array(head.buffer, head.byteOffset, count));
      if (count === head.byteLength) this._queue.shift();
      else {
        head.byteOffset += count;
        head.byteLength -= count;
      }
      this._total -= count;
      into.bytesFilled += count;
      remaining -= count;
    }
    return ready;
  }
  _view(into: PullInto) {
    const buffer = transfer(into.buffer);
    return new into.view(buffer, into.byteOffset, into.bytesFilled / into.elementSize);
  }
  /** Removes the reads which the queue now satisfies. */
  _process(): PullInto[] {
    const ready: PullInto[] = [];
    while (this._pending.length && this._total > 0) {
      const into = this._pending[0];
      if (this._fillFromQueue(into)) {
        this._shift();
        ready.push(into);
      }
    }
    return ready;
  }
  _commit(ready: PullInto[] | PullInto) {
    for (const into of Array.isArray(ready) ? ready : [ready]) {
      const done = this._stream._state === "closed";
      const view = this._view(into);
      if (into.reader === "default") {
        const request = this._stream._reader!._requests.shift() as ReadRequest;
        if (done) request.close();
        else request.chunk(view);
      } else {
        const request = this._byobReader()!._requests.shift();
        if (done) request.close(view);
        else request.chunk(view);
      }
    }
  }
  [pullSteps](request: ReadRequest) {
    if (this._total > 0) return this._fill(request);
    const size = this._autoAllocate;
    if (size !== undefined) {
      let buffer: ArrayBuffer;
      try { buffer = new ArrayBuffer(size); } catch (error) { return request.error(error); }
      this._pending.push({
        buffer, bufferByteLength: size, byteOffset: 0, byteLength: size, bytesFilled: 0, minimumFill: 1,
        elementSize: 1, view: Uint8Array, reader: "default",
      });
    }
    this._stream._reader!._requests.push(request);
    this._pullIfNeeded();
  }
  _pullInto(view: ArrayBufferView, min: number, request: ReadIntoRequest) {
    const type = view.constructor as ViewType;
    const elementSize = type.BYTES_PER_ELEMENT ?? 1;
    const byteOffset = view.byteOffset, byteLength = view.byteLength;
    let buffer: ArrayBuffer;
    try { buffer = transfer(view.buffer as ArrayBuffer); } catch (error) { return request.error(error); }
    const into: PullInto = {
      buffer, bufferByteLength: buffer.byteLength, byteOffset, byteLength, bytesFilled: 0,
      minimumFill: min * elementSize, elementSize, view: type, reader: "byob",
    };
    const requests = this._byobReader()!._requests;
    if (this._pending.length) {
      this._pending.push(into);
      requests.push(request);
      return;
    }
    if (this._stream._state === "closed") return request.close(new type(into.buffer, byteOffset, 0));
    if (this._total > 0) {
      if (this._fillFromQueue(into)) {
        const filled = this._view(into);
        this._drained();
        return request.chunk(filled);
      }
      if (this._closing) {
        const error = new TypeError("Insufficient bytes to fill elements");
        this.error(error);
        return request.error(error);
      }
    }
    this._pending.push(into);
    requests.push(request);
    this._pullIfNeeded();
  }
  _respond(bytesWritten: number) {
    const first = this._pending[0];
    if (this._stream._state === "closed") {
      if (bytesWritten !== 0) throw new TypeError("A closed stream accepts no bytes");
    } else {
      if (bytesWritten === 0) throw new TypeError("bytesWritten must be above zero");
      if (first.bytesFilled + bytesWritten > first.byteLength) throw new RangeError("Too many bytes written");
    }
    first.buffer = transfer(first.buffer);
    this._responded(bytesWritten);
  }
  _respondWithNewView(view: ArrayBufferView) {
    const first = this._pending[0];
    if (this._stream._state === "closed") {
      if (view.byteLength !== 0) throw new TypeError("A closed stream accepts no bytes");
    } else if (view.byteLength === 0) throw new TypeError("The view must have bytes");
    if (first.byteOffset + first.bytesFilled !== view.byteOffset) throw new RangeError("The view starts elsewhere");
    if (first.bufferByteLength !== view.buffer.byteLength) throw new RangeError("The view's buffer has another size");
    if (first.bytesFilled + view.byteLength > first.byteLength) throw new RangeError("The view is too long");
    const byteLength = view.byteLength;
    first.buffer = transfer(view.buffer as ArrayBuffer);
    this._responded(byteLength);
  }
  _responded(bytesWritten: number) {
    const first = this._pending[0];
    this._invalidate();
    if (this._stream._state === "closed") {
      if (first.reader === "none") this._shift();
      if (this._byobReader()) {
        const count = this._intoRequests();
        const closed: PullInto[] = [];
        while (closed.length < count) closed.push(this._shift());
        this._commit(closed);
      }
    } else {
      first.bytesFilled += bytesWritten;
      if (first.reader === "none") {
        this._enqueueDetached(first);
        this._commit(this._process());
      } else if (first.bytesFilled >= first.minimumFill) {
        this._shift();
        const extra = first.bytesFilled % first.elementSize;
        if (extra > 0) this._pushCopy(first.buffer, first.byteOffset + first.bytesFilled - extra, extra);
        first.bytesFilled -= extra;
        const ready = this._process();
        this._commit(first);
        this._commit(ready);
      }
    }
    this._pullIfNeeded();
  }
  [cancelSteps](reason: unknown) {
    this._invalidate();
    this._pending = [];
    resetQueue(this as any);
    return this._finish(reason);
  }
  [releaseSteps]() {
    const first = this._pending[0];
    if (!first) return;
    first.reader = "none";
    this._pending = [first];
  }
  [teeSteps](): [ReadableStream<any>, ReadableStream<any>] { return tee(this._stream); }
}
tag(ReadableByteStreamController, "ReadableByteStreamController");

export class ReadableStreamBYOBReader extends Reader {
  declare _requests: any;
  constructor(stream: ReadableStream<any>) {
    if (!(stream instanceof ReadableStream)) throw new TypeError("Expected a ReadableStream");
    if (!(stream._controller instanceof ReadableByteStreamController)) throw new TypeError("BYOB readers need a byte stream");
    super(stream);
  }
  read<T extends ArrayBufferView>(view: T, options: { min?: number } = {}): Promise<{ done: boolean; value: T | undefined }> {
    if (!ArrayBuffer.isView(view)) return rejected(new TypeError("Expected a view of an ArrayBuffer"));
    if (view.byteLength === 0 || view.buffer.byteLength === 0 || (view.buffer as any).detached) {
      return rejected(new TypeError("The view or its buffer is empty or detached"));
    }
    let min: number;
    try {
      const given = options?.min;
      min = given === undefined ? 1 : Number(given);
      if (!(min >= 0) || min === Infinity) throw new TypeError("Invalid min");
      min = Math.trunc(min);
    } catch (error) { return rejected(error); }
    if (min === 0) return rejected(new TypeError("min must be above zero"));
    const length = view instanceof DataView ? view.byteLength : (view as any).length;
    if (min > length) return rejected(new RangeError("min is larger than the view"));
    if (!this._stream) return rejected(new TypeError("The reader has been released"));
    return new Promise((resolve, reject) => readInto(this, view, min, {
      chunk: value => resolve({ value, done: false }),
      close: value => resolve({ value, done: true }),
      error: reject,
    }));
  }
}
ReadableStreamBYOBReader.prototype._byob = true;
tag(ReadableStreamBYOBReader, "ReadableStreamBYOBReader");

function readInto(reader: ReadableStreamBYOBReader, view: ArrayBufferView, min: number, request: ReadIntoRequest) {
  const stream = reader._stream!;
  stream._disturbed = true;
  if (stream._state === "errored") request.error(stream._error);
  else (stream._controller as ReadableByteStreamController)._pullInto(view, min, request);
}

function createByteStream(pull: () => Promise<any>, cancel: (reason: unknown) => Promise<any>) {
  const stream = emptyStream();
  new ReadableByteStreamController(stream, noop, pull, cancel, 0, undefined);
  return stream;
}

function tee(source: ReadableStream<any>): [ReadableStream<any>, ReadableStream<any>] {
  let reader: any = new ReadableStreamDefaultReader(source);
  let reading = false;
  const again = [false, false], canceled = [false, false], reasons: unknown[] = [];
  const branches: ReadableStream<any>[] = [];
  const cancelled = deferred();
  const controller = (index: number) => branches[index]._controller as ReadableByteStreamController;
  const settleUnlessBoth = () => { if (!canceled[0] || !canceled[1]) cancelled.resolve(); };

  const forwardErrors = (current: any) => upon(current._closed.promise, noop, error => {
    if (current !== reader) return;
    controller(0).error(error);
    controller(1).error(error);
    settleUnlessBoth();
  });
  const copy = (chunk: Uint8Array): Uint8Array | undefined => {
    try { return chunk.slice(); }
    catch (error) {
      controller(0).error(error);
      controller(1).error(error);
      cancelled.resolve(cancelStream(source, error));
      return undefined;
    }
  };
  const next = () => {
    reading = false;
    if (again[0]) void pulls[0]();
    else if (again[1]) void pulls[1]();
  };
  const closeBranch = (index: number) => {
    try { controller(index).close(); } catch {}
  };

  const readWhole = () => {
    if (reader._byob) {
      releaseReader(reader);
      reader = new ReadableStreamDefaultReader(source);
      forwardErrors(reader);
    }
    readDefault(reader, {
      chunk: chunk => later(() => {
        again[0] = again[1] = false;
        let second = chunk;
        if (!canceled[0] && !canceled[1]) {
          second = copy(chunk);
          if (!second) return;
        }
        if (!canceled[0]) controller(0).enqueue(chunk);
        if (!canceled[1]) controller(1).enqueue(second);
        next();
      }),
      close: () => {
        reading = false;
        for (let index = 0; index < 2; index++) {
          if (!canceled[index]) closeBranch(index);
          if (controller(index)._pending.length) controller(index)._respond(0);
        }
        settleUnlessBoth();
      },
      error: () => { reading = false; },
    });
  };
  const readPart = (view: ArrayBufferView, index: number) => {
    if (!reader._byob) {
      releaseReader(reader);
      reader = new ReadableStreamBYOBReader(source);
      forwardErrors(reader);
    }
    const other = 1 - index;
    readInto(reader, view, 1, {
      chunk: chunk => later(() => {
        again[0] = again[1] = false;
        if (!canceled[other]) {
          const clone = copy(new Uint8Array(chunk.buffer, chunk.byteOffset, chunk.byteLength));
          if (!clone) return;
          if (!canceled[index]) controller(index)._respondWithNewView(chunk);
          controller(other).enqueue(clone);
        } else if (!canceled[index]) controller(index)._respondWithNewView(chunk);
        next();
      }),
      close: chunk => {
        reading = false;
        if (!canceled[index]) closeBranch(index);
        if (!canceled[other]) closeBranch(other);
        if (chunk !== undefined) {
          if (!canceled[index]) controller(index)._respondWithNewView(chunk);
          if (!canceled[other] && controller(other)._pending.length) controller(other)._respond(0);
        }
        settleUnlessBoth();
      },
      error: () => { reading = false; },
    });
  };
  const pulls = [0, 1].map(index => () => {
    if (reading) {
      again[index] = true;
      return resolved();
    }
    reading = true;
    again[index] = false;
    const request = controller(index).byobRequest;
    if (!request) readWhole();
    else readPart(request._view!, index);
    return resolved();
  });
  for (let index = 0; index < 2; index++) {
    branches.push(createByteStream(pulls[index], reason => {
      canceled[index] = true;
      reasons[index] = reason;
      if (canceled[1 - index]) cancelled.resolve(cancelStream(source, [reasons[0], reasons[1]]));
      return cancelled.promise;
    }));
  }
  forwardErrors(reader);
  return [branches[0], branches[1]];
}

extensions.byobReader = stream => new ReadableStreamBYOBReader(stream);
extensions.bytes = (stream, source, sizing) => {
  let autoAllocate = source.autoAllocateChunkSize;
  if (autoAllocate !== undefined) {
    autoAllocate = Number(autoAllocate);
    if (!(autoAllocate >= 0) || autoAllocate === Infinity) throw new TypeError("Invalid autoAllocateChunkSize");
    autoAllocate = Math.trunc(autoAllocate);
  }
  const cancel = method(source, "cancel");
  const pull = method(source, "pull");
  const start = starter(source);
  if (sizing.hasSize) throw new RangeError("Byte streams take no size function");
  const highWaterMark = sizing.highWaterMark(0);
  if (autoAllocate === 0) throw new TypeError("autoAllocateChunkSize must be above zero");
  new ReadableByteStreamController(stream, start, pull, cancel, highWaterMark, autoAllocate);
};
