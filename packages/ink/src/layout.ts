import { createContext, createElement, useContext, type ReactNode } from "./react";
import type { FileLayout, FileRoute } from "./file-router";
import { provide, type Entry, type Router } from "./navigation";

export type Layout = {
  content: ReactNode;
  group: FileLayout;
  /** The entries of the pages of this layout and those below it. */
  local: Entry[];
  activePath: string;
  renderPage: (route: FileRoute, entry: Entry) => ReactNode;
  fallback: ReactNode;
  router: Router;
};

// Installed by a PURE call rather than a statement, so that a program which never reads it drops both.
function createLayoutContext() {
  const context = createContext<Layout | null>(null);
  provide.layout = (layout, child) => createElement(context.Provider, { value: layout }, child);
  return context;
}
export const LayoutContext = /* @__PURE__ */ createLayoutContext();

export function Slot() {
  const layout = useContext(LayoutContext);
  if (!layout) throw new Error("Slot belongs in an app/_layout.tsx file");
  return layout.content;
}
