// `ReadableStream.from`.
import { isObject, noop, rejected, resolved, then } from "./common";
import { createReadable, ReadableStream, type ReadableStreamDefaultController } from "./readable";

const { from } = { from(input: any): ReadableStream<any> {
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
} };
Object.defineProperty(ReadableStream, "from", { value: from, writable: true, configurable: true });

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
