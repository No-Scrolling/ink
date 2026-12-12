import { callNative } from "./native";

declare const __inkNextId: () => number;
type Field<T> = Extract<keyof T, string>;
export type CollectionQuery<T> = {
  search?: string;
  sort?: Field<T>;
  descending?: boolean;
  offset?: number;
  limit?: number;
  signal?: AbortSignal;
};

export interface Collection<T> {
  /** Returns one page, defaulting to 64 rows. Equal sort values keep insertion order. */
  query(options?: CollectionQuery<T>): Promise<{ items: readonly T[]; total: number }>;
  /** Replace existing keys in place and append new keys in the same atomic patch. */
  upsert(rows: readonly T[]): Promise<void>;
  remove(keys: readonly string[]): Promise<void>;
  close(): Promise<void>;
}

type Source = {
  id: number;
  key: string;
  revision(): number;
  subscribe(listener: () => void): () => void;
  snapshot(params: object, signal: AbortSignal): Promise<string>;
  page(params: object, signal: AbortSignal): Promise<string>;
};
const sources = /* @__PURE__ */ new WeakMap<object, Source>();

export function collectionSource(collection: object) {
  const source = sources.get(collection);
  if (!source) throw new TypeError("Expected an Ink collection");
  return source;
}

export type CollectionOptions<T> = {
  key: Field<T>;
  searchFields?: readonly Field<T>[];
  signal?: AbortSignal;
};

/** Read an imported catalogue on the collection worker. Edits stay in memory. */
export async function openCollection<T extends object>(
  asset: string,
  options: CollectionOptions<T>,
): Promise<Collection<T>> {
  if (typeof asset !== "string") throw new TypeError("Expected an imported collection asset");
  return initialise(options, { asset });
}

/** Copy JSON records into a foreground worker. Search matches lowercased text
 * across the selected fields. Call close when the catalogue is no longer needed. */
export function createCollection<T extends object>(
  items: readonly T[],
  options: CollectionOptions<T>,
): Promise<Collection<T>> {
  return initialise(options, { items });
}

/** @internal Keep SQL results on the native side of the bridge. */
export function databaseCollection<T extends object>(database: object, options: CollectionOptions<T>) {
  return initialise(options, { database });
}

/** @internal Read a private snapshot without transferring its records to JavaScript. */
export function savedCollection<T extends object>(saved: string, options: CollectionOptions<T>) {
  if (typeof saved !== "string") throw new TypeError("Expected a collection name");
  return initialise(options, { saved });
}

async function initialise<T extends object>(
  options: CollectionOptions<T>,
  source: { items: readonly T[] } | { asset: string } | { database: object } | { saved: string },
): Promise<Collection<T>> {
  if (options.signal?.aborted) throw options.signal.reason;
  const id = __inkNextId();
  const request = (operation: string, params: object, signal?: AbortSignal) =>
    callNative("ink.collection", operation, { id, ...params }, { signal });
  try {
    const definition = { key: options.key, fields: options.searchFields ?? [] };
    if ("items" in source) {
      await request("open", definition, options.signal);
      // Await each page so input and cancellation can run between transfers.
      for (let start = 0; start < source.items.length; start += 128) {
        await request("write", { insert: true, rows: source.items.slice(start, start + 128) }, options.signal);
      }
    } else {
      await request("open", { ...definition, ...source }, options.signal);
    }
  } catch (error) {
    await request("close", {}).catch(() => {});
    throw error;
  }
  const listeners = new Set<() => void>();
  let revision = 0;
  function changed() {
    revision++;
    for (const listener of listeners) listener();
  }
  const collection: Collection<T> = {
    async query({ search = "", sort, descending = false, offset = 0, limit = 64, signal } = {}) {
      return JSON.parse(await request("query", { search, sort, descending, offset, limit }, signal));
    },
    async upsert(rows) { await request("write", { rows }); changed(); },
    async remove(keys) { await request("remove", { keys }); changed(); },
    async close() { await request("close", {}); },
  };
  sources.set(collection, {
    id,
    key: options.key,
    revision: () => revision,
    subscribe(listener) {
      listeners.add(listener);
      return () => listeners.delete(listener);
    },
    snapshot: (params, signal) => request("snapshot", params, signal),
    page: (params, signal) => request("query", params, signal),
  });
  return collection;
}
