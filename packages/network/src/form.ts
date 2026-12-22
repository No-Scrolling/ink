// FormData and its encodings.
import { Blob, File, forms, type BlobPart } from "./blob";
import { URLSearchParams } from "./url";

type FormValue = string | File;
export class FormData implements Iterable<[string, FormValue]> {
  #entries: [string, FormValue][] = [];
  append(name: string, value: string | Blob, filename?: string) {
    this.#entries.push([String(name), value instanceof Blob
      ? new File([value], filename ?? (value instanceof File ? value.name : "blob"), { type: value.type, lastModified: value instanceof File ? value.lastModified : undefined })
      : String(value)]);
  }
  delete(name: string) { this.#entries = this.#entries.filter(entry => entry[0] !== String(name)); }
  get(name: string): FormValue | null { return this.#entries.find(entry => entry[0] === String(name))?.[1] ?? null; }
  getAll(name: string): FormValue[] { return this.#entries.filter(entry => entry[0] === String(name)).map(entry => entry[1]); }
  has(name: string) { return this.#entries.some(entry => entry[0] === String(name)); }
  set(name: string, value: string | Blob, filename?: string) {
    const index = this.#entries.findIndex(entry => entry[0] === String(name));
    this.delete(name);
    this.append(name, value, filename);
    const entry = this.#entries.pop();
    if (entry) this.#entries.splice(index < 0 ? this.#entries.length : index, 0, entry);
  }
  *entries(): IterableIterator<[string, FormValue]> { yield* this.#entries; }
  *keys() { for (const [name] of this.#entries) yield name; }
  *values() { for (const [, value] of this.#entries) yield value; }
  [Symbol.iterator]() { return this.entries(); }
  forEach(callback: (value: FormValue, name: string, form: FormData) => void, thisArg?: unknown) {
    for (const [name, value] of this) callback.call(thisArg, value, name, this);
  }
  get [Symbol.toStringTag]() { return "FormData"; }
}

export function multipart(form: FormData): Blob {
  const boundary = `----ink-${Math.random().toString(36).slice(2)}-${Date.now().toString(36)}`;
  const parts: BlobPart[] = [];
  const escape = (text: string) => text.replace(/\r\n|\r|\n/g, "\r\n").replace(/\r/g, "%0D").replace(/\n/g, "%0A").replace(/"/g, "%22");
  for (const [name, value] of form) {
    let header = `--${boundary}\r\nContent-Disposition: form-data; name="${escape(name)}"`;
    if (value instanceof File) {
      header += `; filename="${escape(value.name)}"\r\nContent-Type: ${value.type || "application/octet-stream"}`;
    }
    parts.push(`${header}\r\n\r\n`, typeof value === "string" ? value.replace(/\r\n|\r|\n/g, "\r\n") : value, "\r\n");
  }
  parts.push(`--${boundary}--\r\n`);
  return new Blob(parts, { type: `multipart/form-data; boundary=${boundary}` });
}

export function parseFormData(bytes: Uint8Array, contentType: string): FormData {
  const form = new FormData();
  if (/^application\/x-www-form-urlencoded(?:;|$)/i.test(contentType)) {
    for (const [name, value] of new URLSearchParams(new TextDecoder().decode(bytes))) form.append(name, value);
    return form;
  }
  const boundary = /^multipart\/form-data\s*;.*?boundary=(?:"([^"]+)"|([^;\s]+))/i.exec(contentType);
  if (!boundary) throw new TypeError("Response is not form data");
  const encoder = new TextEncoder();
  const delimiter = encoder.encode(`\r\n--${boundary[1] ?? boundary[2]}`);
  const find = (needle: Uint8Array, start: number) => {
    outer: for (let index = start; index <= bytes.length - needle.length; index++) {
      for (let offset = 0; offset < needle.length; offset++) if (bytes[index + offset] !== needle[offset]) continue outer;
      return index;
    }
    return -1;
  };
  let offset = find(delimiter.subarray(2), 0);
  if (offset < 0) throw new TypeError("Invalid multipart boundary");
  offset += delimiter.length - 2;
  while (bytes[offset] !== 45 || bytes[offset + 1] !== 45) {
    while (bytes[offset] === 32 || bytes[offset] === 9) offset++;
    if (bytes[offset] !== 13 || bytes[offset + 1] !== 10) throw new TypeError("Invalid multipart framing");
    const headersEnd = find(encoder.encode("\r\n\r\n"), offset + 2);
    if (headersEnd < 0 || headersEnd - offset > 16 * 1024) throw new TypeError("Invalid multipart headers");
    const headers = new TextDecoder().decode(bytes.subarray(offset + 2, headersEnd));
    const disposition = /^content-disposition:\s*form-data;(.+)$/im.exec(headers)?.[1];
    const name = disposition && /(?:^|;)\s*name="([^"]*)"/i.exec(disposition)?.[1];
    const filename = disposition && /(?:^|;)\s*filename="([^"]*)"/i.exec(disposition)?.[1];
    const end = find(delimiter, headersEnd + 4);
    if (name === undefined || name === null || end < 0) throw new TypeError("Invalid multipart field");
    const value = bytes.subarray(headersEnd + 4, end);
    if (filename !== undefined && filename !== null) {
      const type = /^content-type:\s*([^\r\n]+)/im.exec(headers)?.[1] ?? "application/octet-stream";
      form.append(name, new File([value], filename, { type }));
    } else form.append(name, new TextDecoder().decode(value));
    offset = end + delimiter.length;
  }
  return form;
}

forms.encode = body => body instanceof FormData ? multipart(body) : undefined;
forms.parse = parseFormData;
