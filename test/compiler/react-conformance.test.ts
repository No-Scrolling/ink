// Runs the same components on stock React and on Ink's runtime and compares what they do: the
// order of renders, effects and cleanups, and the tree on screen. React is the expected result.
// The Ink tree is rebuilt from the operations sent to Rust, so a wrong or missing one shows.
import { expect, test } from "bun:test";
import * as React from "react";
import TestRenderer from "react-test-renderer";

type Node = { type: string; props: Record<string, unknown>; children: Node[]; hidden: boolean; parent: Node | null };
const nodes = new Map<number, Node>();
const node = (type: string, props: Record<string, unknown> = {}): Node => ({ type, props, children: [], hidden: false, parent: null });
function detach(child: Node) {
  child.parent?.children.splice(child.parent.children.indexOf(child), 1);
  child.parent = null;
}
function apply(operations: any[]) {
  for (const op of operations) {
    if (op.op === "create") nodes.set(op.id, node(op.type, op.props));
    else if (op.op === "update") nodes.get(op.id)!.props = op.props;
    else if (op.op === "text") for (let i = 0; i < op.changes.length; i += 2) nodes.get(op.changes[i])!.props = { text: op.changes[i + 1] };
    else if (op.op === "hidden") nodes.get(op.id)!.hidden = op.value;
    else {
      const parent = nodes.get(op.parent)!, child = nodes.get(op.id)!;
      detach(child);
      if (op.op === "remove") continue;
      const at = op.before === null ? parent.children.length : parent.children.indexOf(nodes.get(op.before)!);
      expect(at).toBeGreaterThanOrEqual(0);
      parent.children.splice(at, 0, child);
      child.parent = parent;
    }
  }
}
Object.assign(globalThis, { __inkCommit: apply, __inkPost() {}, IS_REACT_ACT_ENVIRONMENT: true });
const Ink = await import("../../packages/ink/src/react-compat");
const core = await import("../../packages/ink/src/fiber/core");
const { HostNode } = await import("../../packages/ink/src/host");

type Tree = string | { type: string; props: Record<string, unknown>; children: Tree[] };
function screen(children: Node[]): Tree[] {
  return children.filter(child => !child.hidden).map(child => child.type === "#text" ? child.props.text as string
    : { type: child.type, props: child.props, children: screen(child.children) });
}
function expected(json: any): Tree[] {
  if (json === null) return [];
  if (Array.isArray(json)) return json.flatMap(expected);
  if (typeof json === "string") return [json];
  const { children: _, ref: __, ...props } = json.props;
  return [{ type: json.type, props, children: expected(json.children) }];
}

type Log = (entry: string) => void;
type Scenario = (react: typeof React, log: Log) => { app: React.ReactNode; steps: (() => unknown)[] };
type Frame = { step: number; log: string[]; tree: Tree[] };

const settle = async () => { for (let i = 0; i < 3; i++) await new Promise(resolve => setTimeout(resolve, 0)); };

async function onReact(scenario: Scenario): Promise<Frame[]> {
  const log: string[] = [];
  const { app, steps } = scenario(React, entry => log.push(entry));
  let renderer!: TestRenderer.ReactTestRenderer;
  const errors = console.error;
  console.error = () => {};
  try {
    const frames: Frame[] = [];
    for (let step = 0; step <= steps.length; step++) {
      await React.act(async () => {
        if (step === 0) renderer = TestRenderer.create(app, { createNodeMock: () => ({}) });
        else await steps[step - 1]();
      });
      await React.act(settle);
      frames.push({ step, log: log.splice(0), tree: expected(renderer.toJSON()) });
    }
    await React.act(async () => renderer.unmount());
    frames.push({ step: -1, log: log.splice(0), tree: [] });
    return frames;
  } finally { console.error = errors; }
}

async function onInk(scenario: Scenario): Promise<Frame[]> {
  const log: string[] = [];
  const { app, steps } = scenario(Ink.default as unknown as typeof React, entry => log.push(entry));
  nodes.clear();
  const top = node("#root");
  nodes.set(0, top);
  const root = core.createRoot(new HostNode("#root"));
  const frames: Frame[] = [];
  for (let step = 0; step <= steps.length; step++) {
    if (step === 0) core.updateRoot(root, app);
    else await steps[step - 1]();
    await settle();
    frames.push({ step, log: log.splice(0), tree: screen(top.children) });
  }
  core.updateRoot(root, null);
  await settle();
  frames.push({ step: -1, log: log.splice(0), tree: screen(top.children) });
  core.mountedRoots().splice(0);
  return frames;
}

function conforms(name: string, scenario: Scenario) {
  test(name, async () => {
    const react = await onReact(scenario);
    expect(await onInk(scenario)).toEqual(react);
  });
}

function useLogged(R: typeof React, log: Log, name: string, value: unknown = "") {
  R.useInsertionEffect(() => { log(`${name} insertion ${value}`); return () => log(`${name} insertion cleanup ${value}`); }, [value]);
  R.useLayoutEffect(() => { log(`${name} layout ${value}`); return () => log(`${name} layout cleanup ${value}`); }, [value]);
  R.useEffect(() => { log(`${name} passive ${value}`); return () => log(`${name} passive cleanup ${value}`); }, [value]);
}

conforms("effects and refs run in React's order through parents and siblings", (R, log) => {
  const h = R.createElement;
  let set!: (value: number) => void, show!: (value: boolean) => void;
  function Leaf({ name, value }: { name: string; value: number }) {
    log(`render ${name}`);
    useLogged(R, log, name, value);
    const ref = R.useCallback((element: unknown) => { log(`${name} ref ${!!element} ${value}`); return () => log(`${name} ref cleanup ${value}`); }, [value]);
    return h("view", { ref, name, value });
  }
  function Parent({ name, value, children }: { name: string; value: number; children?: React.ReactNode }) {
    useLogged(R, log, name, value);
    return h("group", { name }, children);
  }
  function App() {
    const [value, setValue] = R.useState(0);
    const [shown, setShown] = R.useState(true);
    set = setValue; show = setShown;
    useLogged(R, log, "app", value);
    return h(Parent, { name: "outer", value },
      shown && h(Parent, { name: "left", value }, h(Leaf, { name: "a", value }), h(Leaf, { name: "b", value })),
      h(Leaf, { name: "c", value: 0 }));
  }
  return { app: h(App), steps: [() => set(1), () => show(false), () => show(true), () => { set(2); show(false); }] };
});

conforms("updates batch, bail out and apply during render", (R, log) => {
  const h = R.createElement;
  let act!: Record<string, () => void>;
  function Derived({ input }: { input: number }) {
    const [seen, setSeen] = R.useState(input);
    const [changes, setChanges] = R.useState(0);
    if (seen !== input) { setSeen(input); setChanges(count => count + 1); }
    log(`derived ${input} ${seen} ${changes}`);
    return h("view", { changes });
  }
  const Still = R.memo(function Still() { log("still"); return "still"; });
  function App() {
    const [count, setCount] = R.useState(0);
    const [other, setOther] = R.useState("x");
    const [total, add] = R.useReducer((sum: number, by: number) => sum + by, 0);
    log(`app ${count} ${other} ${total}`);
    R.useLayoutEffect(() => { if (count === 5) setOther("from layout"); }, [count]);
    R.useEffect(() => { if (count === 5) add(100); }, [count]);
    const doubled = R.useMemo(() => { log("memo"); return count * 2; }, [count]);
    act = {
      batch: () => { setCount(c => c + 1); setCount(c => c + 1); setOther("y"); add(2); add(3); },
      same: () => { setOther("y"); },
      later: () => { setTimeout(() => { setCount(4); setCount(c => c + 1); }, 0); },
    };
    return h("view", { doubled, total, other }, count, h(Derived, { input: count }), h(Still));
  }
  return { app: h(App), steps: [() => act.batch(), () => act.batch(), () => act.later()] };
});

conforms("keyed children move with their state, and holes keep positions", (R, log) => {
  const h = R.createElement;
  let set!: (value: string[]) => void;
  function Row({ id }: { id: string }) {
    const [born] = R.useState(() => { log(`born ${id}`); return id; });
    R.useLayoutEffect(() => () => log(`gone ${id}`), []);
    return id.startsWith("g") ? [h("view", { key: 1, born }), born] : h("view", { born });
  }
  function App() {
    const [ids, setIds] = R.useState(["a", "b", "c", "d", "e"]);
    set = setIds;
    return h("list", null,
      ids.length > 2 && h("head", null),
      ids.map(id => h(Row, { key: id, id })),
      h(R.Fragment, null, ids.length % 2 ? "odd" : null, h("tail", null)));
  }
  return { app: h(App), steps: [
    () => set(["e", "a", "b", "c", "d"]), () => set(["d", "c", "b", "a", "e"]), () => set(["g1", "a", "g2", "c"]),
    () => set(["g2", "c", "g1"]), () => set([]), () => set(["z", "g1", "a"]),
  ] };
});

conforms("context reaches consumers through memo and unchanged elements", (R, log) => {
  const h = R.createElement;
  const Theme = R.createContext("default");
  let set!: (value: string) => void;
  const Reader = R.memo(function Reader({ name }: { name: string }) {
    const theme = R.useContext(Theme);
    // React 19 renders a consumer of a nested provider again, to no effect. Ink does not.
    if (name !== "nested") log(`${name} ${theme}`);
    return h("view", { theme });
  });
  const Middle = R.memo(function Middle() {
    log("middle");
    return h("group", null, h(Reader, { name: "inner" }),
      h(Theme.Provider, { value: "nested" }, h(Reader, { name: "nested" })),
      h(Theme.Consumer, null, (value: string) => value));
  });
  const retained = h(Reader, { name: "retained" });
  function App() {
    const [value, setValue] = R.useState("first");
    set = setValue;
    return h(R.Fragment, null, h(Theme.Provider, { value }, h(Middle), retained), h(Reader, { name: "outside" }));
  }
  return { app: h(App), steps: [() => set("second"), () => set("second"), () => set("third")] };
});

conforms("error boundaries take render and effect errors", (R, log) => {
  const h = R.createElement;
  let fail!: (where: string) => void;
  function Child({ where }: { where: string }) {
    useLogged(R, log, "sibling-of-" + where);
    return h("view", null);
  }
  function Faulty({ mode }: { mode: string }) {
    if (mode === "render") throw new Error("render failed");
    R.useLayoutEffect(() => { if (mode === "layout") throw new Error("layout failed"); }, [mode]);
    R.useEffect(() => { if (mode === "passive") throw new Error("passive failed"); }, [mode]);
    return mode;
  }
  class Boundary extends R.Component<{ name: string; children?: React.ReactNode }, { error: string | null }> {
    state = { error: null as string | null };
    static getDerivedStateFromError(error: Error) { return { error: error.message }; }
    componentDidCatch(error: Error) { log(`${this.props.name} caught ${error.message}`); }
    render() {
      return this.state.error ? h("fallback", { error: this.state.error }) : this.props.children;
    }
  }
  function App() {
    const [mode, setMode] = R.useState("fine");
    fail = setMode;
    return h("view", null, ...["render", "layout", "passive"].map(where =>
      h(Boundary, { key: where, name: where }, h(Child, { where }), h(Faulty, { mode: mode === where ? where : "fine" }))));
  }
  return { app: h(App), steps: [() => fail("render"), () => fail("layout"), () => fail("passive")] };
});

conforms("Suspense shows the fallback, keeps state and disconnects layout effects", (R, log) => {
  const h = R.createElement;
  const promises = new Map<string, Promise<void>>(), resolvers = new Map<string, () => void>(), done = new Set<string>();
  let set!: (value: string) => void, bump!: () => void;
  function Data({ id }: { id: string }) {
    if (!done.has(id)) {
      let promise = promises.get(id);
      if (!promise) promises.set(id, promise = new Promise<void>(resolve => resolvers.set(id, () => { done.add(id); resolve(); })));
      throw promise;
    }
    useLogged(R, log, "data", id);
    return h("data", { id });
  }
  function Keep() {
    const [count, setCount] = R.useState(0);
    bump = () => setCount(value => value + 1);
    useLogged(R, log, "keep");
    return h("keep", { count, ref: R.useCallback((element: unknown) => log(`keep ref ${!!element}`), []) });
  }
  function Spinner() {
    useLogged(R, log, "spinner");
    return "loading";
  }
  const Lazy = R.lazy(() => new Promise<{ default: () => React.ReactNode }>(resolve =>
    resolvers.set("lazy", () => resolve({ default: () => h("lazy", null) }))));
  function App() {
    const [id, setId] = R.useState("one");
    set = setId;
    return h("view", null,
      h(R.Suspense, { fallback: h(Spinner) }, h(Keep), h(Data, { id })),
      h(R.Suspense, { fallback: "waiting" }, h(Lazy)));
  }
  return { app: h(App), steps: [
    () => resolvers.get("one")!(), () => resolvers.get("lazy")!(), () => bump(), () => set("two"), () => resolvers.get("two")!(),
  ] };
});

conforms("refs of every kind follow commits", (R, log) => {
  const h = R.createElement;
  let set!: (value: number) => void;
  const object = R.createRef<any>();
  const handle = R.createRef<{ value: number }>();
  const Forward = R.forwardRef(function Forward({ value }: { value: number }, ref: React.Ref<{ value: number }>) {
    R.useImperativeHandle(ref, () => { log(`handle ${value}`); return { value }; }, [value]);
    return h("view", null);
  });
  function Plain({ ref }: { ref?: React.Ref<unknown> }) { return h("plain", { ref }); }
  function App() {
    const [value, setValue] = R.useState(0);
    set = setValue;
    const event = R.useEffectEvent(() => log(`event sees ${value}`));
    R.useLayoutEffect(() => { event(); return () => event(); }, [value]);
    R.useEffect(() => { log(`object ${!!object.current} handle ${handle.current?.value}`); });
    return h(R.Fragment, null,
      h("view", { ref: value % 2 ? object : null }),
      h(Plain, { ref: (element: unknown) => { log(`inline ${!!element}`); } }),
      h(Forward, { ref: handle, value: Math.floor(value / 2) }));
  }
  return { app: h(App), steps: [() => set(1), () => set(2), () => set(3)] };
});

conforms("Activity disconnects effects and keeps state", (R, log) => {
  const h = R.createElement;
  let show!: (value: boolean) => void, bump!: () => void;
  const Child = R.memo(function Child() {
    useLogged(R, log, "child");
    return "child";
  });
  function Parent() {
    const [count, setCount] = R.useState(0);
    bump = () => setCount(value => value + 1);
    useLogged(R, log, "parent", count);
    return h("view", { count, ref: (element: unknown) => { log(`ref ${!!element}`); } }, h(Child));
  }
  function App() {
    const [visible, setVisible] = R.useState(false);
    show = setVisible;
    return h(R.Activity, { mode: visible ? "visible" : "hidden" }, h(Parent));
  }
  return { app: h(App), steps: [() => show(true), () => show(false), () => bump(), () => show(true)] };
});

conforms("class lifecycles and pure updates", (R, log) => {
  const h = R.createElement;
  let set!: (value: number) => void, inner!: any;
  class Child extends R.Component<{ value: number }, { extra: number; doubled: number }> {
    state = { extra: 0, doubled: 0 };
    static getDerivedStateFromProps(props: { value: number }) { return { doubled: props.value * 2 }; }
    componentDidMount() { log("mount"); }
    shouldComponentUpdate(props: { value: number }, state: { extra: number }) { return props.value !== 2 || state.extra !== this.state.extra; }
    componentDidUpdate(props: { value: number }, state: { extra: number }) { log(`update ${props.value}>${this.props.value} ${state.extra}>${this.state.extra}`); }
    componentWillUnmount() { log("unmount"); }
    render() { inner = this; log("render"); return h("view", { ...this.state, value: this.props.value }); }
  }
  class Pure extends R.PureComponent<{ parity: number }> {
    render() { log("pure"); return h("pure", { parity: this.props.parity }); }
  }
  function App() {
    const [value, setValue] = R.useState(0);
    set = setValue;
    return h(R.Fragment, null, h(Child, { value }), h(Pure, { parity: value % 2 }));
  }
  const steps = [() => set(1), () => set(2), () => inner.setState((state: any) => ({ extra: state.extra + 1 }), () => log("callback")),
    () => inner.forceUpdate(), () => set(3)];
  return { app: h(App), steps };
});

conforms("Children and cloneElement give React's keys", (R, log) => {
  const h = R.createElement;
  const children = [h("a", { key: "x" }), [h("b"), h("c", { key: "y:=" })], null, "text", 4];
  function App() {
    const listed = R.Children.toArray(children);
    log(listed.map(child => R.isValidElement(child) ? child.key : String(child)).join("|"));
    log(String(R.Children.count(children)));
    const mapped = R.Children.map(children, (child, index) => R.isValidElement(child) ? R.cloneElement(child, { index } as never) : child);
    log(mapped!.map(child => R.isValidElement(child) ? child.key : String(child)).join("|"));
    return mapped;
  }
  return { app: h(App), steps: [] };
});

conforms("a failure deep below a boundary is taken without rendering the path to it", (R, log) => {
  const h = R.createElement;
  let fail!: () => void, reset!: () => void;
  function Deep() {
    const [failed, setFailed] = R.useState(false);
    fail = () => setFailed(true);
    if (failed) throw new Error("deep");
    useLogged(R, log, "deep");
    return h("view", null);
  }
  class Boundary extends R.Component<{ children?: React.ReactNode }, { failed: boolean }> {
    state = { failed: false };
    static getDerivedStateFromError() { return { failed: true }; }
    render() {
      reset = () => this.setState({ failed: false });
      return this.state.failed ? "failed" : this.props.children;
    }
  }
  function Between() { return h("group", null, h(Deep)); }
  return { app: h(Boundary, null, h(Between)), steps: [() => fail(), () => reset()] };
});

conforms("memo wraps forwardRef and classes, and takes a comparison", (R, log) => {
  const h = R.createElement;
  let set!: (value: number) => void;
  const ref = R.createRef<any>();
  const Forward = R.memo(R.forwardRef(function Forward({ parity }: { parity: number }, given: React.Ref<unknown>) {
    log(`forward ${parity}`);
    return h("view", { ref: given, parity });
  }));
  class Plain extends R.Component<{ parity: number }> {
    componentDidMount() { log("plain mounted"); }
    render() { log(`plain ${this.props.parity}`); return h("plain", null); }
  }
  const Classed = R.memo(Plain);
  const Compared = R.memo(function Compared({ value }: { value: number }) {
    log(`compared ${value}`);
    return h("compared", { value });
  }, (before, after) => after.value % 3 !== 0);
  function App() {
    const [value, setValue] = R.useState(0);
    set = setValue;
    R.useLayoutEffect(() => { log(`ref ${!!ref.current}`); }, []);
    return [h(Forward, { key: 1, ref, parity: value % 2 }), h(Classed, { key: 2, parity: value % 2 }), h(Compared, { key: 3, value })];
  }
  return { app: h(App), steps: [() => set(2), () => set(3)] };
});

conforms("external stores, transitions, deferred values and use", (R, log) => {
  const h = R.createElement;
  let value = 1;
  const listeners = new Set<() => void>();
  const subscribe = (listener: () => void) => { listeners.add(listener); return () => { listeners.delete(listener); }; };
  const Theme = R.createContext("light");
  let resolve!: (value: string) => void, start!: (action: () => void) => void, set!: (value: number) => void;
  const promise = new Promise<string>(done => { resolve = done; });
  function Used() { return h("used", { theme: R.use(Theme), data: R.use(promise) }); }
  function App() {
    const stored = R.useSyncExternalStore(subscribe, () => value);
    const [pending, transition] = R.useTransition();
    const [count, setCount] = R.useState(0);
    start = transition; set = setCount;
    // Ink renders nothing twice to defer a value, but it does give the initial one first.
    const deferred = R.useDeferredValue("later", "first");
    log(`app ${stored} ${pending} ${count} ${deferred}`);
    return h("view", { stored, pending, count, deferred }, h(R.Suspense, { fallback: "wait" }, h(Used)));
  }
  return { app: h(App), steps: [
    () => resolve("ready"), () => { value = 2; for (const listener of listeners) listener(); },
    () => start(() => set(5)), () => set(6),
  ] };
});

conforms("Suspense and classes inside a hidden Activity", (R, log) => {
  const h = R.createElement;
  let show!: (value: boolean) => void;
  class Classed extends R.Component {
    componentDidMount() { log("class mount"); }
    componentWillUnmount() { log("class unmount"); }
    render() { return h("classed", null); }
  }
  let resolve!: () => void, ready = false;
  const promise = new Promise<void>(done => { resolve = () => { ready = true; done(); }; });
  function Data() {
    if (!ready) throw promise;
    useLogged(R, log, "data");
    return "data";
  }
  function App() {
    const [visible, setVisible] = R.useState(true);
    show = setVisible;
    return h(R.Activity, { mode: visible ? "visible" : "hidden" }, h(Classed), h(R.Suspense, { fallback: "wait" }, h(Data)));
  }
  return { app: h(App), steps: [() => resolve(), () => show(false), () => show(true)] };
});

conforms("boundaries nest: a failing fallback and a suspension inside a suspension", (R, log) => {
  const h = R.createElement;
  let step!: (value: number) => void;
  let first!: () => void, second!: () => void;
  const ready = new Set<number>();
  const promises = [new Promise<void>(done => { first = () => { ready.add(1); done(); }; }),
    new Promise<void>(done => { second = () => { ready.add(2); done(); }; })];
  function Data({ n }: { n: 1 | 2 }) {
    if (!ready.has(n)) throw promises[n - 1];
    useLogged(R, log, "data", n);
    return h("data", { n });
  }
  class Boundary extends R.Component<{ name: string; fallback: React.ReactNode; children?: React.ReactNode }, { failed: boolean }> {
    state = { failed: false };
    static getDerivedStateFromError() { return { failed: true }; }
    componentDidCatch(error: Error) { log(`${this.props.name} caught ${error.message}`); }
    render() { return this.state.failed ? this.props.fallback : this.props.children; }
  }
  function Throws({ message }: { message: string }): never { throw new Error(message); }
  function App() {
    const [value, setValue] = R.useState(0);
    step = setValue;
    return [
      h(Boundary, { key: "outer", name: "outer", fallback: "outer failed" },
        h(Boundary, { name: "inner", fallback: h(Throws, { message: "fallback" }) },
          value === 1 ? h(Throws, { message: "child" }) : h("fine", null))),
      h(R.Suspense, { key: "s", fallback: "one" }, h(Data, { n: 1 }),
        h(R.Suspense, { fallback: "two" }, h(Data, { n: 2 }))),
      value === 2 ? null : h(R.Suspense, { key: "gone", fallback: "gone soon" }, h(Data, { n: 2 })),
    ];
  }
  return { app: h(App), steps: [() => step(1), () => step(2), () => first(), () => second()] };
});

conforms("keys keep their place when types change and fragments move", (R, log) => {
  const h = R.createElement;
  let set!: (value: number) => void;
  function One() { useLogged(R, log, "one"); return h("one", null); }
  function Two() { useLogged(R, log, "two"); return h("two", null); }
  function App() {
    const [value, setValue] = R.useState(0);
    set = setValue;
    R.useLayoutEffect(() => { if (value === 3) setValue(4); });
    const pair = h(R.Fragment, { key: "pair" }, h("a", null), h("b", null));
    const last = h(value % 2 ? Two : One, { key: "swapped" });
    return h("view", null, value % 2 ? [last, h("middle", { key: "m" }), pair] : [pair, h("middle", { key: "m" }), last],
      value > 3 && h("extra", null));
  }
  return { app: h(App), steps: [() => set(1), () => set(2), () => set(3)] };
});

function boundary(R: typeof React, log: Log) {
  return class Boundary extends R.Component<{ children?: React.ReactNode }, { error: Error | null }> {
    state = { error: null as Error | null };
    static getDerivedStateFromError(error: Error) { return { error }; }
    componentDidCatch(error: Error) { log(`caught ${error.message}`); }
    render() { return this.state.error ? "failed" : this.props.children; }
  };
}

conforms("class lifecycles run among the refs and effects of children, siblings and parents", (R, log) => {
  const h = R.createElement;
  let set!: (value: number) => void, show!: (value: boolean) => void;
  class Classed extends R.Component<{ name: string; value: number; children?: React.ReactNode }> {
    node = R.createRef<unknown>();
    componentDidMount() { log(`${this.props.name} mount ref ${!!this.node.current}`); }
    getSnapshotBeforeUpdate(before: { value: number }) { log(`${this.props.name} snapshot ${before.value}`); return `from ${before.value}`; }
    componentDidUpdate(before: { value: number }, _: unknown, snapshot: string) { log(`${this.props.name} update ${before.value} ${snapshot} ref ${!!this.node.current}`); }
    componentWillUnmount() { log(`${this.props.name} unmount`); }
    render() { return h("view", { ref: this.node }, this.props.children); }
  }
  // Nothing else of this one asks to be told of a commit.
  class Leaving extends R.Component { componentWillUnmount() { log("leaving unmount"); } render() { return null; } }
  function Leaf({ value }: { value: number }) { useLogged(R, log, "leaf", value); return "leaf"; }
  function App() {
    const [value, setValue] = R.useState(0);
    const [shown, setShown] = R.useState(true);
    const [visible, setVisible] = R.useState(true);
    set = setValue; show = value => { setShown(value); setVisible(value); };
    const instance = R.useCallback((instance: unknown) => log(`instance ref ${!!instance}`), []);
    // The same element, because Ink does not render new props while they are hidden.
    const hidden = R.useMemo(() => h(Classed, { name: "hidden", value: 0, ref: instance }, h(Leaf, { value: 0 })), []);
    return h(R.Fragment, null,
      h(Classed, { name: "outer", value, ref: instance },
        shown && h(Classed, { name: "gone", value }, h(Leaf, { value })), h(Leaving, { key: value }), h(Classed, { name: "inner", value }), h(Leaf, { value })),
      h(R.Activity, { mode: visible ? "visible" : "hidden" }, hidden));
  }
  return { app: h(App), steps: [() => set(1), () => { set(2); show(false); }, () => set(3), () => show(true)] };
});

for (const where of ["componentDidMount", "getSnapshotBeforeUpdate", "componentDidUpdate", "componentWillUnmount", "a callback"]) {
  conforms(`an error in ${where} goes to the boundary and the commit goes on`, (R, log) => {
    const h = R.createElement;
    let instance!: React.Component, set!: (value: number) => void;
    class Faulty extends R.Component { render() { instance = this; return "faulty"; } }
    class Fine extends R.Component<{ value: number }> {
      componentDidMount() { log("fine mount"); }
      componentDidUpdate() { log("fine update"); }
      componentWillUnmount() { log("fine unmount"); }
      render() { return h("view", { ref: (element: unknown) => { log(`fine ref ${!!element}`); } }); }
    }
    Object.assign(Faulty.prototype, { componentDidUpdate() {}, [where]() { throw new Error(where); } });
    function App() {
      const [value, setValue] = R.useState(0);
      set = setValue;
      useLogged(R, log, "app", value);
      return h(R.Fragment, null, h(boundaryOf, null, value < 2 && h(Faulty)), h(Fine, { value }));
    }
    const boundaryOf = boundary(R, log);
    return { app: h(App), steps: [() => set(1), () => instance.setState({}, where === "a callback" ? () => { throw new Error(where); } : undefined), () => set(2)] };
  });
}

conforms("a boundary without getDerivedStateFromError is empty until it sets its state", (R, log) => {
  const h = R.createElement;
  class Boundary extends R.Component<{ children?: React.ReactNode }, { failed: string }> {
    state = { failed: "" };
    componentDidCatch(error: Error) { log(`caught ${error.message}`); this.setState({ failed: error.message }); }
    render() { return this.state.failed || this.props.children; }
  }
  function Throws(): never { throw new Error("render"); }
  class Mounts extends R.Component { componentDidMount() { throw new Error("mount"); } render() { return null; } }
  return { app: [h(Boundary, { key: 1 }, h(Throws)), h(Boundary, { key: 2 }, h(Mounts))], steps: [] };
});

conforms("callbacks of updates made in lifecycles wait for their own commit", (R, log) => {
  const h = R.createElement;
  let instance!: React.Component;
  class Measured extends R.Component<{}, { width: number; height: number }> {
    state = { width: 0, height: 0 };
    componentDidMount() { this.setState({ width: 1 }, () => log(`width ${this.state.width}`)); log("mounted"); }
    componentDidUpdate(_: {}, before: { width: number }) {
      if (before.width !== this.state.width) this.setState({ height: this.state.width }, () => log(`height ${this.state.height}`));
      log("updated");
    }
    render() { instance = this; return h("view", this.state); }
  }
  return { app: h(Measured), steps: [() => instance.setState({ width: 7 }, () => log("own"))] };
});

conforms("nested updates have a limit in layout effects and none in passive ones", (R, log) => {
  const h = R.createElement;
  let go!: (value: number) => void;
  function Chain() {
    const [value, setValue] = R.useState(0);
    go = setValue;
    R.useEffect(() => { if (value && value < 80) setValue(value + 1); }, [value]);
    return h("view", { value });
  }
  let renders = 0;
  function Loop({ until }: { until: number }) {
    const [value, setValue] = R.useState(0);
    renders++;
    R.useLayoutEffect(() => { if (value < until) setValue(value + 1); });
    R.useEffect(() => () => log(`${renders} renders`), []);
    return h("view", { value });
  }
  const Boundary = boundary(R, () => {});
  function App() {
    const [until, setUntil] = R.useState(40);
    R.useEffect(() => { if (until === 40) log(`${renders} renders`); }, [until]);
    limit = setUntil;
    return [h(Chain, { key: 1 }), h(Boundary, { key: 2 }, h(Loop, { until }))];
  }
  let limit!: (value: number) => void;
  return { app: h(App), steps: [() => go(1), () => limit(Infinity)] };
});

conforms("errors of transitions reach the boundary and not the caller", (R, log) => {
  const h = R.createElement;
  const Boundary = boundary(R, log);
  const starts: ((action: () => unknown) => void)[] = [];
  function Action({ index }: { index: number }) {
    const [pending, start] = R.useTransition();
    starts[index] = start as typeof starts[0];
    log(`${index} ${pending}`);
    return h("view", { pending });
  }
  return { app: [0, 1, 2].map(index => h(Boundary, { key: index }, h(Action, { index }))), steps: [
    () => { try { starts[0](() => { throw new Error("sync"); }); } catch { log("thrown"); } },
    () => starts[1](async () => { await null; throw new Error("async"); }),
    () => starts[2](async () => { await null; }),
  ] };
});

conforms("useActionState runs calls in order and shows the last state when all are done", (R, log) => {
  const h = R.createElement;
  const Boundary = boundary(R, log);
  let call!: (payload: string) => void, add!: (by: number) => void;
  const resolvers: (() => void)[] = [];
  function Form() {
    const [state, dispatch, pending] = R.useActionState(async (state: string, payload: string) => {
      log(`run ${payload} on ${state}`);
      await new Promise<void>(resolve => resolvers.push(resolve));
      if (payload === "bad") throw new Error("bad");
      return state + payload;
    }, "");
    call = payload => R.startTransition(() => dispatch(payload));
    // React renders and abandons more often while it waits.
    return h("form", { state, pending });
  }
  function Counter() {
    const [count, dispatch, pending] = R.useActionState((count: number, by: number) => count + by, 10);
    add = dispatch;
    log(`count ${count} ${pending}`);
    return h("count", { count, pending });
  }
  return { app: [h(Boundary, { key: 1 }, h(Form)), h(Counter, { key: 2 })], steps: [
    () => { call("a"); call("b"); }, () => resolvers[0](), () => resolvers[1](),
    () => R.startTransition(() => { add(1); add(2); }), () => add(4),
    () => { call("bad"); call("never"); }, () => resolvers[2](), () => call("ignored"),
  ] };
});

conforms("useOptimistic shows updates over the newest state until their action ends", (R, log) => {
  const h = R.createElement;
  let send!: (text: string) => void, receive!: (text: string) => void, flash!: () => void;
  const resolvers: (() => void)[] = [];
  function Thread() {
    const [messages, setMessages] = R.useState(["hello"]);
    const [shown, addMessage] = R.useOptimistic(messages, (list: string[], text: string) => [...list, text + "…"]);
    const [likes, setLikes] = R.useState(1);
    const [liked, setLiked] = R.useOptimistic(likes);
    receive = text => setMessages(list => [...list, text]);
    send = text => R.startTransition(async () => {
      addMessage(text);
      await new Promise<void>(resolve => resolvers.push(resolve));
      if (text !== "lost") R.startTransition(() => setMessages(list => [...list, text]));
    });
    flash = () => R.startTransition(() => { setLiked(count => count + 1); setLikes(5); });
    log(`${shown.join()} ${liked}`);
    return h("view", { shown, liked });
  }
  return { app: h(Thread), steps: [
    () => send("one"), () => receive("other"), () => resolvers[0](), () => send("lost"), () => resolvers[1](), () => flash(),
  ] };
});

conforms("useOptimistic lasts through every call which useActionState has waiting", (R, log) => {
  const h = R.createElement;
  let send!: (text: string) => void;
  const resolvers: (() => void)[] = [];
  function Thread() {
    const [messages, dispatch, pending] = R.useActionState(async (list: string[], text: string) => {
      await new Promise<void>(resolve => resolvers.push(resolve));
      return [...list, text];
    }, []);
    const [shown, add] = R.useOptimistic(messages, (list: string[], text: string) => [...list, text + "…"]);
    send = text => R.startTransition(() => { add(text); dispatch(text); });
    return h("view", { shown, pending });
  }
  return { app: h(Thread), steps: [() => send("one"), () => send("two"), () => resolvers[0](), () => resolvers[1]()] };
});

// React passes them to `reportError`. In Ink they are like any other error which nothing catches.
test("startTransition outside a component reports errors and does not throw them", async () => {
  const errors: string[] = [], microtask = globalThis.queueMicrotask;
  globalThis.queueMicrotask = run => microtask(() => { try { run(); } catch (error) { errors.push((error as Error).message); } });
  try {
    Ink.startTransition(() => { throw new Error("sync"); });
    Ink.startTransition(async () => { throw new Error("async"); });
    await settle();
  } finally { globalThis.queueMicrotask = microtask; }
  expect(errors).toEqual(["sync", "async"]);
});

// Random edits to nested keyed and unkeyed lists, so that reordering is tried in many shapes.
for (let seed = 1; seed <= 40; seed++) conforms(`random tree edits ${seed}`, (R, log) => {
  const h = R.createElement;
  let state = seed * 2654435761 % 2147483647;
  const random = (limit: number) => (state = state * 48271 % 2147483647) % limit;
  type Item = { id: number; shape: number; items: Item[] };
  let next = 0;
  const make = (depth: number): Item => ({ id: next++, shape: random(6), items: depth < 2 ? Array.from({ length: random(5) }, () => make(depth + 1)) : [] });
  const edit = (items: Item[], depth: number): Item[] => {
    const result = items.map(item => random(3) ? item : { ...item, shape: random(4) ? item.shape : random(6), items: edit(item.items, depth + 1) });
    for (let i = random(4); i > 0 && result.length; i--) result.splice(random(result.length + 1), 0, ...result.splice(random(result.length), 1 + random(3)));
    if (!random(3)) result.splice(random(result.length + 1), random(3));
    if (depth < 2) for (let i = random(3); i > 0; i--) result.splice(random(result.length + 1), 0, make(depth + 1));
    if (!random(8)) result.reverse();
    return result;
  };
  const View = ({ item }: { item: Item }): React.ReactNode => {
    R.useEffect(() => { log(`mount ${item.id}`); return () => log(`unmount ${item.id}`); }, []);
    const children = item.items.map(child => h(Item, { key: child.shape === 5 ? undefined : child.id, item: child }));
    switch (item.shape) {
      case 0: return h("view", { id: item.id }, children);
      case 1: return children;
      case 2: return h(R.Fragment, null, h("start", { id: item.id }), children, "end" + item.id);
      case 3: return children.length % 2 ? null : h("even", { id: item.id }, ...children);
      case 4: return [children, h("after", { key: "after", id: item.id })];
      default: return h("unkeyed", { id: item.id }, children.length, children);
    }
  };
  const Item = R.memo(View);
  let items = Array.from({ length: 6 }, () => make(0));
  let set!: (value: Item[]) => void;
  function App() {
    const [list, setList] = R.useState(items);
    set = setList;
    return list.map(item => h(Item, { key: item.id, item }));
  }
  // The edits are made up front, so both runtimes are given the same ones.
  const versions = Array.from({ length: 8 }, () => items = edit(items, 0));
  return { app: h(App), steps: versions.map(version => () => set(version)) };
});

// React's development build renders twice under StrictMode, so only Ink's behaviour is checked.
test("StrictMode passes its children through", async () => {
  const frames = await onInk((R) => ({ app: R.createElement(R.StrictMode, null, R.createElement("view")), steps: [] }));
  expect(frames[0].tree).toEqual([{ type: "view", props: {}, children: [] }]);
});

// React's portals need a DOM container. In Ink the container is a host node, taken from a ref.
test("a portal renders into another host node and is removed with its owner", async () => {
  const { createPortal } = await import("../../packages/ink/src/react-dom");
  const R = Ink.default as unknown as typeof React;
  let show!: (value: number) => void;
  function App() {
    const [shown, set] = R.useState(0);
    const [target, setTarget] = R.useState<unknown>(null);
    show = set;
    return R.createElement(R.Fragment, null,
      R.createElement("target", { ref: setTarget }),
      R.createElement("source", null, target && shown < 2 ? createPortal(R.createElement("sent", { shown }), target) : null));
  }
  const frames = await onInk(() => ({ app: R.createElement(App), steps: [() => show(1), () => show(2)] }));
  const at = (children: Tree[]) => [{ type: "target", props: {}, children }, { type: "source", props: {}, children: [] }];
  const sent = (shown: number) => ({ type: "sent", props: { shown }, children: [] });
  expect(frames.map(frame => frame.tree)).toEqual([at([sent(0)]), at([sent(1)]), at([]), []]);
});
