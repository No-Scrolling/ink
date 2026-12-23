/** `Activity`: state and host nodes stay while the effects below are disconnected. */
import {
  COMMIT, LAYOUT, PASSIVE, MUTATION_PHASE, LAYOUT_PHASE, PASSIVE_CLEANUP_PHASE, PASSIVE_SETUP_PHASE, HIDE_PHASE, SHOW_PHASE, attachRef, changed, cleanEffects, detachRef, isHidden, isVisible, reconcile, request, settle, startEffects, visit, type Fiber, type Kind, type Scope,
} from "./core";
import { HOST, TEXT, PORTAL, SPECIAL } from "./tags";
import { hide } from "../host";

function showNodes(fiber: Fiber) {
  const children = fiber.children;
  if (!children) return;
  for (let i = 0; i < children.length; i++) {
    const child = children[i];
    if (child.tag === HOST || child.tag === TEXT) {
      if (child.node) hide(child.node, isHidden(child));
    } else if (child.tag !== PORTAL) showNodes(child);
  }
}

// Cleanups run parents first and setups children first, as React orders them.
function disconnect(fiber: Fiber, phase: number) {
  if (phase === LAYOUT) {
    detachRef(fiber);
    cleanEffects(fiber, LAYOUT, true);
    fiber.kind?.commit?.(fiber, HIDE_PHASE);
  } else cleanEffects(fiber, PASSIVE, true);
  const children = fiber.children;
  if (children) for (let i = 0; i < children.length; i++) disconnect(children[i], phase);
}
function reconnect(fiber: Fiber, phase: number) {
  if (!isVisible(fiber, phase === PASSIVE)) return;
  const children = fiber.children;
  if (children) for (let i = 0; i < children.length; i++) reconnect(children[i], phase);
  startEffects(fiber, phase, true);
  if (phase === LAYOUT) {
    if (!fiber.ref && (fiber.tag === HOST ? fiber.node : fiber.state?.instance)) attachRef(fiber);
    fiber.kind?.commit?.(fiber, SHOW_PHASE);
  }
}

const activity: Kind = {
  tag: SPECIAL,
  work(fiber) {
    const next = fiber.next;
    const visible = next.mode !== "hidden";
    let scope = fiber.state as Scope | null;
    if (!scope) {
      scope = fiber.scope = fiber.state = {
        visible, shown: visible, keepPassive: !!next.keepPassive, revealing: false, parent: fiber.scope,
      };
    }
    scope.visible = visible;
    fiber.scope = scope;
    if (visible !== scope.shown) request(fiber, COMMIT);
    // What is hidden keeps its last render. A suspended tree is not visited at all.
    if (!visible && fiber.props !== null) return scope.keepPassive ? settle(fiber) : visit(fiber);
    if (!changed(fiber)) return visit(fiber);
    fiber.dirty = fiber.childDirty = false;
    reconcile(fiber, next.children);
    fiber.props = next;
  },
  commit(fiber, phase) {
    const scope = fiber.state as Scope | null;
    if (!scope || fiber.unmounted) return;
    if (phase === MUTATION_PHASE) {
      if (scope.visible === scope.shown) return;
      scope.shown = scope.visible;
      showNodes(fiber);
      if (scope.visible) scope.revealing = true;
      else disconnect(fiber, LAYOUT);
    } else if (phase === LAYOUT_PHASE) {
      if (scope.revealing) reconnect(fiber, LAYOUT);
    } else if (phase === PASSIVE_CLEANUP_PHASE) {
      if (!scope.visible && !scope.keepPassive) disconnect(fiber, PASSIVE);
    } else if (phase === PASSIVE_SETUP_PHASE && scope.revealing) {
      scope.revealing = false;
      reconnect(fiber, PASSIVE);
    }
  },
};

export const Activity = { $$typeof: Symbol.for("react.activity"), kind: activity } as any;
