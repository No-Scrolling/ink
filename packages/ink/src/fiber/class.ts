import {
  COMMIT, LAYOUT_PHASE, MUTATION_PHASE, HIDE_PHASE, SHOW_PHASE, SNAPSHOT_PHASE, REF, changed, commitMark, force, forceRender, handleError, isVisible, reconcile, request, reset, revealing, rollback, schedule, visit, type Fiber, type Kind,
} from "./core";
import { SPECIAL } from "./tags";
import { readContext } from "./context";
import { shallowEqual } from "./memo";

type Instance = any;
type State = {
  instance: Instance; queue: unknown[] | null; forced: boolean;
  /** The callbacks of the updates in the queue, and of those which were rendered and have to commit. */
  waiting: Function[] | null; callbacks: Function[] | null;
  mounted: boolean; previousProps: unknown; previousState: unknown; snapshot: unknown;
  /** An error came from below this boundary since it rendered. */
  failed: boolean;
};

export class Component<P = {}, S = {}> {
  declare props: P;
  declare state: S;
  declare context: unknown;
  declare refs: Record<string, unknown>;
  declare $fiber: Fiber | undefined;
  constructor(props: P, context?: unknown) {
    this.props = props;
    this.context = context;
  }
  // Getters, not assignments to the prototype, so that an app without classes leaves all this out.
  get isReactComponent(): Kind {
    return classKind;
  }
  setState(update: unknown, callback?: () => void) {
    const fiber = this.$fiber;
    if (!fiber || fiber.unmounted) return;
    const state = fiber.state as State;
    (state.queue ??= []).push(update);
    if (callback) (state.waiting ??= []).push(callback);
    schedule(fiber);
  }
  forceUpdate(callback?: () => void) {
    const fiber = this.$fiber;
    if (!fiber || fiber.unmounted) return;
    const state = fiber.state as State;
    state.forced = true;
    if (callback) (state.waiting ??= []).push(callback);
    schedule(fiber);
  }
}

export class PureComponent<P = {}, S = {}> extends Component<P, S> {
  get isPureReactComponent() {
    return true;
  }
}

function properties(fiber: Fiber) {
  let props = fiber.next;
  if (props.ref !== undefined) {
    const { ref: _, ...rest } = props;
    props = rest;
  }
  return props;
}

function derive(instance: Instance, type: any, props: unknown, state: unknown) {
  if (!type.getDerivedStateFromProps) return state;
  const partial = type.getDerivedStateFromProps(props, state);
  return partial == null ? state : { ...state as object, ...partial };
}

function legacy(instance: Instance, type: any, name: string, ...args: unknown[]) {
  if (type.getDerivedStateFromProps || instance.getSnapshotBeforeUpdate) return;
  instance[name]?.(...args);
  instance["UNSAFE_" + name]?.(...args);
}

function process(state: State, instance: Instance, props: unknown, value: any) {
  const { queue, waiting } = state;
  state.queue = state.waiting = null;
  if (waiting) state.callbacks = state.callbacks ? [...state.callbacks, ...waiting] : waiting;
  if (queue) for (let i = 0; i < queue.length; i++) {
    const update = queue[i] as any;
    const partial = typeof update === "function" ? update.call(instance, value, props) : update;
    if (partial != null) value = { ...value, ...partial };
  }
  return value;
}

/** Call `render`, or return `visit` if nothing about this instance changed. */
const unchanged = {};
function renderOwn(fiber: Fiber): unknown {
  const type = fiber.type;
  let state = fiber.state as State | null;
  const props = properties(fiber);
  const context = type.contextType ? readContext(fiber, type.contextType) : undefined;
  if (!state) {
    const instance = new type(props, context);
    instance.props = props;
    instance.context = context;
    instance.refs = {};
    state = fiber.state = {
      instance, queue: null, forced: false, waiting: null, callbacks: null, mounted: false,
      previousProps: null, previousState: null, snapshot: undefined, failed: false,
    };
    instance.$fiber = fiber;
    instance.state = derive(instance, type, props, instance.state ?? null);
    legacy(instance, type, "componentWillMount");
    instance.state = process(state, instance, props, instance.state);
  } else {
    const instance = state.instance;
    const forced = state.forced || fiber.forced;
    state.forced = false;
    const changedProps = fiber.next !== fiber.props;
    if (changedProps) legacy(instance, type, "componentWillReceiveProps", props, context);
    const previousProps = instance.props, previousState = instance.state;
    const next = derive(instance, type, props, process(state, instance, props, previousState));
    if (!forced && !forceRender) {
      const skip = !changedProps && next === previousState
        || instance.shouldComponentUpdate && !instance.shouldComponentUpdate(props, next, context)
        || instance.isPureReactComponent && shallowEqual(previousProps, props) && shallowEqual(previousState, next);
      if (skip) {
        instance.props = props;
        instance.state = next;
        return unchanged;
      }
    }
    legacy(instance, type, "componentWillUpdate", props, next, context);
    state.previousProps = previousProps;
    state.previousState = previousState;
    instance.props = props;
    instance.state = next;
    instance.context = context;
  }
  const failed = state.failed;
  state.failed = false;
  // React leaves a boundary which only hears of errors empty until it sets its state.
  return failed && !type.getDerivedStateFromError ? null : state.instance.render();
}

function children(fiber: Fiber, output: unknown) {
  if (output === unchanged) return visit(fiber);
  fiber.childDirty = false;
  reconcile(fiber, output);
}

function renderClass(fiber: Fiber) {
  const state = fiber.state as State | null;
  const due = !state || changed(fiber) || state.queue || state.forced;
  // An effect failed below this boundary: React mounts what it renders next afresh.
  if (state?.failed) reconcile(fiber, null);
  let output: unknown = unchanged;
  if (due) {
    fiber.reads = null;
    output = renderOwn(fiber);
    fiber.dirty = fiber.forced = false;
  }
  const type = fiber.type;
  // Even with nothing to render, a boundary stands around its subtree while that is visited.
  if (!type.getDerivedStateFromError && !fiber.state.instance.componentDidCatch) {
    children(fiber, output);
  } else {
    const mark = commitMark();
    try {
      children(fiber, output);
    } catch (error) {
      if (typeof (error as PromiseLike<unknown>)?.then === "function") throw error;
      reset();
      rollback(mark);
      capture(fiber, error);
      reconcile(fiber, null);
      force(() => reconcile(fiber, renderOwn(fiber)));
    }
  }
  fiber.props = fiber.next;
  // After the children have asked, so that theirs comes first.
  const { instance, mounted, callbacks, previousProps } = fiber.state as State;
  if (callbacks || (!mounted || previousProps !== null) && (instance.componentDidUpdate || instance.getSnapshotBeforeUpdate)
    || !mounted && (instance.componentDidMount || instance.componentWillUnmount)) request(fiber, COMMIT);
  if (fiber.next.ref !== fiber.ref) request(fiber, REF);
}

function capture(fiber: Fiber, error: unknown) {
  const state = fiber.state as State, { instance } = state;
  const derive = fiber.type.getDerivedStateFromError;
  state.failed = true;
  if (derive) (state.queue ??= []).push(derive(error));
  if (instance.componentDidCatch) (state.waiting ??= []).push(() => instance.componentDidCatch(error, { componentStack: "" }));
}

/** An error from a lifecycle method or a callback goes to the boundary above, and the rest of the commit goes on. */
function attempt(fiber: Fiber, run: () => void) {
  try { run(); } catch (error) { handleError(fiber, error); }
}
function unmounts(fiber: Fiber, state: State) {
  if (!state.mounted) return;
  state.mounted = false;
  attempt(fiber, () => state.instance.componentWillUnmount?.());
}

const classKind: Kind = {
  tag: SPECIAL,
  work(fiber) {
    renderClass(fiber);
  },
  commit(fiber, phase) {
    const state = fiber.state as State | null;
    if (!state) return;
    const { instance, previousProps, previousState } = state;
    if (phase === SNAPSHOT_PHASE) {
      if (previousProps === null || !instance.getSnapshotBeforeUpdate) return;
      attempt(fiber, () => { state.snapshot = instance.getSnapshotBeforeUpdate(previousProps, previousState); });
    } else if (phase === MUTATION_PHASE) {
      if (fiber.unmounted) unmounts(fiber, state);
    } else if (phase === HIDE_PHASE) unmounts(fiber, state);
    else if (phase === LAYOUT_PHASE || phase === SHOW_PHASE) {
      if (!isVisible(fiber, false) || phase === LAYOUT_PHASE && revealing(fiber)) return;
      const { mounted, snapshot, callbacks } = state;
      state.mounted = true;
      state.previousProps = state.previousState = state.callbacks = null;
      state.snapshot = undefined;
      if (!mounted) attempt(fiber, () => instance.componentDidMount?.());
      else if (previousProps !== null) attempt(fiber, () => instance.componentDidUpdate?.(previousProps, previousState, snapshot));
      if (callbacks) attempt(fiber, () => { for (const callback of callbacks) callback.call(instance); });
    }
  },
  catch(fiber, error) {
    const state = fiber.state as State;
    if (!fiber.type.getDerivedStateFromError && !state.instance.componentDidCatch) return false;
    capture(fiber, error);
    fiber.forced = true;
    schedule(fiber);
    return true;
  },
};
