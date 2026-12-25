/** Renders run to completion here, so a transition is an ordinary batched update. */
import { batched, currentFiber, flushSync, hold, isRendering, uncaught, useCallback, useEffect, useMemo, useRef, useState } from "./core";

declare const process: { env: { NODE_ENV: string } };

/** An action and those called inside it, with what to do once all of them have ended. */
type Group = { ends: (() => void)[]; running: number; waited: boolean };
/** The group whose action is being called. After an `await`, nothing tells which one goes on. */
let current: Group | null = null;
/** How many actions are waiting for a promise, and what to do when none is. */
let running = 0;
const late: (() => void)[] = [];

/** Call back after the current action, or after all of them if it is not known which one that is. */
function ended(run: () => void) {
  if (current) current.ends.push(run);
  else if (running) late.push(run);
  else run();
}

function within(group: Group, run: () => void) {
  const outer = current;
  current = group;
  batched(() => {
    run();
    current = outer;
    if (outer || group.running) return;
    const ends = group.ends.splice(0);
    if (running && !group.waited) {
      late.push(...ends);
      // This is often the last thing an action does, and its end belongs on the same screen.
      hold();
      return;
    }
    if (!running) ends.push(...late.splice(0));
    for (const end of ends) end();
  });
}

/** Call an action. Its errors go to `fail`, not to the caller. */
function transition(action: () => unknown, done: (value: any) => void, fail: (error: unknown) => void) {
  const group = current ?? { ends: [], running: 0, waited: false };
  within(group, () => {
    let result: unknown;
    try { result = action(); } catch (error) { return fail(error); }
    if (typeof (result as PromiseLike<unknown>)?.then !== "function") return done(result);
    running++;
    group.running++;
    group.waited = true;
    const settle = (then: (value: any) => void) => (value: unknown) => {
      running--;
      group.running--;
      within(group, () => then(value));
    };
    (result as PromiseLike<unknown>).then(settle(done), settle(fail));
  });
}

export function startTransition(action: () => unknown) {
  transition(action, () => {}, uncaught);
}

export function useTransition(): [boolean, (action: () => unknown) => void] {
  const [pending, setPending] = useState<number | { error: unknown }>(0);
  if (typeof pending === "object") throw pending.error;
  const start = useCallback((action: () => unknown) => {
    const add = (by: number) => setPending((count: number | object) => typeof count === "object" ? count : count + by);
    flushSync(() => add(1));
    transition(action, () => add(-1), error => setPending({ error }));
  }, []);
  return [pending > 0, start];
}

type Shown = { value: unknown; pending: boolean; failure: { error: unknown } | null };

/** Calls run one after another, each with the state which the one before returned. */
function actionQueue(action: (state: any, payload: any) => unknown, state: unknown, show: (update: Partial<Shown>) => void) {
  const fiber = currentFiber();
  const calls: (() => unknown)[] = [];
  let pending = false;
  const next = () => transition(calls[0], value => {
    state = value;
    calls.shift();
    if (calls.length) next();
    else if (!pending) show({ value });
    else ended(() => {
      if (calls.length) return;
      pending = false;
      show({ value: state, pending });
    });
  }, error => {
    // As in React, neither the calls which wait nor any later one runs.
    queue.action = null;
    calls.length = 0;
    show({ failure: { error } });
  });
  const queue = {
    action: action as typeof action | null,
    dispatch(payload: unknown) {
      if (isRendering() && currentFiber() === fiber) throw new Error("Cannot update action state while rendering.");
      const { action } = queue;
      if (!action) return;
      if (current && !pending) {
        pending = true;
        flushSync(() => show({ pending }));
      }
      calls.push(() => action(state, payload));
      if (calls.length === 1) next();
    },
  };
  return queue;
}

export function useActionState<S, P>(action: (state: S, payload: P) => S | PromiseLike<S>, initial: S, _permalink?: string): [S, (payload: P) => void, boolean] {
  const [shown, setShown] = useState<Shown>({ value: initial, pending: false, failure: null });
  if (shown.failure) throw shown.failure.error;
  // A ref, because fast refresh makes memos again and the state would start from `initial`.
  const queue = useRef<ReturnType<typeof actionQueue> | null>(null).current ??= actionQueue(action, initial, update => setShown((last: Shown) => ({ ...last, ...update })));
  useEffect(() => { queue.action = action; }, [action]);
  return [shown.value as S, queue.dispatch, shown.pending];
}

export function useOptimistic<S, A>(state: S, reducer?: (state: S, action: A) => S): [S, (action: A) => void] {
  const [updates, setUpdates] = useState<{ action: any }[]>([]);
  const fiber = currentFiber();
  const add = useCallback((action: A) => {
    if (isRendering() && currentFiber() === fiber) throw new Error("Cannot update optimistic state while rendering.");
    if (process.env.NODE_ENV === "development" && !current && !running)
      console.error("An optimistic state update occurred outside a transition or action. To fix, move the update to an action, or wrap with startTransition.");
    const update = { action };
    flushSync(() => setUpdates((list: object[]) => [...list, update]));
    ended(() => setUpdates((list: object[]) => list.filter(each => each !== update)));
  }, []);
  // From the state of this render, which may have changed since the updates were made.
  for (const { action } of updates) state = reducer ? reducer(state, action) : typeof action === "function" ? action(state) : action;
  return [state, add];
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
