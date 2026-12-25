export type QueuingStrategy<T = any> = { highWaterMark?: number; size?: (chunk: T) => number };

export type UnderlyingSource<R = any, C = any> = {
  type?: undefined;
  start?: (controller: C) => unknown;
  pull?: (controller: C) => unknown;
  cancel?: (reason: any) => unknown;
};
export type UnderlyingByteSource<C = any> = {
  type: "bytes";
  autoAllocateChunkSize?: number;
  start?: (controller: C) => unknown;
  pull?: (controller: C) => unknown;
  cancel?: (reason: any) => unknown;
};
export type UnderlyingSink<W = any, C = any> = {
  type?: undefined;
  start?: (controller: C) => unknown;
  write?: (chunk: W, controller: C) => unknown;
  close?: () => unknown;
  abort?: (reason: any) => unknown;
};
export type Transformer<I = any, O = any, C = any> = {
  start?: (controller: C) => unknown;
  transform?: (chunk: I, controller: C) => unknown;
  flush?: (controller: C) => unknown;
  cancel?: (reason: any) => unknown;
  readableType?: undefined;
  writableType?: undefined;
};
export type ReadResult<T> = { done: false; value: T } | { done: true; value: T | undefined };
export type PipeOptions = { preventAbort?: boolean; preventCancel?: boolean; preventClose?: boolean; signal?: AbortSignal };
export type TransformPair<I, O> = { readable: O; writable: I };
