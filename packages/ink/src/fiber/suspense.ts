/** `Suspense`, `lazy` and `use`. */
import {
  changed, commitMark, currentFiber, force, hoist, reconcile, reset, rollback, schedule, visit, type Fiber, type Kind,
} from "./core";
import { SPECIAL } from "./tags";
import { createElement, Fragment } from "./element";
import { Activity } from "./activity";
import { readContext, type Context } from "./context";

type State = { completed: boolean; suspended: boolean; waiting: WeakSet<object> };

function content(fiber: Fiber, mode: string) {
  return createElement(Activity, { mode, keepPassive: true, children: fiber.next.children });
}
function fallback(fiber: Fiber) {
  return createElement(Fragment, { children: fiber.next.fallback });
}

const suspense: Kind = {
  tag: SPECIAL,
  work(fiber) {
    const state = (fiber.state ??= { completed: false, suspended: false, waiting: new WeakSet() }) as State;
    const retry = state.suspended && (fiber.childDirty || fiber.dirty);
    const render = changed(fiber) || retry;
    const mark = commitMark();
    try {
      if (!render) visit(fiber);
      else {
        fiber.dirty = fiber.childDirty = false;
        const primary = content(fiber, "visible");
        const attempt = () => reconcile(fiber, [primary, state.suspended ? fallback(fiber) : null]);
        if (state.suspended) force(attempt);
        else attempt();
        if (state.suspended) {
          state.suspended = false;
          const removal = commitMark();
          reconcile(fiber, [primary, null]);
          // React removes the fallback before it starts the content's effects.
          hoist(removal, mark);
        }
      }
      state.completed = true;
    } catch (error) {
      const thenable = error as PromiseLike<unknown>;
      if (typeof thenable?.then !== "function") throw error;
      reset();
      rollback(mark);
      state.suspended = true;
      if (!state.waiting.has(thenable)) {
        state.waiting.add(thenable);
        const ping = () => schedule(fiber);
        thenable.then(ping, ping);
      }
      fiber.dirty = fiber.childDirty = false;
      // Content which never finished is mounted afresh; content which did keeps its state.
      if (!state.completed) reconcile(fiber, null);
      reconcile(fiber, [state.completed ? content(fiber, "hidden") : null, fallback(fiber)]);
    }
    fiber.props = fiber.next;
  },
};

export const Suspense = { $$typeof: Symbol.for("react.suspense"), kind: suspense } as any;
export const SuspenseList = Fragment;

type Tracked<T> = PromiseLike<T> & { status?: string; value?: T; reason?: unknown };
function unwrap<T>(thenable: Tracked<T>): T {
  if (thenable.status === "fulfilled") return thenable.value!;
  if (thenable.status === "rejected") throw thenable.reason;
  if (!thenable.status) {
    thenable.status = "pending";
    thenable.then(
      value => { thenable.status = "fulfilled"; thenable.value = value; },
      reason => { thenable.status = "rejected"; thenable.reason = reason; },
    );
  }
  throw thenable;
}

export function use<T>(usable: PromiseLike<T> | Context<T>): T {
  if (typeof (usable as PromiseLike<T>).then === "function") return unwrap(usable as Tracked<T>);
  return readContext(currentFiber(), usable as Context<T>);
}

const lazyKind: Kind = {
  tag: SPECIAL,
  work(fiber) {
    if (!changed(fiber)) return visit(fiber);
    const type = fiber.type;
    type.promise ??= type.load();
    const component = unwrap<{ default: unknown }>(type.promise).default;
    fiber.dirty = fiber.childDirty = false;
    reconcile(fiber, createElement(component, fiber.next));
    fiber.props = fiber.next;
  },
};

export function lazy<T>(load: () => PromiseLike<{ default: T }>): T {
  return { $$typeof: Symbol.for("react.lazy"), kind: lazyKind, load, promise: undefined } as unknown as T;
}
