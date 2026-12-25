/**
 * The reconciler. It renders synchronously from React elements straight into Ink's host tree.
 *
 * Everything an app might not use lives in another module, which gives its element type or its
 * class prototype a `Kind`. The core only knows function components, state, effects and host nodes.
 */
import { HostNode, update, textContent, hide, present } from "../host";
import { ELEMENT, Fragment, type Element, type Props } from "./element";
import { ROOT, HOST, TEXT, FUNCTION, FRAGMENT, SPECIAL, PORTAL } from "./tags";

declare const process: { env: { NODE_ENV: string } };

export { ROOT, HOST, TEXT, FUNCTION, FRAGMENT, SPECIAL, PORTAL };

/** What a module adds to the core for its own components. */
export type Kind = {
  tag: number;
  /** Render the fiber, or visit its children if only they changed. */
  work(fiber: Fiber): void;
  /** Called for a fiber which asked for it with `commit`, once in each phase. */
  commit?(fiber: Fiber, phase: number): void;
  /** A boundary takes an error from an effect or a lifecycle method. */
  catch?(fiber: Fiber, error: unknown): boolean;
};
/** A subtree whose effects are disconnected while it is not visible. */
export type Scope = { visible: boolean; shown: boolean; keepPassive: boolean; revealing: boolean; parent: Scope | null };
/** The context providers above a fiber, nearest first. */
export type Env = { context: unknown; value: unknown; next: Env | null };

export const STATE = 0, EFFECT = 1, MEMO = 2, REFERENCE = 3;
/** `EVENT` effects publish the latest effect event before anything else in a commit. */
export const INSERTION = 0, LAYOUT = 1, PASSIVE = 2, EVENT = 3;
export type StateHook = {
  type: 0; value: any; queue: unknown[] | null; reducer: (state: any, action: any) => any; dispatch: (action: any) => void;
};
export type EffectHook = {
  type: 1; phase: number; create: () => unknown; destroy: unknown;
  deps: readonly unknown[] | undefined; nextDeps: readonly unknown[] | undefined; pending: boolean; active: boolean;
};
export type MemoHook = { type: 2 | 3; value: unknown; deps: readonly unknown[] | undefined };
type Hook = StateHook | EffectHook | MemoHook;

export class Fiber {
  /** The props of the next render, and those of the last one which finished. */
  next: any;
  props: any = null;
  parent: Fiber | null;
  children: Fiber[] | null = null;
  node: HostNode | null = null;
  kind: Kind | null = null;
  hooks: Hook[] | null = null;
  state: any = null;
  env: Env | null;
  scope: Scope | null;
  /** The contexts which the last render read. */
  reads: unknown[] | null = null;
  ref: any = null;
  refCleanup: unknown = null;
  dirty = false;
  childDirty = false;
  /** Render even if the props and state are the same. */
  forced = false;
  /** What this commit has to do for the fiber. */
  flags = 0;
  unmounted = false;
  constructor(public tag: number, public type: any, public key: string | null, public index: number, next: any, parent: Fiber | null) {
    this.next = next;
    this.parent = parent;
    this.env = parent ? parent.env : null;
    this.scope = parent ? parent.scope : null;
  }
}

export const EFFECTS = 1, REF = 2, COMMIT = 4, DELETED = 8, SYNC = 16;

let rendering: Fiber | null = null;
let hookIndex = 0;
let renderUpdate = false;
let stateChanged = false;
let commits: Fiber[] = [];
let syncs: Fiber[] = [];
let passiveFibers: Fiber[] = [];
let passiveFlags: number[] = [];
let scheduled = false;
let working = false;
let batching = 0;
/** How many renders in a row were asked for while the one before committed. */
let nested = 0;
/** How many in a row the passive effects of the one before asked for. */
let repeated = 0;
/** Render at the next frame. Only an app with passive effects can loop through them and has this. */
let nextFrame: (() => void) | null = null;
const roots: Fiber[] = [];

/** Render everything again, as after an error boundary or a suspended render. */
export let forceRender = 0;
export function force(run: () => void) {
  forceRender++;
  try { run(); } finally { forceRender--; }
}
/** Whether two element types are the same component. Fast refresh replaces it. */
let sameType = (before: any, after: any) => before === after;
export function setSameType(compare: typeof sameType) { sameType = compare; }
export function mountedRoots() { return roots; }
export function currentFiber(): Fiber {
  if (!rendering) throw new Error("Invalid hook call. Hooks can only be called inside of the body of a function component.");
  return rendering;
}
export function isRendering() { return rendering !== null; }

// Scheduling

const NESTED_LIMIT = 50;
/** Fewer than the commits which the host queues, so that an endless loop cannot fill its queue and stop the app. */
const PACED_AFTER = 100;
const tooMany = () => new Error("Too many re-renders. Ink limits the number of renders to prevent an infinite loop.");

export function schedule(fiber: Fiber) {
  if (fiber.unmounted) return;
  if (nested > NESTED_LIMIT) {
    // Thrown where the update is made, so that a boundary around the component which loops can take it.
    nested = 0;
    throw tooMany();
  }
  invalidate(fiber);
  wake();
}
export function invalidate(fiber: Fiber) {
  fiber.dirty = true;
  for (let parent = fiber.parent; parent && !parent.childDirty; parent = parent.parent) parent.childDirty = true;
}
function waiting() {
  for (let i = 0; i < roots.length; i++) if (roots[i].dirty || roots[i].childDirty) return true;
  return false;
}
function wake() {
  if (scheduled || working || batching || !waiting()) return;
  scheduled = true;
  if (repeated > PACED_AFTER && nextFrame) nextFrame();
  else queueMicrotask(flush);
}

/** Render pending updates now, before returning to the caller. */
export function flush() {
  scheduled = false;
  if (working) return;
  working = true;
  let failure: { error: unknown } | undefined;
  try {
    do {
      // Updates from layout effects render before the screen changes.
      flushPassive();
      for (let i = 0; i < roots.length; i++) {
        const root = roots[i];
        if (!root.dirty && !root.childDirty) continue;
        try { work(root); } catch (error) {
          reset();
          rollback(0);
          settle(root);
          failure = { error };
        }
        commit();
      }
      nested = waiting() ? nested + 1 : 0;
    } while (nested);
    flushPassive();
  } finally {
    working = false;
  }
  repeated = waiting() ? repeated + 1 : 0;
  if (process.env.NODE_ENV === "development") {
    if (repeated === NESTED_LIMIT) console.error("Maximum update depth exceeded. This can happen when a component calls setState inside useEffect, but useEffect either doesn't have a dependency array, or one of the dependencies changes on every render.");
  }
  // What passive effects set renders in a job of its own, so that the host takes input in between.
  wake();
  if (failure) throw failure.error;
}

export function batched<T>(run: () => T): T {
  batching++;
  try { return run(); } finally {
    batching--;
    wake();
  }
}

/** Batch until the jobs which are already queued have run. */
export function hold() {
  batching++;
  queueMicrotask(() => {
    batching--;
    wake();
  });
}

export function flushSync<T>(run?: () => T): T {
  const result = run ? batched(run) : undefined;
  if (!working) flush();
  return result as T;
}

export function createRoot(node: HostNode): Fiber {
  const root = new Fiber(ROOT, null, null, 0, null, null);
  root.node = node;
  roots.push(root);
  return root;
}
export function updateRoot(root: Fiber, children: unknown) {
  root.next = { children };
  schedule(root);
  flush();
}

// An error which nothing catches stops the app, so the last screen is left as it is.
export function uncaught(error: unknown) {
  queueMicrotask(() => { throw error; });
}
export function handleError(fiber: Fiber, error: unknown) {
  // A boundary whose fallback fails every time does not get another turn.
  if (nested <= NESTED_LIMIT) for (let parent = fiber.parent; parent; parent = parent.parent) {
    if (!parent.unmounted && parent.kind?.catch?.(parent, error)) return;
  }
  uncaught(error);
}
/** Forget what a subtree asked for, when it is not going to be rendered. */
export function settle(fiber: Fiber) {
  fiber.dirty = fiber.childDirty = false;
  const children = fiber.children;
  if (children) for (let i = 0; i < children.length; i++) settle(children[i]);
}
/** Forget a render which threw. */
export function reset() {
  rendering = null;
  renderUpdate = false;
}

// Rendering

export function work(fiber: Fiber) {
  if (fiber.kind) return fiber.kind.work(fiber);
  switch (fiber.tag) {
    case FUNCTION:
      if (changed(fiber)) renderComponent(fiber, fiber.type, fiber.next);
      else visit(fiber);
      return;
    case HOST: return workHost(fiber);
    case TEXT:
      if (!fiber.node) fiber.node = hostNode(fiber, "#text", fiber.next);
      else if (fiber.next !== fiber.props) fiber.node.text = fiber.next;
      fiber.props = fiber.next;
      fiber.dirty = false;
      return;
    default:
      if (changed(fiber)) {
        fiber.dirty = fiber.forced = false;
        fiber.childDirty = false;
        reconcile(fiber, fiber.next.children);
        fiber.props = fiber.next;
        if (fiber.flags & SYNC && fiber.tag === ROOT) sync(fiber);
      } else visit(fiber);
  }
}

export function changed(fiber: Fiber) {
  return fiber.next !== fiber.props || fiber.dirty || forceRender > 0;
}

/** Render only what changed below a fiber which is itself the same. */
export function visit(fiber: Fiber) {
  if (!fiber.childDirty) return;
  fiber.childDirty = false;
  const children = fiber.children;
  if (!children) return;
  for (let i = 0; i < children.length; i++) {
    const child = children[i];
    if (child.dirty || child.childDirty) work(child);
  }
}

export function renderComponent(fiber: Fiber, render: (props: any, second?: any) => unknown, props: any, second?: unknown) {
  const propsChanged = fiber.next !== fiber.props || fiber.forced || forceRender > 0;
  fiber.dirty = fiber.forced = false;
  let children: unknown;
  stateChanged = false;
  for (let attempt = 0; ; attempt++) {
    if (attempt === 25) throw tooMany();
    rendering = fiber;
    hookIndex = 0;
    renderUpdate = false;
    fiber.reads = null;
    children = render(props, second);
    rendering = null;
    if (!renderUpdate) break;
  }
  // The same state as before: React leaves the children and effects alone.
  if (!propsChanged && !stateChanged) return visit(fiber);
  fiber.childDirty = false;
  reconcile(fiber, children);
  fiber.props = fiber.next;
  const hooks = fiber.hooks;
  if (!hooks) return;
  for (let i = 0; i < hooks.length; i++) {
    const hook = hooks[i];
    if (hook.type === EFFECT && hook.pending) return request(fiber, EFFECTS);
  }
}

/** Ask for this fiber to be handled when the render commits. */
export function request(fiber: Fiber, flag: number) {
  if (!(fiber.flags & ~SYNC)) commits.push(fiber);
  fiber.flags |= flag;
}
export function commitMark() { return commits.length; }
/** Commit what was asked for since `from` before everything since `to`. */
export function hoist(from: number, to: number) {
  commits.splice(to, 0, ...commits.splice(from));
}
/** Drop what an abandoned render asked for, keeping what it removed. */
export function rollback(mark: number) {
  let length = mark;
  for (let i = mark; i < commits.length; i++) {
    const fiber = commits[i];
    if (fiber.flags & DELETED) commits[length++] = fiber;
    else fiber.flags &= SYNC;
  }
  commits.length = length;
}

function hostNode(fiber: Fiber, type: string, text?: string) {
  const node = new HostNode(type, text);
  if (fiber.scope) node.hidden = isHidden(fiber);
  return node;
}

/** Whether a hidden boundary is between this fiber and the host node above it. */
export function isHidden(fiber: Fiber) {
  let host = fiber.parent!;
  while (host.tag !== HOST && host.tag !== ROOT) host = host.parent!;
  for (let scope = fiber.scope; scope && scope !== host.scope; scope = scope.parent) if (!scope.visible) return true;
  return false;
}

function workHost(fiber: Fiber) {
  const next = fiber.next as Props;
  const type = fiber.type as string;
  fiber.dirty = false;
  if (fiber.next === fiber.props && !forceRender) return visit(fiber);
  let node = fiber.node;
  if (!node) node = fiber.node = hostNode(fiber, type);
  update(node, type, next);
  fiber.childDirty = false;
  const children = textContent(type, next) === null ? next.children : null;
  // Most host nodes have no children of their own to match.
  if (children != null || fiber.children !== null && fiber.children.length) reconcile(fiber, children);
  fiber.props = next;
  if (fiber.flags & SYNC) sync(fiber);
  const ref = next.ref ?? null;
  if (ref !== fiber.ref || forceRender && ref && !fiber.ref) request(fiber, REF);
}

function createFiber(parent: Fiber, type: any, key: string | null, index: number, next: any): Fiber {
  if (typeof type === "string") return new Fiber(HOST, type, key, index, next, parent);
  if (type === null) return new Fiber(TEXT, null, key, index, next, parent);
  if (type === Fragment) return new Fiber(FRAGMENT, type, key, index, next, parent);
  const kind: Kind | undefined = typeof type === "function" ? type.prototype?.isReactComponent : type?.kind;
  if (!kind) {
    if (typeof type !== "function") throw new Error(`Element type is invalid: ${String(type)}`);
    return new Fiber(FUNCTION, type, key, index, next, parent);
  }
  const fiber = new Fiber(kind.tag, type, key, index, next, parent);
  fiber.kind = kind;
  return fiber;
}

const none: Fiber[] = [];

/** Match the new children with the fibers of the old ones, then render each. */
export function reconcile(parent: Fiber, children: unknown) {
  if (children !== null && typeof children === "object" && (children as Element).$$typeof === ELEMENT
    && (children as Element).type === Fragment && (children as Element).key === null) {
    children = (children as Element).props.children;
  }
  let list: unknown[] | null = null;
  if (Array.isArray(children)) list = children;
  else if (children !== null && typeof children === "object" && typeof (children as any)[Symbol.iterator] === "function") {
    list = Array.from(children as Iterable<unknown>);
  }
  const count = list ? list.length : 1;
  const previous = parent.children ?? none;
  // The old array serves again for as long as each fiber is where it was.
  let result: Fiber[] | null = null;
  let length = 0;
  let old = 0;
  let byKey: Map<string | number, Fiber> | null = null;
  let moved = false;
  for (let index = 0; index < count; index++) {
    let child: any = list ? list[index] : children;
    let type: any = null, key: string | null = null, next: any;
    if (typeof child === "string") {
      if (!child) continue;
      next = child;
    } else if (typeof child === "number" || typeof child === "bigint") next = String(child);
    else if (child === null || typeof child !== "object") continue;
    else if (child.$$typeof === ELEMENT) {
      type = child.type;
      key = child.key;
      next = child.props;
    } else if (Array.isArray(child) || typeof child[Symbol.iterator] === "function") {
      type = Fragment;
      next = { children: child };
    } else throw new Error(`Objects are not valid as a React child (found: ${String(child)}).`);

    let fiber: Fiber | undefined;
    if (!byKey && old < previous.length) {
      const candidate = previous[old];
      if (candidate.key === key && (key !== null || candidate.index === index)) {
        if (candidate.type === type || sameType(candidate.type, type)) fiber = candidate;
        old++;
        if (!fiber) remove(parent, candidate);
      } else if (key === null && candidate.key === null && candidate.index > index) {
        // A child appeared where there was a hole.
      } else {
        byKey = new Map();
        for (let i = old; i < previous.length; i++) {
          const left = previous[i];
          const name = left.key ?? left.index;
          if (byKey.has(name)) remove(parent, left);
          else byKey.set(name, left);
        }
      }
    }
    if (byKey) {
      const name = key ?? index;
      const match = byKey.get(name);
      // One of another type stays in the map, to be removed with the rest in its old order, as React does.
      if (match && (match.type === type || sameType(match.type, type))) {
        byKey.delete(name);
        fiber = match;
        moved = true;
      }
    }
    if (fiber) {
      fiber.index = index;
      fiber.next = next;
      fiber.env = parent.env;
    } else {
      fiber = createFiber(parent, type, key, index, next);
      moved = true;
    }
    if (result === null) {
      if (previous[length] === fiber) {
        length++;
        continue;
      }
      result = previous.slice(0, length);
    }
    result.push(fiber);
  }
  if (byKey) for (const left of byKey.values()) remove(parent, left);
  else for (let i = old; i < previous.length; i++) remove(parent, previous[i]);
  result ??= length === previous.length ? previous : previous.slice(0, length);
  parent.children = result;
  if (moved) reorder(parent);
  for (let i = 0; i < result.length; i++) {
    const fiber = result[i];
    // An unchanged child costs no more than this.
    if (fiber.next !== fiber.props || fiber.dirty || fiber.childDirty || forceRender) work(fiber);
  }
}

/** The host node above a fiber needs its children put in order again. */
function reorder(fiber: Fiber) {
  let host = fiber;
  while (host.tag !== HOST && host.tag !== PORTAL && host.tag !== ROOT) host = host.parent!;
  if (host.flags & SYNC) return;
  host.flags |= SYNC;
  // The fiber which is rendering its own children orders them when it has finished.
  if (host !== fiber || host.tag === PORTAL) syncs.push(host);
}

function remove(parent: Fiber, fiber: Fiber) {
  reorder(parent);
  let host = parent;
  while (host.tag !== HOST && host.tag !== PORTAL && host.tag !== ROOT) host = host.parent!;
  removeNodes(host.node!, fiber);
  fiber.flags = DELETED;
  commits.push(fiber);
}

export function removeNodes(container: HostNode, fiber: Fiber) {
  if (fiber.tag === HOST || fiber.tag === TEXT) {
    if (fiber.node?.parentNode === container) container.removeChild(fiber.node);
    // Portals below a removed node have children in other containers.
    if (fiber.tag === HOST) removePortals(fiber);
    return;
  }
  if (fiber.tag === PORTAL) container = fiber.node!;
  const children = fiber.children;
  if (children) for (let i = 0; i < children.length; i++) removeNodes(container, children[i]);
}
function removePortals(fiber: Fiber) {
  const children = fiber.children;
  if (!children) return;
  for (let i = 0; i < children.length; i++) {
    const child = children[i];
    if (child.tag === PORTAL) removeNodes(child.node!, child);
    else removePortals(child);
  }
}

// Host order

function collect(fiber: Fiber, nodes: HostNode[]) {
  const children = fiber.children;
  if (!children) return;
  for (let i = 0; i < children.length; i++) {
    const child = children[i];
    if (child.tag === HOST || child.tag === TEXT) {
      if (child.node) nodes.push(child.node);
    } else if (child.tag !== PORTAL) collect(child, nodes);
  }
}

/** Move as few host nodes as possible: those outside the longest run already in order. */
function sync(fiber: Fiber) {
  fiber.flags &= ~SYNC;
  const parent = fiber.node!;
  const nodes: HostNode[] = [];
  collect(fiber, nodes);
  const count = nodes.length;
  let start = 0;
  let current = parent.firstChild;
  while (start < count && current === nodes[start]) {
    start++;
    current = current!.nextSibling;
  }
  if (start === count) return;
  if (!current) {
    for (let i = start; i < count; i++) parent.insertBefore(nodes[i], null);
    return;
  }
  for (let order = 0; current; current = current.nextSibling) current.order = order++;
  // Patience sorting over the old positions of the nodes which are already here.
  const tails: number[] = [];
  const before: number[] = new Array(count);
  for (let i = start; i < count; i++) {
    const node = nodes[i];
    if (node.parentNode !== parent) continue;
    let low = 0, high = tails.length;
    if (high && nodes[tails[high - 1]].order < node.order) low = high;
    while (low < high) {
      const middle = (low + high) >> 1;
      if (nodes[tails[middle]].order < node.order) low = middle + 1;
      else high = middle;
    }
    before[i] = low ? tails[low - 1] : -1;
    tails[low] = i;
  }
  const stay: boolean[] = new Array(count);
  for (let i = tails.length ? tails[tails.length - 1] : -1; i >= 0; i = before[i]) stay[i] = true;
  let anchor = start;
  for (let i = start; i < count; i++) {
    if (stay[i]) continue;
    if (anchor <= i) anchor = i + 1;
    while (anchor < count && !stay[anchor]) anchor++;
    parent.insertBefore(nodes[i], anchor < count ? nodes[anchor] : null);
  }
}

// Commit

export const MUTATION_PHASE = 0, LAYOUT_PHASE = 1, PASSIVE_CLEANUP_PHASE = 2, PASSIVE_SETUP_PHASE = 3;
/** A class hears when a boundary above it hides and shows it. */
export const HIDE_PHASE = 4, SHOW_PHASE = 5;
/** Before anything else in a commit. */
export const SNAPSHOT_PHASE = 6;

export function isVisible(fiber: Fiber, passive: boolean) {
  for (let scope = fiber.scope; scope; scope = scope.parent)
    if (!scope.visible && !(passive && scope.keepPassive)) return false;
  return true;
}
/** A boundary which is being shown again starts the effects below it itself, in tree order. */
export function revealing(fiber: Fiber) {
  for (let scope = fiber.scope; scope; scope = scope.parent) if (scope.revealing) return true;
  return false;
}

function clean(fiber: Fiber, hook: EffectHook) {
  const destroy = hook.destroy;
  hook.destroy = undefined;
  hook.active = false;
  if (typeof destroy !== "function") return;
  try { destroy(); } catch (error) { handleError(fiber, error); }
}
function start(fiber: Fiber, hook: EffectHook) {
  hook.pending = false;
  hook.active = true;
  hook.deps = hook.nextDeps;
  try { hook.destroy = hook.create(); } catch (error) { handleError(fiber, error); }
}
/** Clean up the effects of one fiber: those about to run again, or all of them. */
export function cleanEffects(fiber: Fiber, phase: number, all: boolean) {
  const hooks = fiber.hooks;
  if (!hooks) return;
  for (let i = 0; i < hooks.length; i++) {
    const hook = hooks[i];
    if (hook.type === EFFECT && hook.phase === phase && hook.active && (all || hook.pending)) clean(fiber, hook);
  }
}
export function startEffects(fiber: Fiber, phase: number, reconnect: boolean) {
  const hooks = fiber.hooks;
  if (!hooks) return;
  for (let i = 0; i < hooks.length; i++) {
    const hook = hooks[i];
    if (hook.type === EFFECT && hook.phase === phase && (hook.pending || reconnect && !hook.active)) start(fiber, hook);
  }
}

function attachRef(fiber: Fiber) {
  const ref = fiber.next?.ref;
  if (!ref) return;
  fiber.ref = ref;
  const value = fiber.node ?? fiber.state.instance;
  try {
    if (typeof ref === "function") fiber.refCleanup = ref(value);
    else ref.current = value;
  } catch (error) { handleError(fiber, error); }
}
export function detachRef(fiber: Fiber) {
  const ref = fiber.ref;
  if (!ref) return;
  const cleanup = fiber.refCleanup;
  fiber.ref = fiber.refCleanup = null;
  try {
    if (typeof cleanup === "function") cleanup();
    else if (typeof ref === "function") ref(null);
    else ref.current = null;
  } catch (error) { handleError(fiber, error); }
}

/** Disconnect a subtree which is being removed, parents before their children. */
function unmount(fiber: Fiber) {
  fiber.unmounted = true;
  detachRef(fiber);
  cleanEffects(fiber, INSERTION, true);
  cleanEffects(fiber, LAYOUT, true);
  if (fiber.kind?.commit) fiber.kind.commit(fiber, MUTATION_PHASE);
  const children = fiber.children;
  if (children) for (let i = 0; i < children.length; i++) unmount(children[i]);
}
function unmountPassive(fiber: Fiber) {
  cleanEffects(fiber, PASSIVE, true);
  const children = fiber.children;
  if (children) for (let i = 0; i < children.length; i++) unmountPassive(children[i]);
}

/** Drop a fiber's state, as when fast refresh finds that its hooks changed. */
export function unmountHooks(fiber: Fiber) {
  cleanEffects(fiber, INSERTION, true);
  cleanEffects(fiber, LAYOUT, true);
  cleanEffects(fiber, PASSIVE, true);
  fiber.hooks = null;
}

function commit() {
  for (let i = 0; i < syncs.length; i++) {
    const host = syncs[i];
    if (host.flags & SYNC) sync(host);
  }
  syncs = [];
  if (!commits.length) return present();
  const fibers = commits;
  commits = [];
  const flags: number[] = [];
  for (let i = 0; i < fibers.length; i++) {
    flags.push(fibers[i].flags);
    fibers[i].flags = 0;
  }
  for (let i = 0; i < fibers.length; i++) {
    if (flags[i] & EFFECTS) startEffects(fibers[i], EVENT, false);
    if (flags[i] & COMMIT) fibers[i].kind!.commit!(fibers[i], SNAPSHOT_PHASE);
  }
  for (let i = 0; i < fibers.length; i++) {
    const fiber = fibers[i];
    if (flags[i] & DELETED) {
      unmount(fiber);
      continue;
    }
    if (flags[i] & EFFECTS) {
      cleanEffects(fiber, INSERTION, false);
      startEffects(fiber, INSERTION, false);
      if (isVisible(fiber, false)) cleanEffects(fiber, LAYOUT, false);
    }
    if (flags[i] & REF && fiber.ref !== fiber.next.ref) detachRef(fiber);
    if (flags[i] & COMMIT) fiber.kind!.commit!(fiber, MUTATION_PHASE);
  }
  for (let i = 0; i < fibers.length; i++) {
    const fiber = fibers[i];
    if (flags[i] & DELETED || fiber.unmounted) continue;
    if (flags[i] & EFFECTS && isVisible(fiber, false) && !revealing(fiber)) startEffects(fiber, LAYOUT, false);
    if (flags[i] & COMMIT) fiber.kind!.commit!(fiber, LAYOUT_PHASE);
    if (flags[i] & REF && !fiber.ref && isVisible(fiber, false) && !revealing(fiber)) attachRef(fiber);
  }
  for (let i = 0; i < fibers.length; i++) {
    passiveFibers.push(fibers[i]);
    passiveFlags.push(flags[i]);
  }
  queueMicrotask(flushPassive);
  present();
}

let flushingPassive = false;
export function flushPassive() {
  if (flushingPassive || !passiveFibers.length) return;
  const fibers = passiveFibers, flags = passiveFlags;
  passiveFibers = [];
  passiveFlags = [];
  flushingPassive = true;
  batching++;
  try {
    for (let i = 0; i < fibers.length; i++) {
      const fiber = fibers[i];
      if (flags[i] & DELETED) unmountPassive(fiber);
      else if (flags[i] & EFFECTS && isVisible(fiber, true)) cleanEffects(fiber, PASSIVE, false);
      if (flags[i] & COMMIT) fiber.kind!.commit!(fiber, PASSIVE_CLEANUP_PHASE);
    }
    for (let i = 0; i < fibers.length; i++) {
      const fiber = fibers[i];
      if (flags[i] & DELETED || fiber.unmounted) continue;
      if (flags[i] & EFFECTS && isVisible(fiber, true) && !revealing(fiber)) startEffects(fiber, PASSIVE, false);
      if (flags[i] & COMMIT) fiber.kind!.commit!(fiber, PASSIVE_SETUP_PHASE);
    }
  } finally {
    batching--;
    flushingPassive = false;
  }
  wake();
}
export { attachRef };

// Hooks

export function nextHook(): number { return hookIndex++; }

function same(before: readonly unknown[] | undefined, after: readonly unknown[] | undefined) {
  if (!before || !after || before.length !== after.length) return false;
  for (let i = 0; i < after.length; i++) if (!Object.is(before[i], after[i])) return false;
  return true;
}

const replace = (state: unknown, action: unknown) => typeof action === "function" ? action(state) : action;

function stateHook(reducer: (state: any, action: any) => any, initial: unknown, init: ((value: any) => unknown) | undefined): StateHook {
  const fiber = currentFiber();
  const hooks = fiber.hooks ??= [];
  let hook = hooks[hookIndex] as StateHook | undefined;
  if (!hook) {
    const value = init ? init(initial) : reducer === replace && typeof initial === "function" ? initial() : initial;
    const created: StateHook = hook = {
      type: STATE, value, queue: null, reducer, dispatch(action: unknown) {
        if (fiber.unmounted) return;
        if (rendering === fiber) {
          renderUpdate = true;
          (created.queue ??= []).push(action);
          return;
        }
        // Setting the current state again renders nothing.
        if (created.reducer === replace && !created.queue && !fiber.dirty) {
          const next = replace(created.value, action);
          if (Object.is(next, created.value)) return;
          action = typeof next === "function" ? () => next : next;
        }
        (created.queue ??= []).push(action);
        schedule(fiber);
      },
    };
    hooks[hookIndex] = created;
    stateChanged = true;
  }
  hook.reducer = reducer;
  const queue = hook.queue;
  if (queue) {
    hook.queue = null;
    let value = hook.value;
    for (let i = 0; i < queue.length; i++) value = reducer(value, queue[i]);
    if (!Object.is(value, hook.value)) {
      hook.value = value;
      stateChanged = true;
    }
  }
  hookIndex++;
  return hook;
}

export function useState<T>(initial?: T | (() => T)): [T, (action: any) => void] {
  const hook = stateHook(replace, initial, undefined);
  return [hook.value, hook.dispatch];
}
export function useReducer(reducer: (state: any, action: any) => any, initial: unknown, init?: (value: any) => unknown) {
  const hook = stateHook(reducer, initial, init);
  return [hook.value, hook.dispatch] as const;
}

export function effect(phase: number, create: () => unknown, deps: readonly unknown[] | undefined) {
  const fiber = currentFiber();
  const hooks = fiber.hooks ??= [];
  const hook = hooks[hookIndex] as EffectHook | undefined;
  if (hook) {
    hook.create = create;
    hook.nextDeps = deps;
    hook.pending = !hook.active || !same(hook.deps, deps);
  } else {
    hooks[hookIndex] = { type: EFFECT, phase, create, destroy: undefined, deps: undefined, nextDeps: deps, pending: true, active: false };
    stateChanged = true;
  }
  hookIndex++;
}
let framed = false;
function flushNextFrame() {
  if (framed) return;
  framed = true;
  setTimeout(() => {
    framed = false;
    flush();
  }, 16);
}
export function useEffect(create: () => unknown, deps?: readonly unknown[]) {
  nextFrame = flushNextFrame;
  effect(PASSIVE, create, deps);
}
export function useLayoutEffect(create: () => unknown, deps?: readonly unknown[]) { effect(LAYOUT, create, deps); }
export function useInsertionEffect(create: () => unknown, deps?: readonly unknown[]) { effect(INSERTION, create, deps); }

export function useMemo<T>(create: () => T, deps?: readonly unknown[]): T {
  const fiber = currentFiber();
  const hooks = fiber.hooks ??= [];
  let hook = hooks[hookIndex] as MemoHook | undefined;
  if (!hook) hook = hooks[hookIndex] = { type: MEMO, value: create(), deps } as MemoHook;
  else if (!same(hook.deps, deps)) {
    hook.value = create();
    hook.deps = deps;
  }
  hookIndex++;
  return hook.value as T;
}
export function useCallback<T>(callback: T, deps?: readonly unknown[]): T {
  return useMemo(() => callback, deps);
}
export function useRef<T>(initial?: T): { current: T } {
  const fiber = currentFiber();
  const hooks = fiber.hooks ??= [];
  const hook = (hooks[hookIndex] ??= { type: REFERENCE, value: { current: initial }, deps: undefined }) as MemoHook;
  hookIndex++;
  return hook.value as { current: T };
}
export function useDebugValue() {}
