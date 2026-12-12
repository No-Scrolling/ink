import { createElement, useMemo, useState } from "./react";
import { useLayoutEffect } from "preact/hooks";
import type { ReactNode } from "react";
import type { IconAsset, TextProps } from "./index";

type LiveUpdate = { op: "live"; id: number; value: number | null } | { op: "livestep"; id: number; step: number };
declare const __inkCommit: (operations: LiveUpdate[]) => void;
let nextId = 1;
const source = /* @__PURE__ */ Symbol("ink.live");

type Source = { id: number; initial: number };
type Operator = "add" | "subtract" | "multiply" | "min" | "max";
type Expression = { source: Source } | { constant: number } | { binary: [Operator, Expression, Expression] };

export interface LiveExpression {
  readonly [source]: Expression;
}

export interface LiveValue extends LiveExpression {
  readonly [source]: { source: Source };
  /** Publish a safe integer without scheduling a component render. */
  set(value: number): void;
}

function integer(value: number) {
  if (!Number.isSafeInteger(value)) throw new RangeError("Expected a safe integer");
  return value;
}

function operand(value: LiveExpression | number): Expression {
  return typeof value === "number" ? { constant: integer(value) } : value[source];
}

function binary(op: Operator) {
  return (left: LiveExpression | number, right: LiveExpression | number): LiveExpression =>
    ({ [source]: { binary: [op, operand(left), operand(right)] } });
}

/** Integer expressions evaluated by Ink. Each operation clamps to the safe integer range. */
export const live = {
  add: /* @__PURE__ */ binary("add"),
  subtract: /* @__PURE__ */ binary("subtract"),
  multiply: /* @__PURE__ */ binary("multiply"),
  min: /* @__PURE__ */ binary("min"),
  max: /* @__PURE__ */ binary("max"),
};

/** A native integer shared by the owner's labels. Its initial value is read once. */
export function useLiveValue(initial: number): LiveValue {
  const [state] = useState(() => {
    const id = nextId++;
    let disposed = false;
    const value: LiveValue = {
      [source]: { source: { id, initial: integer(initial) } },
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
  value: LiveExpression;
  /** Render seconds as minutes and two-digit seconds. */
  format?: "integer" | "duration";
  prefix?: string;
  suffix?: string;
};

export function LiveText({ value, prefix = "", suffix = "", format = "integer", ...style }: LiveTextProps) {
  const inkLive = useMemo(() => ({ value: value[source], prefix, suffix, format }), [value, prefix, suffix, format]);
  return createElement("Text", { ...style, inkLive });
}

type LiveButtonProps = {
  value: LiveValue;
  step?: number;
  children?: ReactNode;
  disabled?: boolean;
  selected?: boolean;
  icon?: IconAsset;
  onLongPress?: () => void;
};

/** @internal */
export function compiledTick(value: LiveValue, step: number) {
  __inkCommit([{ op: "livestep", id: value[source].source.id, step }]);
}

/** @internal */
export function compiledStep(value: LiveValue, step: number) {
  return { ...value[source].source, step: integer(step) };
}

/** Apply a signed step directly on the input thread, even while JavaScript is busy. */
export function LiveButton({ value, step = 1, ...props }: LiveButtonProps) {
  const inkAction = useMemo(() => compiledStep(value, step), [value, step]);
  return createElement("Button", { ...props, inkAction });
}
