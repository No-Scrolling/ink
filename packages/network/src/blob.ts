import { callNativeBytes } from "ink/native";
import { Source, streamOf } from "./source";

export type BlobPart = string | ArrayBuffer | ArrayBufferView | Blob;
type NativePart = { src: string; offset: number; size: number };
type Part = Uint8Array | NativePart;
const partSize = (part: Part) => part instanceof Uint8Array ? part.length : part.size;
const blobParts = new WeakMap<Blob, Part[]>();
function partsOf(blob: Blob): Part[] {
  const parts = blobParts.get(blob);
  if (!parts) throw new TypeError("Invalid Blob receiver");
  return parts;
}

export function nativeBlob(src: string, size: number, type: string): Blob {
  const blob = new Blob([], { type });
  blobParts.set(blob, [{ src, offset: 0, size }]);
  Object.defineProperty(blob, "size", { value: size });
  return blob;
}

export function nativeBlobParts(blob: Blob): Iterable<{ bytes: Uint8Array } | NativePart> | undefined {
  const parts = partsOf(blob);
  if (!parts.some(part => !(part instanceof Uint8Array))) return undefined;
  return (function* () {
    for (const part of parts) {
      if (part instanceof Uint8Array) {
        for (let offset = 0; offset < part.length; offset += 32768) yield { bytes: part.subarray(offset, offset + 32768) };
      } else yield part;
    }
  })();
}
export function blobSource(blob: Blob): Source {
  let index = 0, offset = 0;
  const parts = partsOf(blob);
  return new Source(async () => {
    while (index < parts.length && offset === partSize(parts[index])) { index++; offset = 0; }
    if (index === parts.length) return { done: true, value: undefined };
    const part = parts[index];
    const end = Math.min(offset + 32 * 1024, partSize(part));
    const value = part instanceof Uint8Array ? part.slice(offset, end)
      : (await callNativeBytes("network", "stream-file-read-bytes", { src: part.src, offset: part.offset + offset, size: end - offset })).bytes;
    if (value.length !== end - offset) throw new TypeError("Managed file changed while reading");
    offset = end;
    return { done: false, value };
  });
}
export class Blob {
  readonly size: number;
  readonly type: string;
  constructor(parts: Iterable<BlobPart> = [], options: { type?: string; endings?: "transparent" | "native" } = {}) {
    const stored: Part[] = [];
    blobParts.set(this, stored);
    for (const part of parts) {
      if (part instanceof Blob) stored.push(...partsOf(part));
      else if (part instanceof ArrayBuffer) stored.push(new Uint8Array(part.slice(0)));
      else if (ArrayBuffer.isView(part)) stored.push(new Uint8Array(part.buffer, part.byteOffset, part.byteLength).slice());
      else stored.push(new TextEncoder().encode(options.endings === "native" ? String(part).replace(/\r\n|\r/g, "\n") : String(part)));
    }
    this.size = stored.reduce((size, part) => size + partSize(part), 0);
    const type = String(options.type ?? "");
    this.type = /[^\x20-\x7e]/.test(type) ? "" : type.toLowerCase();
  }
  slice(start = 0, end = this.size, type = "") {
    const normalise = (value: number) => value < 0 ? Math.max(this.size + Math.trunc(value), 0) : Math.min(Math.trunc(value) || 0, this.size);
    let offset = 0;
    const result = new Blob([], { type });
    const resultParts = partsOf(result);
    const from = normalise(start), to = normalise(end);
    for (const part of partsOf(this)) {
      const left = Math.max(0, from - offset), right = Math.min(partSize(part), to - offset);
      if (right > left) {
        resultParts.push(part instanceof Uint8Array ? part.subarray(left, right) : { ...part, offset: part.offset + left, size: right - left });
      }
      offset += partSize(part);
    }
    Object.defineProperty(result, "size", { value: Math.max(to - from, 0) });
    return result;
  }
  async bytes() {
    const bytes = new Uint8Array(this.size);
    let offset = 0;
    const source = blobSource(this);
    for (;;) { const chunk = await source.read(); if (chunk.done) break; bytes.set(chunk.value, offset); offset += chunk.value.length; }
    return bytes;
  }
  async arrayBuffer() { return (await this.bytes()).buffer; }
  async text() { return new TextDecoder().decode(await this.bytes()); }
  stream() { return streamOf(blobSource(this)); }
  get [Symbol.toStringTag]() { return "Blob"; }
}
export class File extends Blob {
  readonly name: string;
  readonly lastModified: number;
  readonly webkitRelativePath = "";
  constructor(parts: Iterable<BlobPart>, name: string, options: { type?: string; lastModified?: number } = {}) {
    super(parts, options);
    this.name = String(name);
    this.lastModified = options.lastModified ?? Date.now();
  }
  get [Symbol.toStringTag]() { return "File"; }
}

/** What `./form` adds. A form cannot exist in an app which never names one. */
export const forms: {
  encode?: (body: unknown) => Blob | undefined;
  parse?: (bytes: Uint8Array, contentType: string) => any;
} = {};
