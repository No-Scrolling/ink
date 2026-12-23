import {
  Fiber, changed, currentFiber, invalidate, reconcile, renderComponent, visit, type Env, type Kind,
} from "./core";
import { SPECIAL } from "./tags";

export type Context<T> = {
  $$typeof: symbol; kind: Kind; _currentValue: T; Provider: Context<T>; Consumer: unknown; displayName?: string;
};

// Context changes are rare, so a provider looks for its readers instead of keeping a list of them.
function propagate(fiber: Fiber, context: unknown) {
  const children = fiber.children;
  if (!children) return;
  for (let i = 0; i < children.length; i++) {
    const child = children[i];
    if (child.reads?.includes(context)) {
      child.forced = true;
      invalidate(child);
    }
    if (child.kind !== provider || child.type !== context) propagate(child, context);
  }
}

const provider: Kind = {
  tag: SPECIAL,
  work(fiber) {
    const next = fiber.next;
    let node = fiber.state as Env | null;
    if (!node) node = fiber.state = { context: fiber.type, value: next.value, next: fiber.env };
    else if (!Object.is(node.value, next.value)) {
      node.value = next.value;
      propagate(fiber, fiber.type);
    }
    fiber.env = node;
    if (!changed(fiber)) return visit(fiber);
    fiber.dirty = fiber.childDirty = false;
    reconcile(fiber, next.children);
    fiber.props = next;
  },
};

const consumer: Kind = {
  tag: SPECIAL,
  work(fiber) {
    renderComponent(fiber, props => props.children(readContext(fiber, fiber.type.context)), fiber.next);
  },
};

export function createContext<T>(value: T): Context<T> {
  const context = { $$typeof: Symbol.for("react.context"), kind: provider, _currentValue: value } as Context<T>;
  context.Provider = context;
  context.Consumer = { $$typeof: Symbol.for("react.consumer"), kind: consumer, context };
  return context;
}

export function readContext<T>(fiber: Fiber, context: Context<T>): T {
  (fiber.reads ??= []).push(context);
  for (let node = fiber.env; node; node = node.next) if (node.context === context) return node.value as T;
  return context._currentValue;
}

export function useContext<T>(context: Context<T>): T {
  return readContext(currentFiber(), context);
}
