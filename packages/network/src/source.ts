import { ReadableStream, type ReadableStreamDefaultReader } from "./streams/readable";
import type { ReadResult } from "./streams/types";

/** The bytes of a body, read as from a reader. A stream is only made of them when somebody asks for one. */
export class Source {
  constructor(
    readonly read: () => Promise<ReadResult<Uint8Array>>,
    readonly cancel: (reason?: unknown) => Promise<unknown> = async () => {},
    readonly signal?: AbortSignal,
  ) {}
}

export function streamOf(source: Source, pulled: (stream: ReadableStream<Uint8Array>) => void = () => {}) {
  const { signal } = source;
  let abort = () => {};
  const finished = () => signal?.removeEventListener("abort", abort);
  const stream: ReadableStream<Uint8Array> = new ReadableStream<Uint8Array>({
    start(controller) {
      if (!signal) return;
      abort = () => controller.error(signal.reason);
      signal.addEventListener("abort", abort, { once: true });
      if (signal.aborted) abort();
    },
    async pull(controller) {
      pulled(stream);
      try {
        const chunk = await source.read();
        if (chunk.done) { finished(); controller.close(); }
        else controller.enqueue(chunk.value);
      } catch (error) { finished(); controller.error(error); }
    },
    cancel(reason) { pulled(stream); finished(); return source.cancel(reason); },
  }, { highWaterMark: 0 });
  return stream;
}

/** Reads a stream, which it locks at once when `lock` is set and otherwise on the first read. */
export function sourceOf(stream: ReadableStream<Uint8Array>, lock = false) {
  let reader: ReadableStreamDefaultReader<Uint8Array> | undefined = lock ? stream.getReader() : undefined;
  const release = () => { reader?.releaseLock(); reader = undefined; };
  return new Source(async () => {
    reader ??= stream.getReader();
    try {
      const chunk = await reader.read();
      if (chunk.done) release();
      return chunk;
    } catch (error) { release(); throw error; }
  }, async reason => {
    if (!reader) return stream.cancel(reason);
    try { await reader.cancel(reason); } finally { release(); }
  });
}
