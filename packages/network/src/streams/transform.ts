// TransformStream. https://streams.spec.whatwg.org/#ts
import { clear, deferred, dictionary, method, noop, resolved, starter, strategy, tag, then, upon, type Deferred } from "./common";
import type { QueuingStrategy, Transformer } from "./types";
import { createReadable, ReadableStream, ReadableStreamDefaultController } from "./readable";
import { createWritable, WritableStream } from "./writable";

export class TransformStreamDefaultController<O = any> {
  declare _transform: ((chunk: any) => Promise<any>) | undefined;
  declare _flush: (() => Promise<any>) | undefined;
  declare _onCancel: ((reason: unknown) => Promise<any>) | undefined;
  _finish: Deferred | undefined = undefined;
  constructor(public _stream: TransformStream<any, O>) {}
  get desiredSize() { return readableController(this._stream).desiredSize; }
  enqueue(chunk?: O) {
    const stream = this._stream;
    const controller = readableController(stream);
    if (!controller._canClose()) throw new TypeError("The readable side does not accept chunks");
    try { controller.enqueue(chunk); }
    catch (error) {
      errorWritable(stream, error);
      throw stream._readable._error;
    }
    const backpressure = !controller._shouldPull();
    if (backpressure !== stream._backpressure) setBackpressure(stream, true);
  }
  error(reason?: unknown) { errorBoth(this._stream, reason); }
  terminate() {
    const controller = readableController(this._stream);
    if (controller._canClose()) controller.close();
    errorWritable(this._stream, new TypeError("The stream was terminated"));
  }
  [clear]() {
    this._transform = undefined;
    this._flush = undefined;
    this._onCancel = undefined;
  }
}
tag(TransformStreamDefaultController, "TransformStreamDefaultController");

const readableController = (stream: TransformStream<any, any>) => stream._readable._controller as ReadableStreamDefaultController;

function errorBoth(stream: TransformStream<any, any>, error: unknown) {
  readableController(stream).error(error);
  errorWritable(stream, error);
}
function errorWritable(stream: TransformStream<any, any>, error: unknown) {
  stream._controller[clear]();
  stream._writable._controller._errorIfNeeded(error);
  if (stream._backpressure) setBackpressure(stream, false);
}
function setBackpressure(stream: TransformStream<any, any>, backpressure: boolean) {
  stream._changed?.resolve();
  stream._changed = deferred();
  stream._backpressure = backpressure;
}

/** The settlement of a flush or cancel, which closes or errors the other side. */
function finish(controller: TransformStreamDefaultController, run: () => Promise<any>, settle: (done: Deferred) => void, failed: (error: unknown) => void) {
  if (controller._finish) return controller._finish.promise;
  const done = controller._finish = deferred();
  const result = run();
  controller[clear]();
  upon(result, () => settle(done), error => {
    failed(error);
    done.reject(error);
  });
  return done.promise;
}

export class TransformStream<I = any, O = any> {
  declare _readable: ReadableStream<O>;
  declare _writable: WritableStream<I>;
  declare _controller: TransformStreamDefaultController<O>;
  _backpressure: boolean | undefined = undefined;
  _changed: Deferred | undefined = undefined;

  constructor(transformerInput?: Transformer<I, O, TransformStreamDefaultController<O>>, writableStrategy?: QueuingStrategy<I>, readableStrategy?: QueuingStrategy<O>) {
    if (transformerInput === null) throw new TypeError("transformer must be an object");
    const writing = strategy(writableStrategy);
    const reading = strategy(readableStrategy);
    const transformer = dictionary(transformerInput, "transformer");
    const cancel = method(transformer, "cancel");
    const flush = method(transformer, "flush");
    const readableType = transformer.readableType;
    const start = starter(transformer);
    const transform = method(transformer, "transform");
    const writableType = transformer.writableType;
    if (readableType !== undefined || writableType !== undefined) throw new RangeError("Unsupported stream type");

    const readableHighWaterMark = reading.highWaterMark(0);
    const readableSize = reading.size();
    const writableHighWaterMark = writing.highWaterMark(1);
    const writableSize = writing.size();
    const started = deferred();
    const controller = this._controller = new TransformStreamDefaultController<O>(this);
    controller._transform = transform ? chunk => transform(chunk, controller) : chunk => {
      try {
        controller.enqueue(chunk);
        return resolved();
      } catch (error) { return Promise.reject(error); }
    };
    controller._flush = flush ? () => flush(controller) : () => resolved();
    controller._onCancel = cancel ?? (() => resolved());

    const write = (chunk: I) => then(controller._transform!(chunk), undefined, error => {
      errorBoth(this, error);
      throw error;
    });
    this._writable = createWritable(
      () => started.promise,
      chunk => {
        if (!this._backpressure) return write(chunk);
        return then(this._changed!.promise, () => {
          if (this._writable._state === "erroring") throw this._writable._error;
          return write(chunk);
        });
      },
      () => finish(controller, () => controller._flush!(), done => {
        if (this._readable._state === "errored") return done.reject(this._readable._error);
        const readable = readableController(this);
        if (readable._canClose()) readable.close();
        done.resolve();
      }, error => readableController(this).error(error)),
      reason => finish(controller, () => controller._onCancel!(reason), done => {
        if (this._readable._state === "errored") return done.reject(this._readable._error);
        readableController(this).error(reason);
        done.resolve();
      }, error => readableController(this).error(error)),
      writableHighWaterMark, writableSize,
    );
    const unblock = () => { if (this._backpressure) setBackpressure(this, false); };
    this._readable = createReadable(
      () => started.promise,
      () => {
        setBackpressure(this, false);
        return this._changed!.promise;
      },
      reason => finish(controller, () => controller._onCancel!(reason), done => {
        if (this._writable._state === "errored") return done.reject(this._writable._error);
        this._writable._controller._errorIfNeeded(reason);
        unblock();
        done.resolve();
      }, error => {
        this._writable._controller._errorIfNeeded(error);
        unblock();
      }),
      readableHighWaterMark, readableSize,
    );
    setBackpressure(this, true);
    started.resolve(start(controller));
  }
  get readable() { return this._readable; }
  get writable() { return this._writable; }
}
tag(TransformStream, "TransformStream");
