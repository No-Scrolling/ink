import { changed, forceRender, reconcile, renderComponent, visit, type Fiber, type Kind } from "./core";
import { SPECIAL } from "./tags";
import { createElement, type Props } from "./element";

export function shallowEqual(before: any, after: any) {
  if (Object.is(before, after)) return true;
  if (typeof before !== "object" || typeof after !== "object" || !before || !after) return false;
  let count = 0;
  for (const name in before) {
    if (!Object.is(before[name], after[name]) || !(name in after)) return false;
    count++;
  }
  for (const _ in after) count--;
  return count === 0;
}

function renderRef(fiber: Fiber, render: (props: Props, ref: unknown) => unknown) {
  let props = fiber.next as Props;
  let ref: unknown = null;
  if (props.ref !== undefined) ({ ref, ...props } = props);
  renderComponent(fiber, () => render(props, ref), fiber.next);
}

const forwarded: Kind = {
  tag: SPECIAL,
  work(fiber) {
    if (!changed(fiber)) return visit(fiber);
    renderRef(fiber, fiber.type.render);
  },
};

const memoised: Kind = {
  tag: SPECIAL,
  work(fiber) {
    const { type, compare } = fiber.type;
    if (!fiber.dirty && !fiber.forced && !forceRender && fiber.props !== null
      && (fiber.next === fiber.props || (compare ?? shallowEqual)(fiber.props, fiber.next) && fiber.props.ref === fiber.next.ref)) {
      fiber.next = fiber.props;
      return visit(fiber);
    }
    if (typeof type === "function" && !type.prototype?.isReactComponent) renderComponent(fiber, type, fiber.next);
    else if (type.kind === forwarded) renderRef(fiber, type.render);
    else {
      // A class or another kind of component needs a fiber of its own.
      fiber.dirty = fiber.forced = fiber.childDirty = false;
      reconcile(fiber, createElement(type, fiber.next));
      fiber.props = fiber.next;
    }
  },
};

export function memo<T>(type: T, compare?: (before: any, after: any) => boolean): T {
  return { $$typeof: Symbol.for("react.memo"), kind: memoised, type, compare } as unknown as T;
}

export function forwardRef(render: (props: any, ref: any) => unknown): any {
  return { $$typeof: Symbol.for("react.forward_ref"), kind: forwarded, render };
}
