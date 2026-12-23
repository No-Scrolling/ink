import { useMemo } from "./fiber/core";

/** React Compiler's per-component memo slots, retained across renders. */
export function c(size: number): unknown[] {
  return useMemo(() => {
    // A loop, so that an app which never calls `fill` does not carry it.
    const slots = new Array(size), empty = Symbol.for("react.memo_cache_sentinel");
    for (let i = 0; i < size; i++) slots[i] = empty;
    return slots;
  }, []);
}
