import { isObject, tag } from "./common";

const highWaterMarkOf = (init: unknown) => {
  if (!isObject(init) || (init as any).highWaterMark === undefined) throw new TypeError("highWaterMark is required");
  return Number((init as any).highWaterMark);
};
// The standard shares one `size` function, which is not a constructor, between every instance.
const { size: byteLength } = { size(chunk: ArrayBufferView) { return chunk.byteLength; } };
const { size: one } = { size() { return 1; } };

export class ByteLengthQueuingStrategy {
  _highWaterMark: number;
  constructor(init: { highWaterMark: number }) { this._highWaterMark = highWaterMarkOf(init); }
  get highWaterMark() { return this._highWaterMark; }
  get size() { return byteLength; }
}
export class CountQueuingStrategy {
  _highWaterMark: number;
  constructor(init: { highWaterMark: number }) { this._highWaterMark = highWaterMarkOf(init); }
  get highWaterMark() { return this._highWaterMark; }
  get size() { return one; }
}
tag(ByteLengthQueuingStrategy, "ByteLengthQueuingStrategy");
tag(CountQueuingStrategy, "CountQueuingStrategy");
