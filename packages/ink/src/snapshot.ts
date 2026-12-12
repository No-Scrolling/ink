import { useMemo, useSyncExternalStore } from "./react";
import type { ResourceSnapshot, ResourceSource } from "./resource";

export type Snapshot<T> =
  | { status: "loading" }
  | { status: "ready"; data: T }
  | { status: "error"; error: Error };

export interface SnapshotSource<T> {
  subscribe(listener: () => void): () => void;
  getSnapshot(): Snapshot<T>;
}

export function useSnapshot<T>(source: ResourceSource<T>): ResourceSnapshot<T>;
export function useSnapshot<T>(source: SnapshotSource<T>): Snapshot<T>;
export function useSnapshot(source: { subscribe(listener: () => void): () => void; getSnapshot(): unknown }): unknown {
  return useSyncExternalStore(source.subscribe, source.getSnapshot, source.getSnapshot);
}

// Compiled callers only observe ready.data through these own fields. Preserve
// normal subscriptions for accessors, missing properties and status transitions.
export function useSnapshotFields<T>(source: SnapshotSource<T>, fields: readonly string[]): Snapshot<T> {
  const { subscribe, getSnapshot } = source;
  const read = useMemo(() => {
    let previous: Snapshot<T> | undefined;
    return () => {
      const next = getSnapshot();
      if (previous === next) return next;
      if (previous && sameFields(previous, next, fields)) return previous;
      previous = next;
      return next;
    };
  }, [getSnapshot, fields]);
  return useSyncExternalStore(subscribe, read);
}

declare const __inkIsProxy: (value: unknown) => boolean;
const isProxy = typeof __inkIsProxy === "function" ? __inkIsProxy : undefined;

function readyData(snapshot: Snapshot<unknown>): object | undefined {
  if (isProxy?.(snapshot) || Object.getOwnPropertyDescriptor(snapshot, "status")?.value !== "ready") return;
  const data = Object.getOwnPropertyDescriptor(snapshot, "data")?.value;
  if (data && typeof data === "object" && !isProxy?.(data)) return data;
}

function sameFields(before: Snapshot<unknown>, after: Snapshot<unknown>, fields: readonly string[]) {
  const left = readyData(before);
  const right = readyData(after);
  if (!left || !right) return false;
  for (const field of fields) {
    const a = Object.getOwnPropertyDescriptor(left, field);
    const b = Object.getOwnPropertyDescriptor(right, field);
    // Methods can observe other properties through their receiver.
    if (!a || !b || !("value" in a && "value" in b) || typeof a.value === "function" || !Object.is(a.value, b.value))
      return false;
  }
  return true;
}
