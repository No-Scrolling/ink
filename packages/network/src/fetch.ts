import { ReadableStream, type ReadableStreamDefaultReader } from "./streams/readable";
import { Blob, blobSource, forms, nativeBlob, nativeBlobParts } from "./blob";
import type { FormData } from "./form";
import { Source, sourceOf, streamOf } from "./source";
import { URL, URLSearchParams } from "./url";
import { requestHttp } from "./http";
import { callNative } from "ink/native";

const immutableHeaders = new WeakSet<Headers>();
const token = /^[!#$%&'*+.^_`|~0-9A-Za-z-]+$/;
type HeaderInput = Headers | Iterable<readonly [string, string]> | Record<string, string>;
function headerName(value: string): string {
  const name = String(value);
  if (!token.test(name)) throw new TypeError("Invalid HTTP header name");
  return name.toLowerCase();
}
function headerValue(value: string): string {
  const text = String(value).replace(/^[\t ]+|[\t ]+$/g, "");
  if (/[\u0000\r\n\u0100-\uffff]/.test(text)) throw new TypeError("Invalid HTTP header value");
  return text;
}
export class Headers implements Iterable<[string, string]> {
  #values = new Map<string, string[]>();
  constructor(input?: HeaderInput) {
    if (input === undefined) return;
    if (Symbol.iterator in input) {
      for (const pair of input) {
        if (pair.length !== 2) throw new TypeError("Headers require name/value pairs");
        this.append(pair[0], pair[1]);
      }
    } else {
      for (const [name, value] of Object.entries(input)) this.append(name, value);
    }
  }
  #mutable() { if (immutableHeaders.has(this)) throw new TypeError("Headers are immutable"); }
  append(name: string, value: string) {
    this.#mutable();
    const key = headerName(name);
    const text = headerValue(value);
    this.#values.set(key, [...(this.#values.get(key) ?? []), text]);
  }
  set(name: string, value: string) { this.#mutable(); this.#values.set(headerName(name), [headerValue(value)]); }
  delete(name: string) { this.#mutable(); this.#values.delete(headerName(name)); }
  get(name: string): string | null { return this.#values.get(headerName(name))?.join(", ") ?? null; }
  has(name: string) { return this.#values.has(headerName(name)); }
  getSetCookie() { return [...(this.#values.get("set-cookie") ?? [])]; }
  *entries(): IterableIterator<[string, string]> {
    for (const name of [...this.#values.keys()].sort()) {
      if (name === "set-cookie") { for (const value of this.getSetCookie()) yield [name, value]; }
      else yield [name, this.get(name) ?? ""];
    }
  }
  *keys() { for (const [name] of this) yield name; }
  *values() { for (const [, value] of this) yield value; }
  [Symbol.iterator]() { return this.entries(); }
  forEach(callback: (value: string, name: string, headers: Headers) => void, thisArg?: unknown) {
    for (const [name, value] of this) callback.call(thisArg, value, name, this);
  }
}

type BodyInput = string | ArrayBuffer | ArrayBufferView | URLSearchParams | Blob | FormData | ReadableStream<Uint8Array>;
/** A form is sent as the multipart blob which it is when the request or response is made. */
const encoded = <T>(body: T) => (forms.encode?.(body) ?? body) as Exclude<T, FormData> | Blob;
function bodySource(input: BodyInput | Source | null | undefined): Source | null {
  if (input == null) return null;
  if (input instanceof Source) return input;
  if (input instanceof ReadableStream) return sourceOf(input);
  if (input instanceof Blob) return blobSource(input);
  // A form has already become a blob.
  return blobSource(new Blob([input instanceof URLSearchParams ? String(input) : input as Exclude<typeof input, FormData>]));
}
const takeBody = Symbol();
export class Body {
  /** Defined by `./body-stream`. */
  declare readonly body: ReadableStream<Uint8Array> | null;
  protected bodySignal?: AbortSignal;
  protected nativeBlob?: Blob;
  #source: Source | null;
  #stream?: ReadableStream<Uint8Array>;
  // Reads the stream again. It comes with the stream, so that a release without one has no reader for it.
  #reread?: () => Source;
  #used = false;
  // The bytes are being read, or were moved to another body, without `body`.
  #held = false;
  #lock?: ReadableStreamDefaultReader<Uint8Array>;
  #failure?: { error: unknown };
  protected get contentType(): string { return ""; }
  constructor(input?: BodyInput | Source | null, signal?: AbortSignal) { this.#source = bodySource(input); this.bodySignal = signal; this.nativeBlob = input instanceof Blob ? input : undefined; }
  protected get hasBody() { return this.#source !== null; }
  openBody(): ReadableStream<Uint8Array> | null {
    if (this.#source === null) return null;
    if (this.#stream) return this.#stream;
    this.#reread = () => sourceOf(this.#stream!, true);
    if (!this.#used) return this.#stream = streamOf(this.#source, stream => { if (stream === this.#stream) this.#used = true; });
    this.#stream = new ReadableStream<Uint8Array>({ start: controller => this.#failure ? controller.error(this.#failure.error) : controller.close() });
    if (this.#held) this.#lock = this.#stream.getReader();
    return this.#stream;
  }
  get bodyUsed() { return this.#used; }
  #assertUnused() {
    if (this.#used || this.#stream?.locked) throw new TypeError("HTTP body has already been consumed");
  }
  #claim(): Source | null {
    this.#assertUnused();
    if (this.#source === null) return null;
    this.#used = this.#held = true;
    return this.#stream ? this.#reread!() : this.#source;
  }
  protected copyBody() {
    this.#assertUnused();
    if (this.#source === null) return null;
    const [original, copy] = this.openBody()!.tee();
    this.#stream = undefined;
    this.#source = sourceOf(original);
    return copy;
  }
  /** Moves the body out, for a request which carries it onwards. */
  [takeBody](): Source | null { return this.#claim(); }
  protected adoptBody(source: Source | null) { this.#source = source; }
  async bytes(): Promise<Uint8Array<ArrayBuffer>> {
    this.bodySignal?.throwIfAborted();
    const source = this.#claim();
    if (!source) return new Uint8Array();
    const chunks: Uint8Array[] = [];
    let size = 0;
    try {
      for (;;) {
        this.bodySignal?.throwIfAborted();
        const { value, done } = await source.read();
        if (done) break;
        size += value.byteLength;
        if (size > 16 * 1024 * 1024) throw new RangeError("Buffered HTTP body exceeds 16 MiB; consume response.body incrementally");
        chunks.push(value);
      }
    } catch (error) {
      this.#failure = { error };
      await source.cancel(error).catch(() => {});
      throw error;
    } finally {
      this.#held = false;
      this.#lock?.releaseLock();
    }
    const bytes = new Uint8Array(size);
    let offset = 0;
    for (const chunk of chunks) { bytes.set(chunk, offset); offset += chunk.byteLength; }
    return bytes;
  }
  async arrayBuffer(): Promise<ArrayBuffer> { return (await this.bytes()).buffer; }
  async text(): Promise<string> { return new TextDecoder().decode(await this.bytes()); }
  async json(): Promise<unknown> { return JSON.parse(await this.text()); }
  async blob() {
    if (this.nativeBlob) { this.bodySignal?.throwIfAborted(); await this[takeBody]()?.cancel(); return this.nativeBlob; }
    return new Blob([await this.bytes()], { type: this.contentType });
  }
  async formData(): Promise<FormData> { return forms.parse!(await this.bytes(), this.contentType); }
}
function setContentType(headers: Headers, body: BodyInput | Source | null | undefined) {
  if (headers.has("content-type")) return;
  if (typeof body === "string") headers.set("content-type", "text/plain;charset=UTF-8");
  else if (body instanceof Blob && body.type) headers.set("content-type", body.type);
  else if (body instanceof URLSearchParams) headers.set("content-type", "application/x-www-form-urlencoded;charset=UTF-8");
}
type Init = {
  method?: string; headers?: HeaderInput; body?: BodyInput | null;
  signal?: AbortSignal | null; redirect?: "follow" | "error" | "manual";
  credentials?: "omit" | "same-origin" | "include";
};
const requestBodies = new WeakMap<Request, Blob | undefined>();
export class Request extends Body {
  readonly url: string;
  readonly method: string;
  readonly headers: Headers;
  readonly signal: AbortSignal;
  readonly redirect: "follow" | "error" | "manual";
  readonly credentials: "omit" | "same-origin" | "include";
  constructor(input: string | URL | Request, init: Init = {}) {
    const original = input instanceof Request ? input : undefined;
    const inherited = init.body == null ? original : undefined;
    const body = encoded(init.body);
    const signal = init.signal ?? original?.signal ?? new AbortController().signal;
    super(body, signal);
    requestBodies.set(this, inherited ? requestBodies.get(inherited)
      : body == null || body instanceof ReadableStream ? undefined : body instanceof Blob ? body : new Blob([body instanceof URLSearchParams ? String(body) : body]));
    const url = new URL(original?.url ?? String(input));
    if (url.username || url.password) throw new TypeError("HTTP URLs cannot contain credentials");
    this.url = url.href;
    let method = String(init.method ?? original?.method ?? "GET");
    if (!token.test(method) || ["CONNECT", "TRACE", "TRACK"].includes(method.toUpperCase())) throw new TypeError("Invalid HTTP method");
    if (["DELETE", "GET", "HEAD", "OPTIONS", "POST", "PUT"].includes(method.toUpperCase())) method = method.toUpperCase();
    this.method = method;
    if ((method === "GET" || method === "HEAD") && (this.hasBody || inherited?.hasBody)) throw new TypeError("GET and HEAD requests cannot have a body");
    this.headers = new Headers(init.headers ?? original?.headers);
    setContentType(this.headers, body);
    this.signal = signal;
    this.redirect = init.redirect ?? original?.redirect ?? "follow";
    if (!["follow", "error", "manual"].includes(this.redirect)) throw new TypeError("Invalid redirect mode");
    this.credentials = init.credentials ?? original?.credentials ?? "same-origin";
    if (!["omit", "same-origin", "include"].includes(this.credentials)) throw new TypeError("Invalid credentials mode");
    if (inherited) this.adoptBody(inherited[takeBody]());
  }
  protected get contentType() { return this.headers.get("content-type") ?? ""; }
  clone() {
    const copy = new Request(this, { body: this.copyBody() });
    requestBodies.set(copy, requestBodies.get(this));
    return copy;
  }
}
type ResponseOptions = { status?: number; statusText?: string; headers?: HeaderInput; url?: string; redirected?: boolean; signal?: AbortSignal };
export class Response extends Body {
  readonly status: number;
  readonly statusText: string;
  readonly headers: Headers;
  readonly url: string;
  readonly redirected: boolean;
  readonly type = "default";
  constructor(body?: BodyInput | null, init?: ResponseOptions);
  constructor(body?: BodyInput | Source | null, init: ResponseOptions = {}) {
    body = encoded(body);
    super(body, init.signal);
    this.status = init.status ?? 200;
    if (!Number.isInteger(this.status) || this.status < 200 || this.status > 599) throw new RangeError("Invalid HTTP response status");
    if ([204, 205, 304].includes(this.status) && this.hasBody) throw new TypeError("This HTTP status cannot have a body");
    this.statusText = init.statusText ?? "";
    if (/[\r\n\u0100-\uffff]/.test(this.statusText)) throw new TypeError("Invalid HTTP status text");
    this.headers = new Headers(init.headers);
    setContentType(this.headers, body);
    this.url = init.url ?? "";
    this.redirected = init.redirected ?? false;
  }
  protected get contentType() { return this.headers.get("content-type") ?? ""; }
  get ok() { return this.status >= 200 && this.status <= 299; }
  clone() {
    const result = new Response(this.copyBody(), { status: this.status, statusText: this.statusText, headers: this.headers, url: this.url, redirected: this.redirected, signal: this.bodySignal });
    Object.defineProperty(result, "type", { value: this.type });
    result.nativeBlob = this.nativeBlob;
    if (immutableHeaders.has(this.headers)) immutableHeaders.add(result.headers);
    return result;
  }
  static json(value: unknown, init: ResponseOptions = {}) {
    const body = JSON.stringify(value);
    if (body === undefined) throw new TypeError("Value cannot be serialised as JSON");
    const headers = new Headers(init.headers);
    if (!headers.has("content-type")) headers.set("content-type", "application/json");
    return new Response(body, { ...init, headers });
  }
  static redirect(url: string, status = 302) {
    if (![301, 302, 303, 307, 308].includes(status)) throw new RangeError("Invalid redirect status");
    const response = new Response(null, { status, headers: { location: new URL(url).href } });
    immutableHeaders.add(response.headers);
    return response;
  }
}

export async function fetch(input: string | URL | Request, init?: Init): Promise<Response> {
  const request = new Request(input, init);
  if (request.url.startsWith("ink-file://")) {
    request.signal.throwIfAborted();
    if (request.method !== "GET" && request.method !== "HEAD") throw new TypeError("Managed files are read-only");
    const file = JSON.parse(await callNative("files", "open", { id: request.url.slice("ink-file://".length) }, { signal: request.signal }));
    if (!file) throw new TypeError("Managed file has been removed");
    return new Response(request.method === "HEAD" ? null : nativeBlob(file.src, file.size, file.mimeType), {
      url: request.url, headers: { "content-type": file.mimeType, "content-length": String(file.size) }, signal: request.signal,
    });
  }
  let url = new URL(request.url);
  let method = request.method;
  const headers = new Headers(request.headers);
  const replay = requestBodies.get(request);
  let body = request[takeBody]();
  for (let redirects = 0; ; redirects++) {
    request.signal.throwIfAborted();
    if (!["https:", "http:", "file:"].includes(url.protocol)) throw new TypeError("Unsupported network protocol");
    let result;
    try {
      result = await requestHttp({ url: url.href, method, headers: Object.fromEntries(headers), nativeParts: body && replay ? nativeBlobParts(replay) : undefined }, body, request.signal);
    } catch (error) {
      request.signal.throwIfAborted();
      throw new TypeError("Network request failed", { cause: error });
    }
    request.signal.throwIfAborted();
    const responseHeaders = new Headers(result.headers);
    const location = responseHeaders.get("location");
    if ([301, 302, 303, 307, 308].includes(result.status) && location !== null && request.redirect !== "manual") {
      await result.body?.cancel();
      if (request.redirect === "error" || redirects >= 20) throw new TypeError("HTTP redirect was not allowed");
      const next = new URL(location, url);
      if (next.username || next.password) throw new TypeError("HTTP redirect contains credentials");
      if (next.origin !== url.origin) {
        for (const name of ["authorization", "proxy-authorization", "cookie", "cookie2", "host"]) headers.delete(name);
      }
      if (([301, 302].includes(result.status) && method === "POST") || (result.status === 303 && method !== "GET" && method !== "HEAD")) {
        method = "GET";
        body = null;
        for (const name of ["content-type", "content-length", "content-encoding", "content-language", "content-location"]) headers.delete(name);
      }
      if (body !== null) {
        body = replay ? blobSource(replay) : null;
        if (body === null) throw new TypeError("Cannot replay a streaming upload after an HTTP redirect");
      }
      url = next;
      continue;
    }
    const responseBody = method === "HEAD" || [204, 205, 304].includes(result.status) ? null : result.body;
    if (responseBody === null) await result.body?.cancel();
    const response = new Response(responseBody as BodyInput | null, { status: result.status, statusText: result.statusText, headers: responseHeaders, url: result.url, redirected: redirects > 0, signal: request.signal });
    Object.defineProperty(response, "type", { value: "basic" });
    immutableHeaders.add(response.headers);
    return response;
  }
}
