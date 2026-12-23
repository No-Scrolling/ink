/** Renders run to completion here, so a transition is an ordinary batched update. */
import { batched, flushSync, useCallback, useEffect, useMemo, useState } from "./core";

export function startTransition(action: () => unknown) {
  batched(action);
}

export function useTransition(): [boolean, (action: () => unknown) => void] {
  const [pending, setPending] = useState(0);
  const start = useCallback((action: () => unknown) => {
    flushSync(() => setPending((count: number) => count + 1));
    const done = () => setPending((count: number) => count - 1);
    batched(() => {
      let result: unknown;
      try { result = action(); } catch (error) { done(); throw error; }
      if (typeof (result as PromiseLike<unknown>)?.then === "function") (result as PromiseLike<unknown>).then(done, done);
      else done();
    });
  }, []);
  return [pending > 0, start];
}

export function useDeferredValue<T>(value: T, initial?: T): T {
  const [deferred, setDeferred] = useState(initial !== undefined);
  useEffect(() => { if (deferred) setDeferred(false); }, []);
  return deferred ? initial! : value;
}

let ids = 0;
export function useId(): string {
  return useMemo(() => ":r" + (ids++).toString(32) + ":", []);
}
