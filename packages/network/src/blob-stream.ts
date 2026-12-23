// `Blob.stream`, which a release leaves out, and with it streams, unless the app can reach it.
import { Blob, blobSource } from "./blob";
import type { ReadableStream } from "./streams/readable";
import { streamOf } from "./source";

declare module "./blob" { interface Blob { stream(): ReadableStream<Uint8Array> } }
const { stream } = { stream(this: Blob) { return streamOf(blobSource(this)); } };
Object.defineProperty(Blob.prototype, "stream", { value: stream, writable: true, configurable: true });
