/// <reference lib="es2024.string" />
// The URL and URLSearchParams classes. Rust parses URLs; see `crates/ink-runtime/src/url.rs`.
declare const __inkUrl: (operation: number, input: string, base?: string) => string | null;

// A template literal converts as Web IDL does: it prefers `toString` and rejects symbols.
const usv = (value: unknown) => `${value}`.toWellFormed();
function required(count: number, needed: number) {
  if (count < needed) throw new TypeError(`${needed} argument${needed > 1 ? "s" : ""} required, but only ${count} present`);
}

// Splits a serialised URL. Its components are numbered as the setters of `__inkUrl` are.
const components = /^([^:]*:)(?:\/\/(?:([^:@/?#]*)(?::([^@/?#]*))?@)?((\[[^\]]*\]|[^:/?#]*)(?::(\d*))?)|\/\.(?=\/\/))?([^?#]*)(\?[^#]*)?(#.*)?$/;
const names = ["protocol", "username", "password", "host", "hostname", "port", "pathname", "search", "hash"] as const;
const SEARCH = 8;

const reset = Symbol(), changed = Symbol();

export class URL {
  #href: string;
  #match: RegExpExecArray | null = null;
  #params?: URLSearchParams;
  // What `search` was last set to, which parameters made later are read from.
  #query?: string;

  constructor(url: string | URL, base?: string | URL) {
    required(arguments.length, 1);
    const input = usv(url);
    let against: string | undefined;
    if (base !== undefined) {
      against = usv(base);
      if (__inkUrl(0, against) === null) throw new TypeError(`Invalid base URL: ${against}`);
    }
    const href = __inkUrl(0, input, against);
    if (href === null) throw new TypeError(`Invalid URL: ${input}`);
    this.#href = href;
  }
  static parse(url: string | URL, base?: string | URL): URL | null {
    required(arguments.length, 1);
    const input = usv(url), against = base === undefined ? undefined : usv(base);
    try { return new URL(input, against); } catch { return null; }
  }
  static canParse(url: string | URL, base?: string | URL): boolean {
    required(arguments.length, 1);
    return __inkUrl(0, usv(url), base === undefined ? undefined : usv(base)) !== null;
  }

  #part(index: number): string {
    this.#match ??= components.exec(this.#href)!;
    const part = this.#match[index] ?? "";
    return part === "?" || part === "#" ? "" : part;
  }
  #replace(href: string) {
    this.#href = href;
    this.#match = null;
  }
  #set(index: number, value: string) {
    const input = usv(value);
    this.#replace(__inkUrl(index, input, this.#href)!);
    if (index !== SEARCH) return;
    // The parameters come from the new input, not from the query it is encoded into.
    const query = input[0] === "?" ? input.slice(1) : input;
    if (this.#params) this.#params[reset](query);
    else this.#query = query;
  }

  get href() { return this.#href; }
  set href(value) {
    const input = usv(value);
    const href = __inkUrl(0, input);
    if (href === null) throw new TypeError(`Invalid URL: ${input}`);
    this.#replace(href);
    this.#query = undefined;
    this.#params?.[reset](this.search.slice(1));
  }
  toString() { return this.#href; }
  toJSON() { return this.#href; }
  get origin(): string {
    const protocol = this.#part(1);
    if (/^(?:ftp|https?|wss?):$/.test(protocol)) return `${protocol}//${this.#part(4)}`;
    if (protocol === "blob:") {
      const inner = URL.parse(this.pathname);
      if (inner && /^https?:$/.test(inner.protocol)) return inner.origin;
    }
    return "null";
  }
  get searchParams(): URLSearchParams {
    if (!this.#params) {
      this.#params = new URLSearchParams();
      this.#params[reset](this.#query ?? this.search.slice(1));
      this.#params[changed] = query => this.#replace(__inkUrl(SEARCH, query, this.#href)!);
    }
    return this.#params;
  }
  get [Symbol.toStringTag]() { return "URL"; }

  static {
    names.forEach((name, index) => Object.defineProperty(URL.prototype, name, {
      enumerable: true,
      configurable: true,
      get(this: URL) { return this.#part(index + 1); },
      set(this: URL, value: string) { this.#set(index + 1, value); },
    }));
  }
}
export interface URL {
  protocol: string; username: string; password: string; host: string; hostname: string;
  port: string; pathname: string; search: string; hash: string;
}

// The application/x-www-form-urlencoded parser and serialiser.
// Only a run which is not UTF-8 needs the replacing decoder.
function decodeRun(run: string) {
  try { return decodeURIComponent(run); }
  catch { return new TextDecoder("utf-8", { ignoreBOM: true }).decode(Uint8Array.from(run.slice(1).split("%"), byte => parseInt(byte, 16))); }
}
function decode(text: string): string {
  if (text.includes("+")) text = text.replaceAll("+", " ");
  return text.includes("%") ? text.replace(/(?:%[\da-fA-F]{2})+/g, decodeRun) : text;
}
const encode = (text: string) => encodeURIComponent(text)
  .replace(/[!'()~]|%20/g, match => match === "%20" ? "+" : `%${match.charCodeAt(0).toString(16).toUpperCase()}`);

type Pair = [string, string];
export class URLSearchParams implements Iterable<Pair> {
  #list: Pair[] = [];
  declare [changed]?: (query: string) => void;

  constructor(init: string | Iterable<Iterable<string>> | Record<string, string> = "") {
    if (init !== null && (typeof init === "object" || typeof init === "function")) {
      if (Symbol.iterator in init && init[Symbol.iterator] != null) {
        for (const item of init as Iterable<Iterable<string>>) {
          if (item === null || typeof item !== "object" && typeof item !== "function") throw new TypeError("URLSearchParams requires name/value pairs");
          const pair = Array.from(item, usv);
          if (pair.length !== 2) throw new TypeError("URLSearchParams requires name/value pairs");
          this.#list.push([pair[0], pair[1]]);
        }
      } else {
        const record = new Map<string, string>();
        for (const key of Reflect.ownKeys(init)) {
          if (Object.getOwnPropertyDescriptor(init, key)?.enumerable) record.set(usv(key), usv((init as Record<PropertyKey, string>)[key]));
        }
        this.#list = Array.from(record);
      }
    } else {
      const text = usv(init);
      this[reset](text[0] === "?" ? text.slice(1) : text);
    }
  }
  [reset](query: string) {
    this.#list = [];
    for (const pair of query.split("&")) {
      if (!pair) continue;
      const equals = pair.indexOf("=");
      this.#list.push(equals < 0 ? [decode(pair), ""] : [decode(pair.slice(0, equals)), decode(pair.slice(equals + 1))]);
    }
  }
  #update() { this[changed]?.(this.toString()); }

  get size() { return this.#list.length; }
  append(name: string, value: string) {
    required(arguments.length, 2);
    this.#list.push([usv(name), usv(value)]);
    this.#update();
  }
  delete(name: string, value?: string) {
    required(arguments.length, 1);
    const key = usv(name), only = value === undefined ? undefined : usv(value);
    this.#list = this.#list.filter(pair => pair[0] !== key || only !== undefined && pair[1] !== only);
    this.#update();
  }
  get(name: string): string | null {
    required(arguments.length, 1);
    const key = usv(name);
    return this.#list.find(pair => pair[0] === key)?.[1] ?? null;
  }
  getAll(name: string): string[] {
    required(arguments.length, 1);
    const key = usv(name);
    return this.#list.filter(pair => pair[0] === key).map(pair => pair[1]);
  }
  has(name: string, value?: string) {
    required(arguments.length, 1);
    const key = usv(name), only = value === undefined ? undefined : usv(value);
    return this.#list.some(pair => pair[0] === key && (only === undefined || pair[1] === only));
  }
  set(name: string, value: string) {
    required(arguments.length, 2);
    const key = usv(name), text = usv(value);
    const first = this.#list.findIndex(pair => pair[0] === key);
    if (first < 0) this.#list.push([key, text]);
    else {
      this.#list = this.#list.filter((pair, index) => index <= first || pair[0] !== key);
      this.#list[first] = [key, text];
    }
    this.#update();
  }
  sort() {
    this.#list.sort((a, b) => a[0] < b[0] ? -1 : a[0] > b[0] ? 1 : 0);
    this.#update();
  }
  toString() { return this.#list.map(pair => `${encode(pair[0])}=${encode(pair[1])}`).join("&"); }
  forEach(callback: (value: string, name: string, params: URLSearchParams) => void, thisArg?: unknown) {
    required(arguments.length, 1);
    if (typeof callback !== "function") throw new TypeError("The callback is not a function");
    for (const [name, value] of this) callback.call(thisArg, value, name, this);
  }
  *entries(): IterableIterator<Pair> {
    // Reads the list afresh, so that changes during iteration are seen.
    for (let index = 0; index < this.#list.length; index++) yield [this.#list[index][0], this.#list[index][1]];
  }
  *keys() { for (let index = 0; index < this.#list.length; index++) yield this.#list[index][0]; }
  *values() { for (let index = 0; index < this.#list.length; index++) yield this.#list[index][1]; }
  [Symbol.iterator]() { return this.entries(); }
  get [Symbol.toStringTag]() { return "URLSearchParams"; }
}
