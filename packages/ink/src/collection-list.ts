import { createElement, useContext, useLayoutEffect, useRef, useState, useSyncExternalStore, type ReactNode } from "./react";
import { collectionSource, type Collection, type CollectionQuery } from "./collection";
import { collectionPlan, type CollectionPlan } from "./native-list";
import { NativeError } from "./native";
import { ScrollToEndContext, useWindowRows } from "./scroll";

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
  request?: number;
  keys: string[];
  onWindow(start: number, end: number, revision: number, visible?: number): void;
};

// Keep a few rows beyond the engine's overscan on both sides.
const initialSize = 48;
const margin = 12;

export function CollectionList<T extends object>(props: CollectionListProps<T>) {
  // Keys are unique within one collection. Discard anchors and measurements
  // when the same component switches to an unrelated catalogue.
  const source = collectionSource(props.collection);
  const { gap = 47 } = props;
  if (!Number.isFinite(gap) || gap < 0) throw new Error("List gap must be finite and non-negative");
  const plan = typeof __inkReleaseCollectionRows === "function" && collectionPlan(props.renderItem);
  if (plan) return createElement(CompiledCollection<T>, { ...props, plan, key: source.id + ":" + plan.template });
  return createElement(CollectionWindow<T>, { ...props, key: source.id });
}

declare const __inkNextId: () => number;
declare const __inkReleaseCollectionRows: (token: number) => void;

async function retryBusy(signal: AbortSignal, read: () => Promise<string>) {
  for (let delay = 4; !signal.aborted; delay = Math.min(delay * 2, 128)) {
    try {
      return await read();
    } catch (error) {
      // Cancelled requests can briefly occupy all four worker slots.
      if (!(error instanceof NativeError && error.kind === "busy" && error.retryable)) throw error;
      await new Promise(resolve => setTimeout(resolve, delay));
    }
  }
  throw signal.reason;
}

function CompiledCollection<T extends object>({ plan, ...props }: CollectionListProps<T> & { plan: CollectionPlan<T> }) {
  const { collection, search = "", sort, descending = false, gap = 47, initialPosition, followEnd, measurementKey } = props;
  const source = collectionSource(collection);
  const version = useSyncExternalStore(source.subscribe, source.revision);
  const [view, setView] = useState<{ token: number; total: number } | "react">();
  const [failure, setFailure] = useState<Error>();
  const requestEnd = useContext(ScrollToEndContext);
  const initial = useRef(true);
  // Keep the previous snapshot alive until the replacement reaches the scene.
  const held = useRef(new Set<number>());
  useLayoutEffect(() => () => {
    for (const token of held.current) __inkReleaseCollectionRows(token);
  }, []);
  useLayoutEffect(() => {
    if (view === "react") return;
    const token = __inkNextId();
    const controller = new AbortController();
    const { signal } = controller;
    const query = { token, search, sort, descending, textFields: plan.textFields };
    void retryBusy(signal, () => source.snapshot(query, signal)).then(result => {
      if (signal.aborted || version !== source.revision()) return;
      if (result === "react") {
        setView("react");
        return;
      }
      held.current.add(token);
      setView({ token, total: Number(result) });
    }, error => {
      if (!signal.aborted && version === source.revision()) setFailure(error);
    });
    return () => {
      controller.abort();
      if (!held.current.has(token)) __inkReleaseCollectionRows(token);
    };
  }, [source, version, search, sort, descending, measurementKey, plan.template]);
  useLayoutEffect(() => {
    if (!view) return;
    for (const token of held.current) {
      if (view !== "react" && token === view.token) continue;
      __inkReleaseCollectionRows(token);
      held.current.delete(token);
    }
    if (view !== "react" && initial.current && view.total > 0) {
      initial.current = false;
      if (initialPosition === "end") requestEnd?.();
    }
  }, [view, initialPosition, requestEnd]);
  if (failure) throw failure;
  if (!view) return null;
  if (view === "react") return createElement(CollectionWindow<T>, props);
  const nativeProps = {
    collectionSnapshot: view.token, keyField: source.key, template: plan.template,
    gap, followEnd, initialEnd: initialPosition === "end", indexedRowEvents: true,
    onRowEvent(item: T, target: number, name: string, index: number, ...args: unknown[]) {
      plan.actions(item, index)[target + ":" + name]?.(...args);
    },
  };
  return createElement("NativeList", nativeProps);
}

function CollectionWindow<T extends object>(props: CollectionListProps<T>) {
  const {
    collection, search = "", sort, descending = false, gap = 47,
    initialPosition = "start", followEnd, measurementKey,
  } = props;
  const source = collectionSource(collection);
  const version = useSyncExternalStore(source.subscribe, source.revision);
  const [view, setView] = useState<View<T>>();
  const [failure, setFailure] = useState<Error>();
  const counter = useRef(0);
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
    let loaded: Page<T> | undefined;
    let pending: { start: number; end: number } | undefined;
    const query = { search, sort, descending };
    const oldStart = view?.offset ?? 0;
    const oldKeys = view?.keys;

    function onWindow(start: number, end: number, eventRevision: number, visible?: number) {
      if (!active || revision !== eventRevision || version !== source.revision()) return;
      if (visible !== undefined && oldKeys) {
        const before = visible - oldStart;
        const anchor = oldKeys[before];
        if (anchor !== undefined) {
          void load(oldStart, oldKeys.length, anchor, before);
          return;
        }
      }
      if (loaded && start >= loaded.offset && end <= loaded.offset + loaded.items.length) {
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
      const previous = loaded;
      if (previous) offset = Math.min(offset, Math.max(0, previous.total - count));
      pending = { start: offset, end: offset + count };
      const current = () => !signal.aborted && version === source.revision();
      async function read(offset: number, limit: number, window: Window = { before: 0, from_end: false }): Promise<Page<T>> {
        return JSON.parse(await retryBusy(signal, () => source.page({ ...query, offset, limit, window }, signal)));
      }
      try {
        // Reuse only records from this query and collection revision. Fetch
        // the missing prefix or suffix in chunks within both worker limits.
        const page: Page<T> = previous
          ? { offset, total: previous.total, items: [] }
          : await read(offset, Math.min(count, 512), { anchor, before, from_end: fromEnd });
        const end = Math.min(page.offset + count, page.total);
        while (page.offset + page.items.length < end) {
          const start = page.offset + page.items.length;
          const local = previous ? start - previous.offset : -1;
          if (previous && local >= 0 && local < previous.items.length) {
            const stop = Math.min(previous.items.length, end - previous.offset);
            for (let i = local; i < stop; i++) page.items.push(previous.items[i]);
            continue;
          }
          const until = previous && local < 0 ? Math.min(previous.offset, end) : end;
          const next = await read(start, Math.min(512, until - start));
          if (!next.items.length || next.total !== page.total || next.offset !== start) return;
          page.items.push(...next.items);
        }
        if (!current()) return;
        loaded = page;
        pending = undefined;
        const keys = page.items.map(item => Reflect.get(item, source.key) as string);
        setView({ ...page, keys, revision, onWindow });
      } catch (error) {
        if (current()) setFailure(error instanceof Error ? error : new Error(String(error)));
      }
    }

    if (view?.total) {
      setView({ ...view, request: revision, onWindow });
    } else {
      void load(0, initialSize, undefined, 0, initial.current && initialPosition === "end");
    }
    return () => {
      active = false;
      controller?.abort();
    };
  }, [source, version, search, sort, descending, measurementKey]);

  const children = useWindowRows(props, view);
  if (failure) throw failure;
  if (!view) return null;
  return createElement("List", {
    keys: view.keys, windowTotal: view.total, start: view.offset, revision: view.revision,
    gap, followEnd, windowRequest: view.request, onWindow: view.onWindow,
  }, children);
}
