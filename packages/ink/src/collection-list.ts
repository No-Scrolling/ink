import { createElement, useContext, useLayoutEffect, useRef, useState, useSyncExternalStore, type ReactNode } from "./react";
import { collectionSource, type Collection, type CollectionQuery } from "./collection";
import { NativeError } from "./native";
import { ScrollToEndContext } from "./scroll";

export type CollectionListProps<T extends object> = Pick<CollectionQuery<T>, "search" | "sort" | "descending"> & {
  collection: Collection<T>;
  renderItem: (item: T, index: number) => ReactNode;
  gap?: number;
  initialPosition?: "start" | "end";
  followEnd?: boolean;
  measurementKey?: string | number;
};

type Window = { anchor?: string; before: number; from_end: boolean };
type Page<T> = { items: T[]; total: number; offset: number };
type View<T> = Page<T> & {
  revision: number;
  keys: string[];
  onWindow(start: number, end: number, revision: number, visible: number): void;
};

// Keep a few rows beyond the engine's overscan on both sides.
const initialSize = 48;
const margin = 12;

export function CollectionList<T extends object>(props: CollectionListProps<T>) {
  // Keys are unique within one collection. Discard anchors and measurements
  // when the same component switches to an unrelated catalogue.
  const source = collectionSource(props.collection);
  return createElement(CollectionWindow<T>, { ...props, key: source.id });
}

function CollectionWindow<T extends object>({
  collection, renderItem, search = "", sort, descending = false, gap = 47,
  initialPosition = "start", followEnd, measurementKey,
}: CollectionListProps<T>) {
  if (!Number.isFinite(gap) || gap < 0) throw new Error("List gap must be finite and non-negative");
  const source = collectionSource(collection);
  const version = useSyncExternalStore(source.subscribe, source.revision);
  const [view, setView] = useState<View<T>>();
  const [failure, setFailure] = useState<Error>();
  const counter = useRef(0);
  const firstVisible = useRef(0);
  const requestEnd = useContext(ScrollToEndContext);
  const initial = useRef(true);
  useLayoutEffect(() => {
    if (!initial.current || !view?.total) return;
    initial.current = false;
    if (initialPosition === "end") requestEnd?.();
  }, [view, initialPosition, requestEnd]);

  useLayoutEffect(() => {
    const revision = ++counter.current;
    let active = true;
    let controller: AbortController | undefined;
    let range: { start: number; end: number } | undefined;
    let pending: typeof range;
    const query = { search, sort, descending };

    function onWindow(start: number, end: number, eventRevision: number, visible: number) {
      if (!active || revision !== eventRevision || version !== source.revision()) return;
      firstVisible.current = visible;
      if (range && start >= range.start && end <= range.end) {
        controller?.abort();
        pending = undefined;
        return;
      }
      if (pending && start >= pending.start && end <= pending.end) return;
      const offset = Math.max(0, start - margin);
      void load(offset, Math.max(initialSize, end + margin - offset));
    }

    async function load(offset: number, count: number, anchor?: string, before = 0, fromEnd = false) {
      controller?.abort();
      controller = new AbortController();
      const { signal } = controller;
      pending = { start: offset, end: offset + count };
      const current = () => !signal.aborted && version === source.revision();
      async function read(offset: number, limit: number, window: Window = { before: 0, from_end: false }): Promise<Page<T>> {
        for (let delay = 4; current(); delay = Math.min(delay * 2, 128)) {
          try {
            return JSON.parse(await source.page({ ...query, offset, limit, window }, signal));
          } catch (error) {
            // Cancelled requests can briefly occupy all four worker slots.
            if (!(error instanceof NativeError && error.kind === "busy" && error.retryable)) throw error;
            await new Promise(resolve => setTimeout(resolve, delay));
          }
        }
        throw signal.reason;
      }
      try {
        const page = await read(offset, Math.min(count, 512), { anchor, before, from_end: fromEnd });
        // The worker caps both the row count and the encoded message size.
        while (page.items.length < count && page.offset + page.items.length < page.total) {
          const start = page.offset + page.items.length;
          const limit = Math.min(512, count - page.items.length, page.total - start);
          const next = await read(start, limit);
          if (!next.items.length || next.total !== page.total || next.offset !== start) return;
          page.items.push(...next.items);
        }
        if (!current()) return;
        range = { start: page.offset, end: page.offset + page.items.length };
        pending = undefined;
        const keys = page.items.map(item => Reflect.get(item, source.key) as string);
        setView({ ...page, keys, revision, onWindow });
      } catch (error) {
        if (current()) setFailure(error instanceof Error ? error : new Error(String(error)));
      }
    }

    const pageStart = view?.offset ?? 0;
    const before = firstVisible.current - pageStart;
    const anchor = view?.keys[before];
    const offset = anchor === undefined ? Math.max(0, firstVisible.current - margin) : pageStart;
    const fromEnd = initial.current && initialPosition === "end";
    void load(offset, view?.keys.length || initialSize, anchor, anchor === undefined ? 0 : before, fromEnd);
    return () => {
      active = false;
      controller?.abort();
    };
  }, [source, version, search, sort, descending, measurementKey]);

  if (failure) throw failure;
  if (!view) return null;
  const children = view.items.map((item, index) =>
    createElement("Stack", { key: view.keys[index], axis: "vertical", align: "stretch" }, renderItem(item, view.offset + index)));
  return createElement("List", {
    keys: view.keys, windowTotal: view.total, start: view.offset, revision: view.revision,
    gap, followEnd, onWindow: view.onWindow,
  }, children);
}
