// A release leaves out what its program cannot reach, and an app of one page reaches the least. Each page
// of the template is bundled as the only page of an app, once with everything left in and once as a release
// is, and both must send the phone the same operations and calls, at the start and as each handler is used.
import { expect, test } from "bun:test";
import { mkdir, mkdtemp, readdir, rm, symlink } from "node:fs/promises";
import { availableParallelism } from "node:os";
import { dirname, resolve } from "node:path";
import { createContext, runInContext } from "node:vm";

const repository = resolve(import.meta.dir, "../..");
const template = resolve(repository, "examples/light-template");

async function bundle(entry: string, profile: "release" | "native") {
  const output = resolve(dirname(entry), `${profile}.js`);
  const child = Bun.spawn([process.execPath, resolve(repository, "crates/ink-compiler/src/bundle-javascript.js"), template, entry, output, profile],
    { env: { ...process.env, INK_SPLIT_WEB: "0" }, stdout: "ignore", stderr: "pipe" });
  const [code, stderr] = await Promise.all([child.exited, new Response(child.stderr).text()]);
  if (code) throw new Error(stderr);
  return Bun.file(output).text();
}

type Props = Record<string, unknown>;
type Template = { id: number; props: Props; children: Template[] };
type Operation = { op: string; id: number; type?: string; props?: Props };
type Event = { id: number; name: string; args: unknown[] };

/** The events which the phone can send for an element: each of its handlers, used once. */
function events({ id, type, props = {} }: Operation): Event[] {
  if (type === "NativeList") {
    const [first]: { key: string }[] = Array.isArray(props.items) ? props.items : [];
    const row = ({ id: target, props, children }: Template): Event[] => [
      ...Object.keys(props).filter(name => /^on[A-Z]/.test(name)).map(name => ({ id, name: "onRowEvent", args: [first.key, target, name, 0] })),
      ...children.flatMap(row),
    ];
    return first ? row(props.template as Template) : [];
  }
  const args: Record<string, unknown[]> = {
    onChange: type === "TextInput" ? ["Some words", 1] : [true], onSubmit: ["Some words"], onSwipe: ["next"], onWindow: [0, 8, props.revision],
    onSeek: [1000], onRangeSeek: [1000], onRangeSnapshot: [1000], onRangeCommit: [1000], onLinkPress: ["https://example.com/"],
  };
  return Object.keys(props).filter(name => /^on[A-Z]/.test(name) && props[name] === true).map(name => ({ id, name, args: args[name] ?? [] }));
}

/** Runs an app with a clock of its own, a phone which refuses every call, and its handlers used in turn. */
async function record(source: string) {
  const log: string[] = [];
  const waiting: Event[] = [];
  const timers = new Map<number, { due: number; run: () => void; every?: number }>();
  let clock = 1_760_000_000_000, next = 0;
  const calls: number[] = [];
  const context = createContext({
    queueMicrotask, performance: { now: () => clock }, console: { log() {}, warn() {}, error() {} },
    TextEncoder, TextDecoder,
    setTimeout: (run: () => void, delay = 0) => { timers.set(++next, { due: clock + delay, run }); return next; },
    setInterval: (run: () => void, every: number) => { timers.set(++next, { due: clock + every, run, every }); return next; },
    clearTimeout: (id: number) => { timers.delete(id); },
    clearInterval: (id: number) => { timers.delete(id); },
    __inkNextId: () => ++next,
    __inkUrl: (_operation: number, input: string, against?: string) => URL.canParse(input, against) ? new URL(input, against).href : null,
    __inkCommit: (operations: Operation[]) => {
      log.push(JSON.stringify(operations));
      for (const operation of operations) if (operation.op === "create") waiting.push(...events(operation));
    },
    __inkPost: (message: { type: string; id: number; message?: string }) => {
      // An error is followed by a stack of names.
      log.push(message.type === "error" ? message.message!.split("\n")[0] : JSON.stringify(message));
      if (message.type === "call") calls.push(message.id);
    },
  });
  runInContext(`globalThis.__inkPostBytes = __inkPost;
    Date.now = () => performance.now();
    let seed = 1;
    Math.random = () => (seed = seed * 48271 % 2147483647) / 2147483647;`, context);
  const settle = async () => {
    for (let turn = 0; turn < 20; turn++) {
      await new Promise(done => setTimeout(done, 0));
      for (const id of calls.splice(0)) runInContext(`__inkResolveNativeResult(${id}, undefined, "unavailable", "Unavailable", false)`, context);
      clock += 50;
      for (const [id, timer] of [...timers]) {
        if (timer.due > clock || !timers.has(id)) continue;
        if (timer.every) timer.due += timer.every;
        else timers.delete(id);
        timer.run();
      }
    }
  };
  runInContext(await Bun.file(resolve(repository, "crates/ink-runtime/src/events.js")).text(), context);
  runInContext(source, context);
  await settle();
  // Handlers can open screens with handlers of their own, without end.
  for (let used = 0; used < 40 && waiting.length; used++) {
    const event = JSON.stringify({ type: "event", ...waiting.shift() });
    log.push(event);
    // Links to the pages which are not in this app throw.
    try { runInContext(`__inkReceive(${event})`, context); } catch (error) { log.push((error as Error).message); }
    await settle();
  }
  return log;
}

test("each page of the template behaves the same alone in a release as with nothing left out", async () => {
  await mkdir(resolve(repository, ".test-output"), { recursive: true });
  const directory = await mkdtemp(resolve(repository, ".test-output/template-pages-"));
  const app = resolve(template, "app"), files = await readdir(app, { recursive: true });
  const pages = files.filter(path => path.endsWith(".tsx") && !path.endsWith("_layout.tsx")).sort();
  const different: string[] = [];
  try {
    await symlink(resolve(template, "node_modules"), resolve(directory, "node_modules"));
    const queue = pages.entries();
    await Promise.all(Array.from({ length: availableParallelism() }, async () => {
      for (const [index, page] of queue) {
        // A page of tabs needs the pages of the others.
        const layout = `${dirname(page)}/_layout.tsx`, entry = resolve(directory, `${index}/entry.tsx`);
        await Bun.write(entry, `import { createElement } from "react";
import { render } from "ink/renderer";
import { FileNavigator } from "ink/file-router";
import component from ${JSON.stringify(resolve(app, page))};
${files.includes(layout) && !page.startsWith("(tabs)") ? `import layout from ${JSON.stringify(resolve(app, layout))};` : "const layout = undefined;"}
render(createElement(FileNavigator, { tree: { name: "app", layout, pages: [{ name: "index", path: "/", component }], children: [] } }));`);
        const [whole, release] = await Promise.all([bundle(entry, "release").then(record), bundle(entry, "native").then(record)]);
        const line = [...whole, ""].findIndex((line, index) => line !== release[index]), before = whole[line] ?? "", after = release[line] ?? "";
        if (before === after) continue;
        let from = 0;
        while (before[from] === after[from]) from++;
        different.push(`${page}: ${before.slice(Math.max(0, from - 60), from + 60)} became ${after.slice(Math.max(0, from - 60), from + 60)}`);
      }
    }));
  } finally { await rm(directory, { recursive: true, force: true }); }
  expect(pages.length).toBeGreaterThan(50);
  expect(different.sort()).toEqual([]);
}, 300_000);
