import { createElement, useState } from "./react";
import { useLayoutEffect } from "preact/hooks";
import type { TextProps } from "./index";

declare const __inkCommit: (operations: { op: "live"; id: number; value: number | null }[]) => void;
let nextId = 1;
const source = Symbol("ink.live");

export interface LiveValue {
  readonly [source]: { id: number; initial: number };
  /** Publish a safe integer without scheduling a component render. */
  set(value: number): void;
}

function integer(value: number) {
  if (!Number.isSafeInteger(value)) throw new RangeError("Expected a safe integer");
  return value;
}

/** A native integer shared by the owner's labels. Its initial value is read once. */
export function useLiveValue(initial: number): LiveValue {
  const [state] = useState(() => {
    const id = nextId++;
    let disposed = false;
    const value: LiveValue = {
      [source]: { id, initial: integer(initial) },
      set(value) {
        if (!disposed) __inkCommit([{ op: "live", id, value: integer(value) }]);
      },
    };
    function attach() {
      disposed = false;
      return () => {
        disposed = true;
        __inkCommit([{ op: "live", id, value: null }]);
      };
    }
    return { value, attach };
  });
  // Activity hides subscribers while keeping their owner mounted.
  useLayoutEffect(state.attach, [state]);
  return state.value;
}

type LiveTextProps = Pick<TextProps, "width" | "size" | "align" | "maxLines" | "tabularNumbers" | "weight" | "letterSpacing" | "lineHeight" | "strikethrough"> & {
  value: LiveValue;
  prefix?: string;
  suffix?: string;
};

export function LiveText({ value, prefix = "", suffix = "", ...style }: LiveTextProps) {
  return createElement("Text", { ...style, inkLive: { ...value[source], prefix, suffix } });
}
