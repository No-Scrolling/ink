/** Fast refresh. Oxc emits React Refresh's registrations and hook signatures. */
import { EFFECT, MEMO, REFERENCE, flush, invalidate, mountedRoots, setSameType, unmountHooks, type Fiber } from "./fiber/core";

type Family = { current: any };
type Signature = { key: string; forceReset: boolean; hooks: (() => unknown[]) | undefined };

const families = new Map<string, Family>();
const familyOf = new WeakMap<object, Family>();
const signatures = new WeakMap<object, Signature>();
let pending = false;

/** The slots of React Compiler, which `compiler-runtime.ts` keeps in refs. */
const memoSlots = new WeakSet<unknown[]>();
(globalThis as unknown as Record<string, unknown>).__inkSlots = (slots: unknown[]) => { memoSlots.add(slots); return slots; };

const component = (type: unknown): type is object => typeof type === "function" || typeof type === "object" && type !== null;

export function register(type: unknown, id: string) {
  if (!component(type)) return;
  let family = families.get(id);
  if (!family) families.set(id, family = { current: type });
  else if (family.current !== type) pending = true;
  familyOf.set(type, family);
  family.current = type;
}

/** The hooks a component calls, through `memo` and `forwardRef` wrappers. */
function signature(type: any): string {
  const inner = type.type ?? type.render;
  if (inner) return signature(inner);
  const found = signatures.get(type);
  return found ? found.key + (found.hooks?.().map(signature).join() ?? "") : "";
}
function compatible(before: any, after: any) {
  return !signatures.get(after)?.forceReset && signature(before) === signature(after);
}

// Until the trees are refreshed, an element of the new type is the same component as a fiber of the old one.
setSameType((before, after) => before === after || component(before) && component(after)
  && !!familyOf.get(before) && familyOf.get(before) === familyOf.get(after) && compatible(before, after));

function refresh(fiber: Fiber) {
  const type = fiber.type;
  const family = component(type) ? familyOf.get(type) : undefined;
  if (family && family.current !== type) {
    // A changed hook signature starts again with new state.
    if (!compatible(type, family.current)) unmountHooks(fiber);
    else if (fiber.hooks) {
      // State and refs stay. Memos hold what the old code computed, and effects run again.
      for (const hook of fiber.hooks) {
        if (hook.type === MEMO) hook.deps = undefined;
        else if (hook.type === REFERENCE) {
          const ref = hook.value as { current: unknown };
          if (memoSlots.has(ref.current as unknown[])) ref.current = undefined;
        } else if (hook.type === EFFECT) {
          hook.deps = undefined;
          hook.pending = true;
        }
      }
    }
    fiber.type = family.current;
    fiber.forced = true;
    invalidate(fiber);
  }
  if (fiber.children) for (const child of fiber.children) refresh(child);
}

export function performReactRefresh() {
  if (!pending) return;
  pending = false;
  for (const root of mountedRoots()) refresh(root);
  flush();
}

export function createSignatureFunctionForTransform() {
  let saved: object | undefined;
  let found: Signature | undefined;
  return (type?: unknown, key?: string, forceReset = false, hooks?: () => unknown[]) => {
    // Called with a component to declare its signature, and without arguments as it renders.
    if (component(type) && key !== undefined) {
      saved = type;
      found = { key, forceReset, hooks };
      signatures.set(type, found);
    } else if (component(type) && saved && found) signatures.set(type, found);
    return type;
  };
}
