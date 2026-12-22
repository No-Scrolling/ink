// `tee` for a stream which is not a byte stream. `clone` of a request or response uses it too.
import { deferred, later, noop, resolved, upon } from "./common";
import { cancelStream, createReadable, readDefault, ReadableStream, ReadableStreamDefaultController, ReadableStreamDefaultReader, teeSteps } from "./readable";

ReadableStreamDefaultController.prototype[teeSteps] = function (this: ReadableStreamDefaultController): [ReadableStream<any>, ReadableStream<any>] {
  const stream = this._stream;
  const reader = new ReadableStreamDefaultReader(stream);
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
      if (canceled[1 - index]) cancelled.resolve(cancelStream(stream, [reasons[0], reasons[1]]));
      return cancelled.promise;
    }));
  }
  upon(reader._closed.promise, noop, error => {
    for (let index = 0; index < 2; index++) (branches[index]._controller as ReadableStreamDefaultController).error(error);
    if (!canceled[0] || !canceled[1]) cancelled.resolve();
  });
  return [branches[0], branches[1]];
};
