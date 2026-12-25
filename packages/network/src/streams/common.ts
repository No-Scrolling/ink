// Promise and queue helpers for Ink's implementation of the Streams Standard.
// https://streams.spec.whatwg.org/

// An app or a library may replace `then`, which must not change how streams behave.
const promiseThen = Promise.prototype.then;
export const noop = () => {};
/** Internal steps are keyed by symbols, so that objects list only the standard's members. */
export const clear = Symbol();
export const then = (promise: Promise<any>, resolve?: (value: any) => unknown, reject?: (reason: any) => unknown): Promise<any> =>
  promiseThen.call(promise, resolve, reject) as Promise<any>;
export const resolved = (value?: unknown): Promise<any> => new Promise(resolve => resolve(value));
export const rejected = (reason: unknown): Promise<any> => new Promise((_, reject) => reject(reason));
export const handled = (promise: Promise<unknown>) => { then(promise, undefined, noop); };
/** Reacts to a promise without making a second one which could go unhandled. */
export const upon = (promise: Promise<any>, resolve: (value: any) => unknown, reject?: (reason: any) => unknown) => {
  handled(then(promise, resolve, reject));
};
export const later = (run: () => void) => { then(resolved(), run); };

export type Deferred = { promise: Promise<any>; resolve: (value?: any) => void; reject: (reason?: any) => void; settled?: boolean };
export function deferred(): Deferred {
  const result = {} as Deferred;
  result.promise = new Promise((resolve, reject) => {
    result.resolve = value => { result.settled = true; resolve(value); };
    result.reject = reason => { result.settled = true; reject(reason); };
  });
  return result;
}
export function failed(reason: unknown): Deferred {
  const result = deferred();
  result.reject(reason);
  handled(result.promise);
  return result;
}

export const isObject = (value: unknown): value is object => value !== null && (typeof value === "object" || typeof value === "function");

export function dictionary(value: unknown, name: string): any {
  if (value === undefined || value === null) return {};
  if (!isObject(value)) throw new TypeError(`${name} must be an object`);
  return value;
}
/** A callback member of an underlying source, sink or transformer, bound to its object. */
export function method(target: any, name: string): ((...args: any[]) => Promise<any>) | undefined {
  const callback = target[name];
  if (callback === undefined) return undefined;
  if (typeof callback !== "function") throw new TypeError(`${name} must be a function`);
  return (...args) => {
    try { return resolved(Reflect.apply(callback, target, args)); } catch (error) { return rejected(error); }
  };
}
/** Unlike the other callbacks, `start` runs at once and may throw from the constructor. */
export function starter(target: any): (controller: any) => unknown {
  const callback = target.start;
  if (callback === undefined) return noop;
  if (typeof callback !== "function") throw new TypeError("start must be a function");
  return controller => Reflect.apply(callback, target, [controller]);
}

export type Sizer = (chunk: any) => number;
/** Reads a queuing strategy, in the order Web IDL converts its members. */
export function strategy(value: unknown): { highWaterMark: (fallback: number) => number; size: () => Sizer; hasSize: boolean } {
  const input = dictionary(value, "strategy");
  let highWaterMark = input.highWaterMark;
  if (highWaterMark !== undefined) highWaterMark = Number(highWaterMark);
  const size = input.size;
  if (size !== undefined && typeof size !== "function") throw new TypeError("size must be a function");
  return {
    hasSize: size !== undefined,
    highWaterMark(fallback) {
      if (highWaterMark === undefined) return fallback;
      if (Number.isNaN(highWaterMark) || highWaterMark < 0) throw new RangeError("Invalid highWaterMark");
      return highWaterMark;
    },
    size: () => size === undefined ? () => 1 : chunk => size(chunk),
  };
}

/** A queue which does not move its items each time one leaves. */
export class Queue<T> {
  _items: T[] = [];
  _head = 0;
  get length() { return this._items.length - this._head; }
  push(item: T) { this._items.push(item); }
  peek(): T { return this._items[this._head]; }
  shift(): T {
    const item = this._items[this._head];
    this._items[this._head++] = undefined as T;
    if (this._head > 32 && this._head * 2 > this._items.length) {
      this._items = this._items.slice(this._head);
      this._head = 0;
    }
    return item;
  }
  /** Removes every item, returning them. */
  take(): T[] {
    const items = this._items.slice(this._head);
    this._items = [];
    this._head = 0;
    return items;
  }
}

export type Sized = { value: any; size: number };
export type SizedQueue = { _queue: Queue<Sized>; _total: number };
export function enqueueSized(target: SizedQueue, value: unknown, size: number) {
  size = Number(size);
  if (!(size >= 0) || size === Infinity) throw new RangeError("Size must be a finite, non-negative number");
  target._queue.push({ value, size });
  target._total += size;
}
export function dequeueSized(target: SizedQueue): any {
  const { value, size } = target._queue.shift();
  target._total -= size;
  if (target._total < 0) target._total = 0;
  return value;
}
export function resetQueue(target: SizedQueue) {
  target._queue = new Queue();
  target._total = 0;
}

export function tag(type: { prototype: object }, name: string) {
  Object.defineProperty(type.prototype, Symbol.toStringTag, { value: name, configurable: true });
}
