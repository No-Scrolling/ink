import { createElement, useLayoutEffect, useMemo, useRef, useState, type ReactElement, type ReactNode } from "./react";
import { onNativeMessage } from "./native";
import { router } from "./press";
import type { PathParams } from "./route-path";

type Json = null | boolean | number | string | Json[] | { [key: string]: Json };
export type Params = Record<string, Json>;
export type Destination = string | { path: string; params?: Params };
export type Entry = { key: number; path: string; params: Params; tabGroup?: object; unavailable?: boolean; page?: ReactElement; task?: string };
type NavigationAction = { type: "back" } | { type: "push" | "swap" | "open"; destination: Destination } | { type: "switch"; destination: Destination; restart?: boolean } | { type: "present"; page: ReactElement };
let dispatch: ((action: NavigationAction) => void) | undefined;
let beforeBack: ((proceed: () => void) => void) | undefined;
// Counts navigation requests, so a `proceed` from before a later navigation cannot pop its page.
let navigations = 0;
let openNativeRoute: ((destination: Destination) => void) | undefined;
let pendingNativeRoute: Destination | undefined;
// A device's Home button, such as the one drawn around an app in the browser.
onNativeMessage("home", () => {
  if (dispatch) home();
});

/** The task `switchTo` gives a destination: its path's first segment, so `/` is the home screen's. */
const taskOf = (path: string) => path.split("/")[1] ?? "";

/**
 * The task each entry belongs to. `switchTo` starts one; every other page joins the task of the page
 * it opened over, so an app that only pushes pages is one task.
 */
function tasks(entries: readonly Entry[]) {
  const result: string[] = [];
  for (const entry of entries) result.push(entry.task ?? result.at(-1) ?? "");
  return result;
}
onNativeMessage("navigate", message => {
  if (typeof message.path !== "string" || !message.path.startsWith("/")) return;
  const params = message.params;
  if (params !== undefined && (typeof params !== "object" || params === null || Array.isArray(params))) return;
  const destination: Destination = { path: message.path, params: params as Params | undefined };
  navigations++;
  if (openNativeRoute) openNativeRoute(destination);
  else pendingNativeRoute = destination;
});
/** `useRouteParams`, and `Slot` or `Tabs`, install these: a program without them carries neither context. */
export const provide: {
  params?: (params: Params, child: ReactNode) => ReactNode;
  layout?: (layout: any, child: ReactNode) => ReactNode;
} = {};
export const withParams = (params: Params, child: ReactNode) => provide.params ? provide.params(params, child) : child;

export type Router = {
  routes: ReadonlySet<string>;
  setEntries: (update: (current: Entry[]) => Entry[]) => void;
  tabGroups?: Map<object, readonly string[]>;
  /** Tabs sets this: a new entry in its tab group, or the whole stack with that group switched to it. */
  place?: (current: Entry[], entry: Entry) => Entry | Entry[];
};

function send(action: NavigationAction) {
  if (!dispatch) throw new Error("Navigation is unavailable before the app mounts");
  navigations++;
  dispatch(action);
}

export type CheckedDestination<D extends Destination> = D extends string
  ? keyof PathParams<D> extends never ? D : never
  : D extends { path: infer Path extends string }
    ? keyof PathParams<Path> extends never ? D : D & { params: { [Key in keyof PathParams<Path>]: string | number } }
    : never;

export function navigate<const D extends Destination>(destination: D & CheckedDestination<D>) { send({ type: "push", destination }); }
router.navigate = destination => send({ type: "push", destination });
export function replace<const D extends Destination>(destination: D & CheckedDestination<D>) { send({ type: "swap", destination }); }
/**
 * Shows a task as it was left, as a phone switches between open apps: the task named by the
 * destination's first segment, with the pages opened within it, moves to the top, or the destination
 * opens as a new task if there is none. Back stays within a task, so its first page has none. With
 * `restart`, the task's pages close and the destination opens fresh, as an app that always starts on its first page does.
 */
export function switchTo<const D extends Destination>(destination: D & CheckedDestination<D>, options?: { restart?: boolean }) {
  send({ type: "switch", destination, restart: options?.restart });
}
/** Shows the home screen, `/`, as a phone's Home button does, leaving other tasks as they are. */
export function home() { switchTo("/"); }
export function back() {
  const handler = beforeBack;
  const at = navigations;
  let used = false;
  const proceed = () => {
    if (used || navigations !== at || handler && beforeBack !== handler) return;
    used = true;
    send({ type: "back" });
  };
  if (handler) handler(proceed);
  else proceed();
}

/** Intercepts Back while this page is visible, for example to save before leaving. */
export function useBeforeBack(handler: (proceed: () => void) => void) {
  const current = useRef(handler);
  useLayoutEffect(() => { current.current = handler; });
  useLayoutEffect(() => {
    const intercept = (proceed: () => void) => current.current(proceed);
    beforeBack = intercept;
    return () => { if (beforeBack === intercept) beforeBack = undefined; };
  }, []);
}

export function presentPage(page: ReactElement) { send({ type: "present", page }); }

/** `ink/dynamic-routes` replaces this when a route takes a parameter. */
export const resolver = {
  resolve(routes: ReadonlySet<string>, destination: Destination): { path: string; params: Params } {
    const target = typeof destination === "string" ? { path: destination, params: undefined } : destination;
    if (!routes.has(target.path)) throw new Error(`Unknown route: ${target.path}`);
    return { path: target.path, params: { ...target.params } };
  },
};

export function NavigationStack({ routes, renderEntries, initialDestination }: {
  routes: ReadonlySet<string>;
  renderEntries: (entries: Entry[], router: Router) => ReactNode;
  initialDestination?: Destination;
}) {
  const [entries, setEntries] = useState<Entry[]>(() => {
    const start = { key: 0, path: "/", params: {} };
    if (initialDestination === undefined) return [start];
    const target = resolver.resolve(routes, initialDestination);
    return target.path === "/" ? [{ ...start, ...target }] : [start, { key: 1, ...target }];
  });
  const nextKey = useRef(initialDestination === undefined ? 1 : 2);
  const router = useMemo<Router>(() => ({ routes, setEntries }), [routes]);
  useLayoutEffect(() => {
    if (dispatch) throw new Error("An Ink app can mount one router");
    dispatch = action => {
      if (action.type === "back") {
        setEntries(current => current.length > 1 ? current.slice(0, -1) : current);
        return;
      }
      if (action.type === "present") {
        const key = nextKey.current++;
        setEntries(current => [...current, { key, path: "", params: {}, page: action.page }]);
        return;
      }
      const target = resolver.resolve(routes, action.destination);
      const entry = { key: nextKey.current++, ...target };
      setEntries(current => {
        if (action.type === "switch") {
          const task = taskOf(target.path);
          // Reordering would change what each page inherits its task from, so each keeps its own.
          const owners = tasks(current);
          const placed = current.map((entry, index) => ({ ...entry, task: owners[index] }));
          const kept = placed.filter(entry => entry.task !== task);
          if (kept.length < current.length && !action.restart) return [...kept, ...placed.filter(entry => entry.task === task)];
          // Placed on an empty stack, the entry only joins its tab group.
          const first = router.place?.([], entry) ?? entry;
          return [...kept, ...(Array.isArray(first) ? first : [first]).map(entry => ({ ...entry, task }))];
        }
        const next = router.place ? router.place(current, entry) : entry;
        if (Array.isArray(next)) return next;
        if (action.type === "open") return current[0].path === next.path ? [next] : [current[0], next];
        return action.type === "swap" ? [...current.slice(0, -1), { ...next, task: current.at(-1)?.task }] : [...current, next];
      });
    };
    openNativeRoute = destination => {
      const path = typeof destination === "string" ? destination : destination.path;
      try { resolver.resolve(routes, destination); } catch {
        setEntries(current => [current[0], {
          key: nextKey.current++, path, params: {}, unavailable: true,
        }]);
        return;
      }
      dispatch?.({ type: "open", destination });
    };
    if (pendingNativeRoute !== undefined) {
      const path = pendingNativeRoute;
      pendingNativeRoute = undefined;
      openNativeRoute(path);
    }
    return () => { dispatch = undefined; openNativeRoute = undefined; };
  }, [routes, router]);
  // Back stays within the task on top, so each task's first page has none.
  const owners = tasks(entries);
  const nativeProps = { onBack: entries.length > 1 && owners.at(-1) === owners.at(-2) ? back : undefined };
  return createElement("Navigator", nativeProps, renderEntries(entries, router));
}
