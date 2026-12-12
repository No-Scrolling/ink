import { createContext, createElement, useLayoutEffect, useRef, type ReactNode } from "./react";

export const ScrollToEndContext = /* @__PURE__ */ createContext<(() => void) | undefined>(undefined);

type Rows<T> = { revision: number; items: readonly T[]; keys: readonly string[]; offset?: number };

// Parent renders can change callbacks even when every key is identical.
export function useWindowRows<T>(
  props: { renderItem: (item: T, index: number) => ReactNode },
  rows: Rows<T> | undefined, start = 0, end = rows?.items.length ?? 0,
) {
  const previous = useRef<{ props: object; revision: number; start: number; children: ReactNode[] }>();
  const last = previous.current;
  const offset = rows?.offset ?? 0;
  const children: ReactNode[] = [];
  if (rows) {
    const reuse = last?.props === props && last.revision === rows.revision ? last : undefined;
    for (let i = start; i < end; i++) {
      const index = offset + i;
      children.push(reuse?.children[index - reuse.start]
        ?? createElement("Stack", { key: rows.keys[i], axis: "vertical", align: "stretch" }, props.renderItem(rows.items[i], index)));
    }
  }
  useLayoutEffect(() => {
    previous.current = rows && { props, revision: rows.revision, start: offset + start, children };
  });
  return children;
}
