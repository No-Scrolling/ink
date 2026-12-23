import {
  COMMIT, LAYOUT_PHASE, MUTATION_PHASE, HIDE_PHASE, SHOW_PHASE, REF, changed, commitMark, force, forceRender, isVisible, reconcile, request, reset, rollback, schedule, visit, type Fiber, type Kind,
} from "./core";
import { SPECIAL } from "./tags";
import { readContext } from "./context";
import { shallowEqual } from "./memo";

type Instance = any;
type State = {
  instance: Instance; queue: unknown[] | null; callbacks: Function[] | null; forced: boolean;
  mounted: boolean; previousProps: unknown; previousState: unknown; snapshot: unknown;
  errors: unknown[] | null; failed: boolean;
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
    if (callback) (state.callbacks ??= []).push(callback);
    schedule(fiber);
  }
  forceUpdate(callback?: () => void) {
    const fiber = this.$fiber;
    if (!fiber || fiber.unmounted) return;
    const state = fiber.state as State;
    state.forced = true;
    if (callback) (state.callbacks ??= []).push(callback);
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
  const queue = state.queue;
  state.queue = null;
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
      instance, queue: null, callbacks: null, forced: false, mounted: false,
      previousProps: null, previousState: null, snapshot: undefined, errors: null, failed: false,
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
        if (state.callbacks) request(fiber, COMMIT);
        return unchanged;
      }
    }
    legacy(instance, type, "componentWillUpdate", props, next, context);
    state.previousProps = previousProps;
    state.previousState = previousState;
    state.snapshot = instance.getSnapshotBeforeUpdate?.(previousProps, previousState);
    instance.props = props;
    instance.state = next;
    instance.context = context;
  }
  const instance = state.instance;
  if (instance.componentDidMount || instance.componentDidUpdate || state.callbacks) request(fiber, COMMIT);
  return instance.render();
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
  if (state?.failed) {
    state.failed = false;
    reconcile(fiber, null);
  }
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
      request(fiber, COMMIT);
    }
  }
  fiber.props = fiber.next;
  if (fiber.next.ref !== fiber.ref) request(fiber, REF);
}

function capture(fiber: Fiber, error: unknown) {
  const state = fiber.state as State;
  const derive = fiber.type.getDerivedStateFromError;
  if (derive) (state.queue ??= []).push(derive(error));
  else state.queue ??= [];
  (state.errors ??= []).push(error);
}

const classKind: Kind = {
  tag: SPECIAL,
  work(fiber) {
    renderClass(fiber);
  },
  commit(fiber, phase) {
    const state = fiber.state as State | null;
    if (!state) return;
    const instance = state.instance;
    if (phase === MUTATION_PHASE) {
      if (fiber.unmounted && state.mounted) {
        state.mounted = false;
        instance.componentWillUnmount?.();
      }
    } else if (phase === HIDE_PHASE) {
      if (state.mounted) instance.componentWillUnmount?.();
      state.mounted = false;
    } else if (phase === LAYOUT_PHASE || phase === SHOW_PHASE) {
      if (!isVisible(fiber, false)) return;
      if (!state.mounted) {
        state.mounted = true;
        instance.componentDidMount?.();
      } else if (state.previousProps !== null) {
        instance.componentDidUpdate?.(state.previousProps, state.previousState, state.snapshot);
      }
      state.previousProps = null;
      const errors = state.errors;
      state.errors = null;
      if (errors) for (const error of errors) instance.componentDidCatch?.(error, { componentStack: "" });
      const callbacks = state.callbacks;
      state.callbacks = null;
      if (callbacks) for (const callback of callbacks) callback.call(instance);
    }
  },
  catch(fiber, error) {
    const state = fiber.state as State;
    if (!fiber.type.getDerivedStateFromError && !state.instance.componentDidCatch) return false;
    capture(fiber, error);
    state.failed = true;
    fiber.forced = true;
    request(fiber, COMMIT);
    schedule(fiber);
    return true;
  },
};
