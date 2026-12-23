import { changed, reconcile, visit, type Kind } from "./core";
import { PORTAL } from "./tags";
import { ELEMENT } from "./element";
import type { HostNode } from "../host";

const portal: Kind = {
  tag: PORTAL,
  work(fiber) {
    fiber.node = fiber.next.container;
    if (!changed(fiber)) return visit(fiber);
    fiber.dirty = fiber.childDirty = false;
    reconcile(fiber, fiber.next.children);
    fiber.props = fiber.next;
  },
};
const type = { kind: portal };

export function createPortal(children: unknown, container: unknown, key: string | null = null): any {
  return { $$typeof: ELEMENT, type, key, props: { children, container: container as HostNode } };
}
