import { EVENT, effect, useEffect, useLayoutEffect, useRef, useState, useCallback } from "./core";

/** Subscribe only while visible; read the current snapshot when reconnecting. */
export function useSyncExternalStore<T>(subscribe: (callback: () => void) => () => void, getSnapshot: () => T, _getServerSnapshot?: () => T): T {
  const value = getSnapshot();
  const [{ instance }, update] = useState(() => ({ instance: { value, getSnapshot } }));
  const check = () => {
    try { return !Object.is(instance.value, instance.getSnapshot()); }
    catch { return true; }
  };
  useLayoutEffect(() => {
    instance.value = value;
    instance.getSnapshot = getSnapshot;
    if (check()) update({ instance });
  }, [subscribe, value, getSnapshot]);
  useEffect(() => {
    if (check()) update({ instance });
    return subscribe(() => { if (check()) update({ instance }); });
  }, [subscribe]);
  return value;
}

export function useImperativeHandle<T>(ref: any, create: () => T, deps?: readonly unknown[]) {
  useLayoutEffect(() => {
    if (typeof ref === "function") {
      const cleanup = ref(create());
      return typeof cleanup === "function" ? cleanup : () => { ref(null); };
    }
    if (ref) {
      ref.current = create();
      return () => { ref.current = null; };
    }
  }, deps ? [...deps, ref] : undefined);
}

/** Effect events retain their identity and read the latest committed callback. */
export function useEffectEvent<T extends (...args: never[]) => unknown>(callback: T): T {
  const current = useRef(callback);
  effect(EVENT, () => { current.current = callback; }, undefined);
  return useCallback(((...args: Parameters<T>) => current.current(...args)) as T, []);
}
