import { Source } from "./source";
import { callNative, callNativeBytes } from "ink/native";

interface HttpRequest { url: string; method: string; headers: Readonly<Record<string, string>>; nativeParts?: Iterable<{ bytes: Uint8Array } | { src: string; offset: number; size: number }> }
interface HttpResponse { status: number; statusText: string; url: string; headers: [string, string][]; body: Source }

export async function requestHttp(request: HttpRequest, body: Source | null, signal: AbortSignal): Promise<HttpResponse> {
  let upload: string | undefined;
  if (body) {
    upload = await callNative("network", "stream-upload-open", { managed: request.nativeParts !== undefined }, { signal });
    const reader = request.nativeParts ? undefined : body;
    let rejectAbort: (reason: unknown) => void = () => {};
    const aborted = new Promise<never>((_, reject) => { rejectAbort = reject; });
    const abort = () => {
      if (reader) rejectAbort(signal.reason);
      void reader?.cancel(signal.reason).catch(() => {});
    };
    signal.addEventListener("abort", abort, { once: true });
    if (signal.aborted) abort();
    try {
      if (request.nativeParts) {
        for (const part of request.nativeParts) {
          if ("bytes" in part) await callNativeBytes("network", "stream-upload-write", { upload }, { signal, bytes: part.bytes });
          else await callNative("network", "stream-upload-file", { upload, src: part.src, offset: part.offset, size: part.size }, { signal });
        }
      } else if (reader) {
        for (;;) {
          const { value, done } = await Promise.race([reader.read(), aborted]);
          if (signal.aborted) throw signal.reason;
          if (done) break;
          if (!(value instanceof Uint8Array)) throw new TypeError("Upload streams must contain Uint8Array chunks");
          for (let offset = 0; offset < value.length; offset += 32 * 1024) {
            await callNativeBytes("network", "stream-upload-write", { upload }, { signal, bytes: value.subarray(offset, offset + 32 * 1024) });
          }
        }
      }
    } catch (error) {
      void reader?.cancel(error).catch(() => {});
      void callNative("network", "stream-upload-close", { upload }).catch(() => {});
      throw error;
    } finally {
      signal.removeEventListener("abort", abort);
    }
  }
  // The host is Ink's own, so the shape of its answers is not checked again here.
  let value: { status: number; statusText: string; url: string; headers: [string, string][]; stream: string };
  try { value = JSON.parse(await callNative("network", "stream-open", { url: request.url, method: request.method, headers: request.headers, upload }, { signal })); }
  catch (error) {
    if (upload) await callNative("network", "stream-upload-close", { upload }).catch(() => {});
    throw error;
  }
  const { headers, stream } = value;
  let closed = false;
  const abort = () => { void close().catch(() => {}); };
  const close = async () => {
    if (closed) return;
    closed = true;
    signal.removeEventListener("abort", abort);
    await callNative("network", "stream-close", { stream });
  };
  signal.addEventListener("abort", abort, { once: true });
  if (signal.aborted) abort();
  const responseBody = new Source(async () => {
    try {
      const result = await callNativeBytes("network", "stream-read-bytes", { stream }, { signal });
      if (!JSON.parse(result.value).done) return { done: false, value: result.bytes };
      await close();
      return { done: true, value: undefined };
    } catch (error) { await close().catch(() => {}); throw error; }
  }, close, signal);
  return { status: value.status, statusText: value.statusText, url: value.url, headers, body: responseBody };
}
