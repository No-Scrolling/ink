import { expect, test } from "bun:test";
import { mkdtemp, mkdir, rm, symlink, writeFile } from "node:fs/promises";
import { resolve } from "node:path";
import { createContext, runInContext } from "node:vm";

const repository = resolve(import.meta.dir, "../..");
type Operation = { op: string; id: number; type?: string; props?: Record<string, unknown>; changes?: (number | string)[]; value?: boolean; parent?: number };

async function project(run: (root: string, build: (source: string, development?: boolean) => Promise<string>) => Promise<void>) {
  await mkdir(resolve(repository, ".test-output"), { recursive: true });
  const root = await mkdtemp(resolve(repository, ".test-output/preact-contract-"));
  try {
    await mkdir(resolve(root, "node_modules"));
    await mkdir(resolve(root, ".ink"));
    await symlink(resolve(repository, "packages/ink"), resolve(root, "node_modules/ink"));
    await writeFile(resolve(root, "package.json"), '{"name":"preact-contract"}');
    await writeFile(resolve(root, "tsconfig.json"), '{"compilerOptions":{"jsx":"react-jsx"}}');
    await writeFile(resolve(root, ".ink/entry.tsx"), 'import { createElement } from "react"; import { render } from "ink/renderer"; import App from "../app"; render(createElement(App));');
    const build = async (source: string, development = false) => {
      await writeFile(resolve(root, "app.tsx"), source);
      const output = resolve(root, ".ink/app.js");
      const child = Bun.spawn([process.execPath, resolve(repository, "crates/ink-compiler/src/bundle-javascript.js"), root, resolve(root, ".ink/entry.tsx"), output, development ? "development" : "release"], { stdout: "pipe", stderr: "pipe" });
      const [code, stderr] = await Promise.all([child.exited, new Response(child.stderr).text()]);
      if (code) throw new Error(stderr);
      return Bun.file(output).text();
    };
    await run(root, build);
  } finally { await rm(root, { recursive: true, force: true }); }
}

function runtime() {
  const batches: Operation[][] = [];
  const messages: Record<string, unknown>[] = [];
  const context = createContext({
    queueMicrotask, setTimeout, clearTimeout, performance, AbortController,
    __inkCommit: (batch: Operation[]) => batches.push(JSON.parse(JSON.stringify(batch))),
    __inkPost: (source: string) => messages.push(JSON.parse(source)),
  });
  return {
    batches, messages,
    evaluate: (source: string) => runInContext(source, context),
    send: (command: string, extra = {}) => runInContext(`__inkReceive(${JSON.stringify(JSON.stringify({ type: "contract", command, ...extra }))})`, context),
    settle: async () => { await new Promise(resolve => setTimeout(resolve, 0)); },
  };
}

const counter = (label: string, extraHook = "") => `
import { useEffect, useState } from "react";
import { Screen, Text } from "ink";
import { onNativeMessage } from "ink/native";
export default function App() {
  const [count, setCount] = useState(0);
  ${extraHook}
  useEffect(() => onNativeMessage("contract", () => setCount(value => value + 1)), []);
  return <Screen><Text>{${JSON.stringify(label)} + ": " + count}</Text></Screen>;
}`;

test("empty React children stay absent across conditional updates and component returns", async () => {
  await project(async (_root, build) => {
    for (const development of [false, true]) {
      const app = runtime();
      app.evaluate(await build(`
import { useEffect, useState } from "react";
import { Button, Screen, Text } from "ink";
import { onNativeMessage } from "ink/native";
function Empty() { return ""; }
export default function App() {
  const [error, setError] = useState("");
  useEffect(() => onNativeMessage("contract", message => setError(message.value)), []);
  return <Screen>
    {error && <Text>{error}</Text>}
    <Empty />
    {["", null, false, ["", undefined]]}
    <Text key="mixed">Count {0}{""}{" "}</Text>
    <Button key="action">Continue</Button>
  </Screen>;
}`, development));
      await app.settle();
      const initial = app.batches.splice(0).flat();
      const creates = initial.filter(op => op.op === "create");
      expect(creates.filter(op => op.type === "#text").map(op => op.props?.text)).toEqual(["Count ", "0", " ", "Continue"]);
      const screen = creates.find(op => op.type === "Screen")!.id;
      const mixed = creates.find(op => op.type === "Text")!.id;
      const button = creates.find(op => op.type === "Button")!.id;
      expect(initial.filter(op => op.op === "insert" && op.parent === screen).map(op => op.id)).toEqual([mixed, button]);
      for (const value of ["Offline", "", "Reconnected"]) {
        app.send("error", { value }); await app.settle();
        const updates = app.batches.splice(0).flat();
        expect(updates.filter(op => op.op === "create").map(op => [op.type, op.props?.text])).toEqual(value ? [["Text", value]] : []);
        if (value) {
          const text = updates.find(op => op.op === "create")!.id;
          expect(updates).toContainEqual({ op: "insert", id: text, parent: screen, before: mixed });
        } else {
          expect(updates.filter(op => op.op === "remove")).toHaveLength(1);
        }
        expect(updates.some(op => (op.op === "create" || op.op === "remove") && (op.id === mixed || op.id === button))).toBe(false);
      }
      expect(app.messages).toEqual([]);
    }
  });
});

test("production JSX and compiler caches deliver current callbacks and batched text edits", async () => {
  await project(async (_root, build) => {
    const app = runtime();
    app.evaluate(await build(`
import React, { cloneElement, isValidElement, useState } from "react";
import { Screen, Stack, Text } from "ink";
export default function App() {
  const [count, setCount] = useState(0);
  const first = <Text>Unchanged source</Text>;
  if (!isValidElement(first) || !React.isValidElement(first)) throw new Error("Invalid Ink element");
  return <Screen><Stack>{cloneElement(first, {children: "First " + count})}<Text>{"Second " + count}</Text>
    <Text onPress={() => setCount(count + 1)}>Increase</Text><Text>Mixed {count}</Text></Stack></Screen>;
}`));
    await app.settle();
    const creates = app.batches.flat().filter(op => op.op === "create");
    expect(creates.map(op => [op.type, op.props?.text]).filter(([type]) => type === "Text")).toEqual([
      ["Text", "First 0"], ["Text", "Second 0"], ["Text", "Increase"], ["Text", undefined],
    ]);
    expect(creates.filter(op => op.type === "#text").map(op => op.props?.text)).toEqual(["Mixed ", "0"]);
    const mixedNumber = creates.find(op => op.type === "#text" && op.props?.text === "0")!.id;
    const first = creates.find(op => op.props?.text === "First 0")!.id;
    const second = creates.find(op => op.props?.text === "Second 0")!.id;
    const button = creates.find(op => op.props?.text === "Increase")!.id;
    app.batches.length = 0;
    for (let count = 1; count <= 2; count++) {
      app.evaluate(`__inkReceive(${JSON.stringify(JSON.stringify({ type: "event", id: button, name: "onPress", args: [] }))})`);
      await app.settle();
      expect(app.batches.splice(0).flat()).toEqual([{ op: "text", changes: [first, `First ${count}`, second, `Second ${count}`, mixedNumber, String(count)] }]);
    }
    expect(app.messages).toEqual([]);
  });
});

test("a child shared between a scalar and a frozen array keeps independent state and placement", async () => {
  await project(async (_root, build) => {
    const app = runtime();
    app.evaluate(await build(`
import { useState } from "react";
import { Screen, Stack, Text } from "ink";
function Counter() {
  const [count, setCount] = useState(0);
  return <Text onPress={() => setCount(count + 1)}>{"Count " + count}</Text>;
}
const shared = <Counter />;
const frozen = Object.freeze([shared]);
export default function App() {
  return <Screen><Stack>{shared}</Stack><Stack>{frozen}</Stack></Screen>;
}`));
    await app.settle();
    const initial = app.batches.splice(0).flat();
    const stacks = initial.filter(op => op.type === "Stack");
    const counters = initial.filter(op => op.props?.text === "Count 0");
    expect(stacks).toHaveLength(2);
    expect(counters).toHaveLength(2);
    for (const [index, counter] of counters.entries()) {
      expect(initial).toContainEqual({ op: "insert", id: counter.id, parent: stacks[index].id, before: null });
      app.evaluate(`__inkReceive(${JSON.stringify(JSON.stringify({ type: "event", id: counter.id, name: "onPress", args: [] }))})`);
      await app.settle();
      expect(app.batches.splice(0).flat()).toEqual([{ op: "text", changes: [counter.id, "Count 1"] }]);
    }
    expect(app.messages).toEqual([]);
  });
});

test("release defers the domain table until message links are needed", async () => {
  await project(async (_root, build) => {
    const app = runtime();
    // Observe the parser expanding its domain list without replacing the parser.
    app.evaluate(`
      globalThis.domainTables = 0;
      const split = String.prototype.split;
      String.prototype.split = function (...args) {
        const result = split.apply(this, args);
        if (args[0] === "|" && result.includes("com") && result.includes("org")) domainTables++;
        return result;
      };
    `);
    app.evaluate(await build(`
import { useEffect, useState } from "react";
import { Message, Text } from "ink";
import { onNativeMessage } from "ink/native";
export default function App() {
  const [open, setOpen] = useState(false);
  useEffect(() => onNativeMessage("contract", () => setOpen(true)), []);
  return open ? <Message timestamp={0} text="See example.org and example.co.uk." /> : <Text>Home</Text>;
}`));
    await app.settle();
    expect(app.batches.flat().some(op => op.props?.text === "Home")).toBe(true);
    expect(app.evaluate("domainTables")).toBe(0);
    app.send("open");
    await app.settle();
    expect(app.batches.flat().find(op => op.type === "MessageContent")?.props?.parts).toEqual([
      { text: "See " }, { text: "example.org", url: "https://example.org" },
      { text: " and " }, { text: "example.co.uk", url: "https://example.co.uk" }, { text: "." },
    ]);
    expect(app.evaluate("domainTables")).toBe(1);
  });
});

test("hidden screens retain state, disconnect Ink snapshots and reconnect with fresh data", async () => {
  await project(async (_root, build) => {
    const app = runtime();
    app.evaluate(await build(`
import { Activity, useEffect, useState } from "react";
import { Screen, Text, useSnapshot } from "ink";
import { onNativeMessage } from "ink/native";
let snapshot = { status: "ready", data: "Initial" };
const listeners = new Set();
const source = { getSnapshot: () => snapshot, subscribe(listener) {
  listeners.add(listener); __inkPost(JSON.stringify({type:"subscription", count:listeners.size}));
  return () => { listeners.delete(listener); __inkPost(JSON.stringify({type:"subscription", count:listeners.size})); };
}};
function Page() {
  const value = useSnapshot(source);
  const [count, setCount] = useState(0);
  return <Screen><Text>{value.data + " " + count}</Text><Text onPress={() => setCount(count + 1)}>Increase</Text></Screen>;
}
export default function App() {
  const [visible, setVisible] = useState(true);
  useEffect(() => onNativeMessage("contract", message => {
    if (message.command === "hide") setVisible(false);
    if (message.command === "show") setVisible(true);
    if (message.command === "publish") { snapshot = {status:"ready", data:"Fresh"}; for (const listener of listeners) listener(); }
  }), []);
  return <Activity mode={visible ? "visible" : "hidden"}><Page /></Activity>;
}`));
    await app.settle();
    const creates = app.batches.flat().filter(op => op.op === "create");
    const screen = creates.find(op => op.type === "Screen")!.id;
    const button = creates.find(op => op.props?.text === "Increase")!.id;
    app.evaluate(`__inkReceive(${JSON.stringify(JSON.stringify({ type: "event", id: button, name: "onPress", args: [] }))})`);
    await app.settle();
    expect(app.batches.flat().some(op => op.changes?.includes("Initial 1"))).toBe(true);
    app.batches.length = 0;
    app.send("hide"); await app.settle();
    expect(app.messages.filter(message => message.type === "subscription").map(message => message.count)).toEqual([1, 0]);
    expect(app.batches.flat().some(op => op.op === "hidden" && op.id === screen && op.value === true)).toBe(true);
    app.batches.length = 0;
    app.send("publish"); await app.settle();
    expect(app.batches).toEqual([]);
    app.send("show"); await app.settle();
    expect(app.messages.filter(message => message.type === "subscription").map(message => message.count)).toEqual([1, 0, 1]);
    expect(app.batches.flat().some(op => op.changes?.includes("Fresh 1"))).toBe(true);
    expect(app.batches.flat().some(op => op.op === "create" || op.op === "remove")).toBe(false);
  });
});

test("fast refresh preserves state for body edits and resets it when the hook signature changes", async () => {
  await project(async (_root, build) => {
    const app = runtime();
    app.evaluate(await build(counter("Before"), true));
    await app.settle();
    app.send("increase"); await app.settle();
    expect(app.batches.flat().some(op => op.props?.text === "Before: 1" || op.changes?.includes("Before: 1"))).toBe(true);
    app.batches.length = 0;
    app.evaluate(await build(counter("After"), true));
    await app.settle();
    expect(app.batches.flat().some(op => op.props?.text === "After: 1" || op.changes?.includes("After: 1"))).toBe(true);
    expect(app.batches.flat().some(op => op.op === "create" || op.op === "remove")).toBe(false);
    app.batches.length = 0;
    app.evaluate(await build(counter("Reset", "const [other] = useState(0);"), true));
    await app.settle();
    expect(app.batches.flat().some(op => op.props?.text === "Reset: 0" || op.changes?.includes("Reset: 0"))).toBe(true);
    expect(app.messages.filter(message => message.type === "error")).toEqual([]);
  });
}, 30_000);

test("Suspense replaces its fallback after a lazy component resolves", async () => {
  await project(async (_root, build) => {
    const app = runtime();
    app.evaluate(await build(`
import React, { lazy, Suspense, useEffect } from "react";
import { Screen, Text } from "ink";
import { onNativeMessage } from "ink/native";
let resolvePage;
const Page = lazy(() => new Promise(resolve => { resolvePage = resolve; }));
export default function App() {
  useEffect(() => onNativeMessage("contract", () => resolvePage({default: () => <Text>Ready</Text>})), []);
  return <Screen><Suspense fallback={<Text>Loading</Text>}><Page /></Suspense></Screen>;
}`));
    await app.settle();
    expect(app.batches.flat().some(op => op.props?.text === "Loading")).toBe(true);
    app.batches.length = 0;
    app.send("resolve"); await app.settle();
    expect(app.batches.flat().some(op => op.props?.text === "Ready")).toBe(true);
    expect(app.batches.flat().some(op => op.op === "remove")).toBe(true);
    expect(app.messages.filter(message => message.type === "error")).toEqual([]);
  });
});

const activityContract = `import { useLibraryEffects } from "effect-library";
import { Activity, memo, useEffect, useEffectEvent, useLayoutEffect, useState, useSyncExternalStore } from "react";
import { onNativeMessage } from "ink/native";
const log = label => __inkPost(JSON.stringify({type:"effect", label}));
let snapshot = 0;
let bump, read;
const listeners = new Set();
const subscribe = listener => { log("subscribe"); listeners.add(listener); return () => {log("unsubscribe");listeners.delete(listener);}; };
const getSnapshot = () => snapshot;
const Child = memo(function Child({value}) {
 useLibraryEffects("child", value);
 const data = useSyncExternalStore(subscribe, getSnapshot);
 return <Text>{"Data "+data}</Text>;
});
function Parent({value}) {
 useLibraryEffects("parent", value);
 const [count,setCount] = useState(0);
 bump = () => setCount(value => value + 1);
 read = useEffectEvent(() => __inkPost(JSON.stringify({type:"callback",count})));
 useLayoutEffect(() => { read(); return () => { read(); }; }, [count]);
 return <Stack><Text onPress={()=>setCount(count+1)}>{"Count "+count}</Text><Child value={value}/></Stack>;
}
export default function App() {
 const [visible,setVisible] = useState(true);
 const [value,setValue] = useState(0);
 const [mounted,setMounted] = useState(true);
 useEffect(() => onNativeMessage("contract", message => {
  if(message.command==="hide")setVisible(false);
  if(message.command==="show")setVisible(true);
  if(message.command==="change")setValue(1);
  if(message.command==="bump")bump();
  if(message.command==="read")read();
  if(message.command==="publish"){snapshot=2;for(const listener of listeners)listener();}
  if(message.command==="remove")setMounted(false);
 }),[]);
 return mounted && <Activity mode={visible?"visible":"hidden"}><Parent value={value}/></Activity>;
}
const Stack = "Stack", Text = "Text";
`;

// Expected ordering was checked against current main's real React renderer.
// The assertions describe the contract rather than comparing two runtimes.
test("Activity disconnects app and library effects in React order, retaining state and native nodes", async () => {
  await project(async (root, build) => {
    const library = resolve(root, "node_modules/effect-library");
    await mkdir(library);
    await writeFile(resolve(library, "package.json"), '{"name":"effect-library","main":"index.js"}');
    await writeFile(resolve(library, "index.js"), `import React from "react";
const log = label => __inkPost(JSON.stringify({type:"effect", label}));
export function useLibraryEffects(name, value) {
 React.useLayoutEffect(() => { log(name+" layout "+value); return () => log(name+" layout cleanup "+value); }, [value]);
 React.useEffect(() => { log(name+" passive "+value); return () => log(name+" passive cleanup "+value); }, [value]);
}
`);
    const app = runtime();
    const labels = () => app.messages.splice(0).filter(message => message.type === "effect").map(message => message.label);
    app.evaluate(await build(activityContract));
    await app.settle();
    expect(labels()).toEqual(["child layout 0", "parent layout 0", "child passive 0", "subscribe", "parent passive 0"]);
    const button = app.batches.flat().find(op => op.props?.text === "Count 0")!.id;
    app.evaluate(`__inkReceive(${JSON.stringify(JSON.stringify({type:"event",id:button,name:"onPress",args:[]}))})`);
    await app.settle();
    expect(app.messages.filter(message => message.type === "callback")).toEqual([{type:"callback",count:1},{type:"callback",count:1}]);
    expect(labels()).toEqual([]);
    app.batches.length = 0;
    app.send("hide"); await app.settle();
    expect(labels()).toEqual(["parent layout cleanup 0", "child layout cleanup 0", "parent passive cleanup 0", "child passive cleanup 0", "unsubscribe"]);
    app.batches.length = 0;
    app.send("change"); await app.settle();
    app.send("bump"); await app.settle();
    expect(app.messages.filter(message => message.type === "callback")).toEqual([]);
    app.send("read"); await app.settle();
    expect(app.messages).toContainEqual({type:"callback",count:2});
    app.send("publish"); await app.settle();
    expect(labels()).toEqual([]);
    app.send("show"); await app.settle();
    expect(labels()).toEqual(["child layout 1", "parent layout 1", "child passive 1", "subscribe", "parent passive 1"]);
    expect(app.batches.flat().some(op => op.op === "create" || op.op === "remove")).toBe(false);
    expect(app.batches.flat().some(op => op.changes?.includes("Count 0"))).toBe(false);
    expect(app.batches.flat().some(op => op.changes?.includes("Data 2"))).toBe(true);
    expect(app.batches.flat().some(op => op.changes?.includes("Count 2"))).toBe(true);
    app.send("remove"); await app.settle();
    expect(labels()).toEqual(["parent layout cleanup 1", "child layout cleanup 1", "parent passive cleanup 1", "child passive cleanup 1", "unsubscribe"]);
  });
});

test("nested Activity keeps initially hidden effects disconnected and respects hidden ancestors", async () => {
  await project(async (_root, build) => {
    const app = runtime();
    app.evaluate(await build(`
import { Activity, memo, useEffect, useLayoutEffect, useState } from "react";
import { onNativeMessage } from "ink/native";
const log = label => __inkPost(JSON.stringify({type:"effect", label}));
const Child = memo(function Child() {
  useLayoutEffect(() => {log("child layout");return () => log("child layout cleanup");}, []);
  useEffect(() => {log("child passive");return () => log("child passive cleanup");}, []);
  return "Retained child";
});
function Parent({inner}) {
  useLayoutEffect(() => {log("parent layout");return () => log("parent layout cleanup");}, []);
  useEffect(() => {log("parent passive");return () => log("parent passive cleanup");}, []);
  return <Activity mode={inner ? "visible" : "hidden"}><Child /></Activity>;
}
export default function App() {
  const [outer,setOuter] = useState(false);
  const [inner,setInner] = useState(false);
  useEffect(() => onNativeMessage("contract", message => {
    if(message.command==="outerShow")setOuter(true);
    if(message.command==="outerHide")setOuter(false);
    if(message.command==="innerShow")setInner(true);
    if(message.command==="innerHide")setInner(false);
  }),[]);
  return <Activity mode={outer ? "visible" : "hidden"}><Parent inner={inner}/></Activity>;
}`));
    const labels = () => app.messages.splice(0).filter(message => message.type === "effect").map(message => message.label);
    await app.settle();
    expect(labels()).toEqual([]);
    app.send("innerShow"); await app.settle();
    expect(labels()).toEqual([]);
    app.send("outerShow"); await app.settle();
    expect(labels()).toEqual(["child layout", "parent layout", "child passive", "parent passive"]);
    app.send("outerHide"); await app.settle();
    expect(labels()).toEqual(["parent layout cleanup", "child layout cleanup", "parent passive cleanup", "child passive cleanup"]);
    app.send("innerHide"); await app.settle();
    expect(labels()).toEqual([]);
    app.send("outerShow"); await app.settle();
    expect(labels()).toEqual(["parent layout", "parent passive"]);
    app.send("innerShow"); await app.settle();
    expect(labels()).toEqual(["child layout", "child passive"]);
    expect(app.messages.filter(message => message.type === "error")).toEqual([]);
  });
});

test("Activity disconnects imperative handles and reconnects retained component state", async () => {
  await project(async (_root, build) => {
    const app = runtime();
    app.evaluate(await build(`
import { Activity, forwardRef, useEffect, useImperativeHandle, useRef, useState } from "react";
import { onNativeMessage } from "ink/native";
const Page = forwardRef(function Page(props, ref) {
  const [value] = useState(41);
  useImperativeHandle(ref, () => ({value}), []);
  return null;
});
export default function App() {
  const [visible,setVisible] = useState(true);
  const ref = useRef(null);
  useEffect(() => onNativeMessage("contract", message => {
    if(message.command==="hide")setVisible(false);
    if(message.command==="show")setVisible(true);
    if(message.command==="read")__inkPost(JSON.stringify({type:"handle",value:ref.current?.value ?? null}));
  }),[]);
  return <Activity mode={visible ? "visible" : "hidden"}><Page ref={ref}/></Activity>;
}`));
    await app.settle();
    app.send("read"); await app.settle();
    app.send("hide"); await app.settle();
    app.send("read"); await app.settle();
    app.send("show"); await app.settle();
    app.send("read"); await app.settle();
    expect(app.messages).toEqual([{type:"handle",value:41},{type:"handle",value:null},{type:"handle",value:41}]);
  });
});

test("cached host children retain context and route effect failures to their error boundary", async () => {
  await project(async (_root, build) => {
    const app = runtime();
    app.evaluate(await build(`
import React, { createContext, useContext, useEffect, useState } from "react";
import { Stack, Text } from "ink";
import { onNativeMessage } from "ink/native";
const Context = createContext(0);
class Boundary extends React.Component {
  state = { failed: false };
  static getDerivedStateFromError() { return { failed: true }; }
  render() { return this.state.failed ? <Text>Recovered effect</Text> : this.props.children; }
}
function Page() {
  const value = useContext(Context);
  useEffect(() => { if (value === 1) throw new Error("effect failed"); }, [value]);
  return <Text>Before effect</Text>;
}
const retained = <Stack><Page /></Stack>;
export default function App() {
  const [value,setValue] = useState(0);
  useEffect(() => onNativeMessage("contract", () => setValue(1)), []);
  return <Boundary><Context.Provider value={value}>{retained}</Context.Provider></Boundary>;
}
`));
    await app.settle();
    expect(app.batches.flat().some(op => op.props?.text === "Before effect")).toBe(true);
    app.send("fail"); await app.settle();
    expect(app.batches.flat().some(op => op.props?.text === "Recovered effect")).toBe(true);
    expect(app.messages).toEqual([]);
  });
});

test("Suspense does not start effects from a render that suspended", async () => {
  await project(async (_root, build) => {
    const app = runtime();
    app.evaluate(await build(`
import { Suspense, useEffect } from "react";
import { Text } from "ink";
import { onNativeMessage } from "ink/native";
let ready = false, resolve;
const pending = new Promise(done => { resolve = done; });
function Page() {
  useEffect(() => { __inkPost(JSON.stringify({type:"effect",label:"started"})); }, []);
  if (!ready) throw pending;
  return <Text>Ready content</Text>;
}
export default function App() {
  useEffect(() => onNativeMessage("contract", () => { ready = true; resolve(); }), []);
  return <Suspense fallback={<Text>Loading content</Text>}><Page /></Suspense>;
}
`));
    await app.settle();
    expect(app.messages).toEqual([]);
    expect(app.batches.flat().some(op => op.props?.text === "Loading content")).toBe(true);
    app.send("resolve"); await app.settle();
    expect(app.messages).toEqual([{type:"effect",label:"started"}]);
    expect(app.batches.flat().some(op => op.props?.text === "Ready content")).toBe(true);
  });
});

test("track previous requests restart while custom players can keep a no-argument method", async () => {
  await project(async (_root, build) => {
    const app = runtime();
    app.evaluate(await build(`
import { PlayingScreen } from "ink";
export default function App() {
  return <PlayingScreen title="Previous contract" artists={[]}
    playback={{state: {position: 120000, duration: 213000, playWhenReady: false},
      toggle() {}, seek() {}, previous() { __inkPost(JSON.stringify({args: [...arguments], position: this.state.position})); },
      next() { __inkPost(JSON.stringify({next: [...arguments]})); }}} />;
}`));
    await app.settle();
    const screen = app.batches.flat().find(op => op.type === "PlayingScreen")!;
    for (const name of ["onPreviousPress", "onNextPress"]) {
      app.evaluate(`__inkReceive(${JSON.stringify(JSON.stringify({ type: "event", id: screen.id, name, args: [] }))})`);
      await app.settle();
    }
    expect(app.messages).toEqual([{ args: [{ restart: true }], position: 120000 }, { next: [] }]);
  });
});

test("audio previous encodes only a boolean restart option and preserves the default", async () => {
  await project(async (root, build) => {
    await mkdir(resolve(root, "node_modules/@ink"));
    await symlink(resolve(repository, "packages/audio"), resolve(root, "node_modules/@ink/audio"));
    const app = runtime();
    app.evaluate("globalThis.__inkNextId = (() => { let id = 0; return () => ++id; })()");
    app.evaluate(await build(`
import { useEffect } from "react";
import { usePlayer } from "@ink/audio";
import { onNativeMessage } from "ink/native";
export default function App() {
  const player = usePlayer();
  useEffect(() => onNativeMessage("contract", message => {
    player.previous(...message.args).catch(error => __inkPost(JSON.stringify({error: error.name})));
  }), [player.previous]);
  return null;
}`));
    await app.settle();
    const activate = app.messages.find(message => message.operation === "activate")!;
    app.evaluate(`__inkResolveNativeResult(${activate.id}, "")`);
    app.evaluate(`__inkReceive(${JSON.stringify(JSON.stringify({ type: "controller", id: activate.controller, value: {
      ready: true, status: "paused", src: "", index: -1, queue: [], queueRevision: 1,
      positionMs: 0, durationMs: 0, speed: 1, shuffle: false, repeat: "off", silenceSavedMs: 0,
    } }))})`);
    await app.settle();
    for (const args of [[], [{ restart: true }], [{ restart: false }], [{ restart: "true" }]]) {
      app.send("previous", { args });
      await app.settle();
      const call = app.messages.at(-1)!;
      if (call.operation === "previous") app.evaluate(`__inkResolveNativeResult(${call.id}, "")`);
    }
    expect(app.messages.filter(message => message.operation === "previous").map(message => message.payload)).toEqual([
      {}, { restart: true }, { restart: false },
    ]);
    expect(app.messages.at(-1)).toEqual({ error: "TypeError" });
  });
});

test("15-second transport controls select their filled icons and seek in milliseconds", async () => {
  await project(async (_root, build) => {
    const app = runtime();
    app.evaluate(await build(`
import { PlayingScreen } from "ink";
export default function App() {
  return <PlayingScreen title="Seek contract" artists={[]}
    previous={{kind: "skip", seconds: 15}} next={{kind: "skip", seconds: 15}}
    playback={{state: {position: 42000, duration: 213000, playWhenReady: false},
      toggle() {}, seek() {}, previous(...args) { __inkPost(JSON.stringify({previous: args})); },
      seekBy(offset) { __inkPost(JSON.stringify({offset})); }}} />;
}`));
    await app.settle();
    const screen = app.batches.flat().find(op => op.type === "PlayingScreen")!;
    expect(screen.props).toMatchObject({
      previousIcon: "filled:replay_15", nextIcon: "filled:forward_15",
      previousDisabled: false, nextDisabled: false,
    });
    for (const name of ["onPreviousPress", "onNextPress"]) {
      app.evaluate(`__inkReceive(${JSON.stringify(JSON.stringify({ type: "event", id: screen.id, name, args: [] }))})`);
      await app.settle();
    }
    expect(app.messages.filter(message => "offset" in message)).toEqual([{ offset: -15000 }, { offset: 15000 }]);
    expect(app.messages.some(message => "previous" in message)).toBe(false);
  });
});

test("playing screen omits seeking without seek and passes live stream options", async () => {
  await project(async (_root, build) => {
    const app = runtime();
    app.evaluate(await build(`
import { PlayingScreen } from "ink";
export default function App() {
  return <PlayingScreen title="Live contract" artists={[]}
    progress={{startLabel: "14:00", endLabel: "15:00"}} previous={null} next={null}
    playback={{state: {position: 600000, duration: 3600000, playWhenReady: true}, toggle() {}}} />;
}`));
    await app.settle();
    const screen = app.batches.flat().find(op => op.type === "PlayingScreen")!;
    expect(screen.props).toMatchObject({ progress: ["14:00", "15:00"], previousDisabled: true, nextDisabled: true });
    for (const name of ["onSeek", "previousIcon", "nextIcon"]) expect(screen.props[name] ?? null).toBeNull();
  });
});

test("useBeforeBack waits for saving, survives rerenders and applies only to its visible page", async () => {
  await project(async (_root, build) => {
    const app = runtime();
    app.evaluate(await build(`
import { useEffect, useState } from "react";
import { Text, back, navigate, useBeforeBack } from "ink";
import { FileNavigator } from "ink/file-router";
import { onNativeMessage } from "ink/native";
let finish;
function Editor() {
  const [attempts, setAttempts] = useState(0);
  useBeforeBack(proceed => { setAttempts(value => value + 1); finish = proceed; });
  return <Text>{"Save attempts: " + attempts}</Text>;
}
const tree = { name: "", children: [], pages: [
  { name: "index", path: "/", component: () => <Text>Home</Text> },
  { name: "editor", path: "/editor", component: Editor },
  { name: "nested", path: "/nested", component: () => <Text>Nested</Text> },
] };
export default function App() {
  useEffect(() => onNativeMessage("contract", message => {
    if (message.command === "back") back();
    if (message.command === "nested") navigate("/nested");
    if (message.command === "saved") { finish(); finish(); }
  }), []);
  return <FileNavigator tree={tree} initialDestination="/editor" />;
}
`));
    await app.settle();
    app.batches.splice(0);
    app.send("back"); await app.settle();
    const pending = app.batches.splice(0).flat();
    expect(pending.some(op => op.changes?.includes("Save attempts: 1"))).toBe(true);
    expect(pending.some(op => op.op === "remove")).toBe(false);
    app.send("nested"); await app.settle();
    app.batches.splice(0);
    app.send("saved"); await app.settle();
    expect(app.batches.splice(0).flat().some(op => op.op === "remove")).toBe(false);
    app.send("back"); await app.settle();
    expect(app.batches.splice(0).flat().some(op => op.op === "remove")).toBe(true);
    app.send("back"); await app.settle();
    expect(app.batches.splice(0).flat().some(op => op.changes?.includes("Save attempts: 2"))).toBe(true);
    app.send("saved"); await app.settle();
    expect(app.batches.splice(0).flat().some(op => op.op === "remove")).toBe(true);
    app.send("back"); await app.settle();
    expect(app.batches.splice(0).flat().some(op => op.changes?.some(value => typeof value === "string" && value.startsWith("Save attempts:")))).toBe(false);
  });
});

test("useBeforeBack's proceed does not pop a page opened while saving", async () => {
  await project(async (_root, build) => {
    const app = runtime();
    app.evaluate(await build(`
import { useEffect } from "react";
import { Text, back, navigate, useBeforeBack } from "ink";
import { FileNavigator } from "ink/file-router";
import { onNativeMessage } from "ink/native";
function Editor() {
  useBeforeBack(proceed => { navigate("/nested"); proceed(); });
  return <Text>Editor</Text>;
}
const tree = { name: "", children: [], pages: [
  { name: "index", path: "/", component: () => <Text>Home</Text> },
  { name: "editor", path: "/editor", component: Editor },
  { name: "nested", path: "/nested", component: () => <Text>Nested</Text> },
] };
export default function App() {
  useEffect(() => onNativeMessage("contract", message => { if (message.command === "back") back(); }), []);
  return <FileNavigator tree={tree} initialDestination="/editor" />;
}
`));
    await app.settle();
    app.batches.splice(0);
    app.send("back"); await app.settle();
    const ops = app.batches.splice(0).flat();
    expect(ops.some(op => op.changes?.includes("Nested") || op.props?.text === "Nested")).toBe(true);
    expect(ops.some(op => op.op === "remove")).toBe(false);
  });
});

test("registering the selected startup tab commits it once and reuses its history entry", async () => {
  await project(async (_root, build) => {
    const app = runtime();
    app.evaluate(await build(`
import { useEffect, useLayoutEffect } from "react";
import { Tabs, Text, back, navigate } from "ink";
import { FileNavigator } from "ink/file-router";
import { onNativeMessage } from "ink/native";
function Layout() {
  return <Tabs><Tabs.Screen name="index" icon="outlined:home" /><Tabs.Screen name="search" icon="outlined:search" /></Tabs>;
}
function page(label) {
  return function Page() {
    useLayoutEffect(() => { __inkPost(JSON.stringify({ label })); });
    return <Text>{label}</Text>;
  };
}
const tree = { name: "app", pages: [],
  children: [{ name: "(tabs)", layout: Layout, children: [], pages: [
    { name: "index", path: "/", component: page("home") },
    { name: "search", path: "/search", component: page("search") },
  ] }] };
export default function App() {
  useEffect(() => onNativeMessage("contract", ({ command }) => command === "back" ? back() : navigate(command)), []);
  return <FileNavigator tree={tree} />;
}`));
    await app.settle();
    expect(app.messages.map(message => message.label)).toEqual(["home"]);
    for (const command of ["/search", "back"]) {
      app.send(command);
      await app.settle();
    }
    expect(app.messages.map(message => message.label)).toEqual(["home", "search"]);
  });
});

test("nested navigation reconnects only the revealed page with current data and its own params", async () => {
  await project(async (_root, build) => {
    const app = runtime();
    app.evaluate(await build(`
import { memo, useEffect, useLayoutEffect, useSyncExternalStore } from "react";
import { Slot, Text, back, navigate, useRouteParams } from "ink";
import { FileNavigator } from "ink/file-router";
import { onNativeMessage } from "ink/native";
const record = label => __inkPost(JSON.stringify({ label }));
let revision = 0;
const read = () => revision;
const listeners = new Set();
const subscribe = listener => { listeners.add(listener); return () => listeners.delete(listener); };
const Page = memo(function Page() {
  const { id = "home" } = useRouteParams();
  const revision = useSyncExternalStore(subscribe, read);
  useLayoutEffect(() => { record("show " + id); return () => record("hide " + id); }, [id]);
  return <Text>{id + " v" + revision}</Text>;
});
function Unvisited() { throw new Error("unvisited route rendered"); }
const tree = {
  name: "", pages: [{ name: "index", path: "/", component: Page }],
  children: [
    { name: "other", children: [], pages: [{ name: "item", path: "/[folder]/about", component: Unvisited }] },
    { name: "notes", layout: Slot, children: [], pages: [{ name: "note", path: "/notes/[id]", component: Page }] },
    { name: "edit", children: [], pages: [{ name: "edit", path: "/edit/[id]", component: Page }] },
  ],
};
export default function App() {
  useEffect(() => onNativeMessage("contract", ({command}) => {
    if (command !== "back") return navigate(command);
    revision++;
    for (const listener of listeners) listener();
    back();
  }), []);
  return <FileNavigator tree={tree} />;
}`));
    await app.settle();
    for (const path of ["/notes/about", "/notes/a%2Fb", "/edit/cover"]) {
      app.send(path);
      await app.settle();
    }
    for (const expected of ["a/b v1", "about v2", "home v3"]) {
      app.batches.splice(0);
      app.send("back");
      await app.settle();
      const restored = app.batches.flat();
      expect(restored.some(op => op.changes?.includes(expected))).toBe(true);
      expect(restored.some(op => op.op === "create")).toBe(false);
    }
    expect(app.messages.map(message => message.label)).toEqual([
      "show home", "hide home", "show about", "hide about", "show a/b",
      "hide a/b", "show cover", "hide cover", "show a/b", "hide a/b", "show about",
      "hide about", "show home",
    ]);
  });
});

test("notification navigation releases the push inbox before attaching its replacement", async () => {
  await project(async (root, build) => {
    await mkdir(resolve(root, "node_modules/@ink"));
    await symlink(resolve(repository, "packages/lightos"), resolve(root, "node_modules/@ink/lightos"));
    const app = runtime();
    app.evaluate("globalThis.__inkNextId = (() => { let id = 0; return () => ++id; })()");
    app.evaluate(await build(`
import { Text } from "ink";
import { FileNavigator } from "ink/file-router";
import { usePush } from "@ink/lightos/push";
function Inbox() {
  const push = usePush();
  return <Text>{push.ready ? "Ready" : "Connecting"}</Text>;
}
const tree = { name: "", children: [], pages: [
  { name: "index", path: "/", component: () => <Text>Home</Text> },
  { name: "inbox", path: "/inbox", component: Inbox },
] };
export default function App() { return <FileNavigator tree={tree} initialDestination="/inbox" />; }
`));
    await app.settle();
    const first = app.messages.find(message => message.operation === "activate")!;
    app.evaluate(`__inkResolveNativeResult(${first.id}, "")`);
    await app.settle();
    app.evaluate(`__inkReceive(${JSON.stringify(JSON.stringify({ type: "navigate", path: "/inbox" }))})`);
    await app.settle();
    const lifecycle = app.messages.filter(message => message.operation === "activate" || message.operation === "deactivate");
    expect(lifecycle.map(message => message.operation)).toEqual(["activate", "deactivate", "activate"]);
    expect(lifecycle[1].controller).toBe(first.controller);
    expect(lifecycle[2].controller).not.toBe(first.controller);
  });
});

test("shared file hooks refresh, report malformed files and cancel observation when hidden", async () => {
  await project(async (root, build) => {
    await mkdir(resolve(root, "node_modules/@ink"));
    await symlink(resolve(repository, "packages/lightos"), resolve(root, "node_modules/@ink/lightos"));
    const app = runtime();
    app.evaluate("globalThis.__inkNextId = (() => { let id = 0; return () => ++id; })()");
    app.evaluate(await build(`
import { Activity, useState } from "react";
import { Button, Text } from "ink";
import { useSharedFiles } from "@ink/lightos/tool-manager";
function Files() {
  const { files, loading, error } = useSharedFiles("tracks");
  return <Text>{loading ? "Loading" : error ? error.message : files.map(file => file.name).join(", ")}</Text>;
}
export default function App() {
  const [visible, setVisible] = useState(true);
  return <><Button onPress={() => setVisible(value => !value)}>Hide</Button><Activity mode={visible ? "visible" : "hidden"}><Files /></Activity></>;
}
`));
    const respond = async (operation: string, value: string) => {
      const message = app.messages.findLast(message => message.operation === operation)!;
      app.evaluate(`__inkResolveNativeResult(${message.id}, ${JSON.stringify(value)})`);
      await app.settle();
    };
    await app.settle();
    expect(app.messages.filter(message => message.operation === "observe").map(message => message.payload)).toEqual([{ revision: -1 }]);
    await respond("observe", "3");
    expect(app.messages.findLast(message => message.operation === "list")?.payload).toEqual({ path: "tracks" });
    await respond("list", JSON.stringify([{ name: "First.flac", path: "tracks/First.flac", uri: "content://music/tracks/First.flac", isFile: true, size: 42, lastModified: 1000 }]));
    expect(app.batches.flat().some(op => op.changes?.includes("First.flac"))).toBe(true);
    await respond("observe", "4");
    await respond("list", "[]");
    expect(app.batches.flat().some(op => op.changes?.includes(""))).toBe(true);
    const waiting = app.messages.findLast(message => message.operation === "observe")!;
    const button = app.batches.flat().find(op => op.type === "Button")!.id;
    const press = async () => {
      app.evaluate(`__inkReceive(${JSON.stringify(JSON.stringify({ type: "event", id: button, name: "onPress", args: [] }))})`);
      await app.settle();
    };
    await press();
    expect(app.messages).toContainEqual({ type: "cancel", id: waiting.id });
    await press();
    expect(app.messages.findLast(message => message.operation === "observe")?.payload).toEqual({ revision: -1 });
    await respond("observe", "5");
    await respond("list", '[{"name":42}]');
    expect(app.batches.flat().some(op => op.changes?.includes("Invalid shared file"))).toBe(true);
  });
});

test("a native screen keeps React state when a press has side effects", async () => {
  await project(async (_root, build) => {
    const app = runtime();
    app.evaluate(await build(`
"use native";
import { useState } from "react";
import { Screen, Button, Text } from "ink";
export default function App() {
  const [count, setCount] = useState(0);
  return <Screen><Text>{count}</Text>
    <Button onPress={() => setCount(n => n + 1)}>Add</Button>
    <Button onPress={() => { __inkPost(JSON.stringify({ count })); setCount(n => n - 1); }}>Record</Button>
  </Screen>;
}`));
    await app.settle();
    const buttons = app.batches.flat().filter(op => op.type === "Button");
    expect(buttons).toHaveLength(2);
    for (const { id } of buttons) {
      const event = JSON.stringify({ type: "event", id, name: "onPress", args: [] });
      app.evaluate(`__inkReceive(${JSON.stringify(event)})`);
      await app.settle();
    }
    expect(app.messages).toEqual([{ count: 1 }]);
  });
});

test("release subscribers skip unrelated snapshot fields without losing current values or whole-object reads", async () => {
  await project(async (_root, build) => {
    const app = runtime();
    app.evaluate(await build(`
import { Screen, Text, useSnapshot as readState } from "ink";
import { useEffect } from "react";
import { onNativeMessage } from "ink/native";
let snapshot = { status: "ready", data: { title: "Jazz", progress: 0 } };
const listeners = new Set();
const source = { getSnapshot: () => snapshot, subscribe(fn) {
  listeners.add(fn);
  return () => listeners.delete(fn);
}};
function Heading() {
  const state = readState(source);
  useEffect(() => { __inkPost(JSON.stringify({ type: "heading" })); });
  return <Text>{state.status === "ready" ? state.data.title : "Loading"}</Text>;
}
function Progress() {
  const state = readState(source);
  useEffect(() => { __inkPost(JSON.stringify({ type: "whole", state })); }, [state]);
  return <Text>{state.status === "ready" ? "Track " + state.data.progress : "Waiting"}</Text>;
}
export default function App() {
  useEffect(() => onNativeMessage("contract", message => {
    snapshot = message.value;
    if (message.command === "computed") {
      Object.defineProperty(snapshot.data, "title", { get() { return "Live " + this.progress; } });
    }
    for (const fn of listeners) fn();
  }), []);
  return <Screen><Heading /><Progress /></Screen>;
}`));
    await app.settle();
    const updates = (type: string) => app.messages.filter(message => message.type === type).length;
    expect(updates("heading")).toBe(1);
    for (let progress = 1; progress <= 5; progress++) {
      app.send("change", { value: { status: "ready", data: { title: "Jazz", progress } } });
      await app.settle();
    }
    expect(updates("whole")).toBe(6);
    expect(updates("heading")).toBe(1);
    app.send("change", { value: { status: "loading" } });
    await app.settle();
    app.send("change", { value: { status: "ready", data: { title: "Blues", progress: 6 } } });
    await app.settle();
    expect(updates("heading")).toBe(3);
    app.send("computed", { value: { status: "ready", data: { progress: 7 } } });
    await app.settle();
    app.send("computed", { value: { status: "ready", data: { progress: 8 } } });
    await app.settle();
    for (const text of ["Track 5", "Loading", "Blues", "Live 7", "Live 8"])
      expect(app.batches.flat().some(op => op.changes?.includes(text))).toBe(true);
  });
});
