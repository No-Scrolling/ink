import { useRef } from "./fiber/core";

/** Tells Ink's compiler that only this component has the array and that its length stays, so that slots can be used like variables. In development, tells fast refresh which arrays to discard. */
declare const __inkSlots: ((slots: unknown[]) => unknown[]) | undefined;

function makeSlots(size: number): unknown[] {
  // A loop, so that an app which never calls `fill` does not carry it.
  const slots = new Array(size), empty = Symbol.for("react.memo_cache_sentinel");
  for (let i = 0; i < size; i++) slots[i] = empty;
  return slots;
}

/** React Compiler's per-component memo slots, retained across renders. */
export function c(size: number): unknown[] {
  const ref = useRef<unknown[]>(), slots = ref.current ??= makeSlots(size);
  return typeof __inkSlots === "function" ? __inkSlots(slots) : slots;
}
