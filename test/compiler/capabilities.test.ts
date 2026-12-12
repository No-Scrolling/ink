import { expect, test } from "bun:test";
import { mkdir, mkdtemp, readFile, rm, symlink, writeFile } from "node:fs/promises";
import { dirname, resolve } from "node:path";
import { runInNewContext } from "node:vm";
import ts from "typescript";
import { compileNativeActions } from "../../crates/ink-compiler/src/native-actions.js";

const repository = resolve(import.meta.dir, "../..");
const plainPage = 'import { Screen, Text } from "ink";\nexport default function Page() { return <Screen><Text>Compiler contract</Text></Screen>; }\n';

async function withProject(run: (root: string) => Promise<void>) {
  const output = resolve(repository, ".test-output");
  await mkdir(output, { recursive: true });
  const root = await mkdtemp(resolve(output, "compiler-contract-"));
  try {
    await mkdir(resolve(root, "app"));
    await mkdir(resolve(root, "node_modules/@ink"), { recursive: true });
    for (const [name, path] of [
      ["ink", resolve(repository, "packages/ink")],
      ["@ink/network", resolve(repository, "packages/network")],
      ["@ink/overlays", resolve(repository, "packages/overlays")],
      ["react", dirname(Bun.resolveSync("react/package.json", resolve(repository, "packages/ink")))],
    ] as const) await symlink(path, resolve(root, "node_modules", name));
    await writeFile(resolve(root, "package.json"), '{"name":"compiler-contract","private":true}\n');
    await writeFile(resolve(root, "tsconfig.json"), JSON.stringify({
      compilerOptions: { jsx: "react-jsx", module: "ESNext", moduleResolution: "bundler", noEmit: true, skipLibCheck: true, strict: true, target: "ES2022" },
      include: ["app/**/*.tsx"],
    }));
    await writeFile(resolve(root, "ink.toml"), 'name = "Compiler contract"\npackage = "dev.ink.compilercontract"\n');
    await writeFile(resolve(root, "app/index.tsx"), plainPage);
    await run(root);
  } finally { await rm(root, { recursive: true, force: true }); }
}

async function compile(root: string, splitWeb = true) {
  const child = Bun.spawn(["cargo", "run", "--profile", "ink-dev", "-p", "ink-compiler", "--", "compile", resolve(root, "ink.toml")], {
    cwd: repository, stdout: "pipe", stderr: "pipe",
    env: { ...process.env, INK_SPLIT_WEB: splitWeb ? "1" : "0" },
  });
  const [exitCode, stdout, stderr] = await Promise.all([
    child.exited, new Response(child.stdout).text(), new Response(child.stderr).text(),
  ]);
  return { exitCode, output: stdout + stderr };
}

async function manifest(root: string) {
  return JSON.parse(await readFile(resolve(root, ".ink/android/assets/ink-capabilities-v1.json"), "utf8")) as { version: number; capabilities: string[] };
}

test("explicit recording and detached-playback capabilities include their transitive requirements once", async () => {
  await withProject(async root => {
    await writeFile(resolve(root, "ink.toml"), 'name = "Compiler contract"\npackage = "dev.ink.compilercontract"\ncapabilities = ["audio-recording", "audio-detached", "audio-recording"]\n');
    expect(await compile(root)).toMatchObject({ exitCode: 0 });
    expect(await manifest(root)).toEqual({ version: 1, capabilities: [
      "audio", "audio-capture", "audio-detached", "audio-playback", "audio-recording", "external", "files", "microphone-permission", "network",
    ] });
  });
}, 60_000);

test("surviving package code keeps its declared native requirement and discarded code does not", async () => {
  await withProject(async root => {
    const dependency = resolve(root, "node_modules/contract-native");
    await mkdir(dependency);
    await writeFile(resolve(dependency, "package.json"), '{"name":"contract-native","exports":"./index.ts","sideEffects":false}\n');
    await writeFile(resolve(dependency, "index.ts"), 'export function label() { return "Encrypted notes"; }\n');
    await writeFile(resolve(dependency, "ink-native.json"), '{"version":1,"modules":{"index.ts":["crypto"]}}\n');
    await writeFile(resolve(root, "app/index.tsx"), 'import { label } from "contract-native";\nimport { Screen, Text } from "ink";\nexport default function Page() { return <Screen><Text>{label()}</Text></Screen>; }\n');
    expect(await compile(root)).toMatchObject({ exitCode: 0 });
    expect(await manifest(root)).toEqual({ version: 1, capabilities: ["crypto", "external"] });
    await writeFile(resolve(root, "app/index.tsx"), 'import { label } from "contract-native";\n' + plainPage);
    expect(await compile(root)).toMatchObject({ exitCode: 0 });
    expect(await manifest(root)).toEqual({ version: 1, capabilities: ["external"] });
  });
}, 60_000);

test("a collection query keeps the native engine without any list UI", async () => {
  await withProject(async root => {
    await writeFile(resolve(root, "app/index.tsx"), `import { Button, createCollection, Screen } from "ink";
const data = createCollection([{ id: "one" }], { key: "id" });
export default function Page() {
  return <Screen><Button onPress={() => void data.then(table => table.query())}>Query</Button></Screen>;
}
`);
    expect(await compile(root)).toMatchObject({ exitCode: 0 });
    expect((await manifest(root)).capabilities).toContain("collections");
  });
}, 60_000);

test("vibration is opt-in and does not require LightOS", async () => {
  await withProject(async root => {
    await symlink(resolve(repository, "packages/vibration"), resolve(root, "node_modules/@ink/vibration"));
    await writeFile(resolve(root, "app/index.tsx"), `import { vibrate } from "@ink/vibration";
import { Button, Screen } from "ink";
export default function Page() { return <Screen><Button onPress={() => vibrate(200)}>Vibrate</Button></Screen>; }
`);
    expect(await compile(root)).toMatchObject({ exitCode: 0 });
    expect(await manifest(root)).toEqual({ version: 1, capabilities: ["external", "vibration"] });
    await writeFile(resolve(root, "app/index.tsx"), plainPage);
    expect(await compile(root)).toMatchObject({ exitCode: 0 });
    expect(await manifest(root)).toEqual({ version: 1, capabilities: ["external"] });
  });
}, 60_000);

test("contacts are opt-in", async () => {
  await withProject(async root => {
    await symlink(resolve(repository, "packages/contacts"), resolve(root, "node_modules/@ink/contacts"));
    await writeFile(resolve(root, "app/index.tsx"), `import { contacts } from "@ink/contacts";
import { Button, Screen } from "ink";
export default function Page() { return <Screen><Button onPress={() => contacts.list()}>Contacts</Button></Screen>; }
`);
    expect(await compile(root)).toMatchObject({ exitCode: 0 });
    expect(await manifest(root)).toEqual({ version: 1, capabilities: ["contacts", "external"] });
    await writeFile(resolve(root, "app/index.tsx"), plainPage);
    expect(await compile(root)).toMatchObject({ exitCode: 0 });
    expect(await manifest(root)).toEqual({ version: 1, capabilities: ["external"] });
  });
}, 60_000);

test("media location is an explicit opt-in for media changes", async () => {
  await withProject(async root => {
    await writeFile(resolve(root, "ink.toml"), 'name = "Compiler contract"\npackage = "dev.ink.compilercontract"\ncapabilities = ["media-location"]\n');
    expect(await compile(root)).toMatchObject({ exitCode: 0 });
    expect(await manifest(root)).toEqual({ version: 1, capabilities: ["external", "files", "image", "media-library", "media-library-manage", "media-location"] });
  });
}, 60_000);

test.each([
  { declaration: { version: 2, modules: { "index.ts": ["crypto"] } }, message: "Unsupported native requirements declaration" },
  { declaration: { version: 1, modules: { "index.ts": [123] } }, message: "Unsupported native requirements declaration" },
  { declaration: { version: 1, modules: { "index.ts": ["invented-capability"] } }, message: "invented-capability" },
])("rejects invalid package native declarations: $declaration", async ({ declaration, message }) => {
  await withProject(async root => {
    const dependency = resolve(root, "node_modules/contract-native");
    await mkdir(dependency);
    await writeFile(resolve(dependency, "package.json"), '{"name":"contract-native","exports":"./index.ts"}\n');
    await writeFile(resolve(dependency, "index.ts"), 'console.log("Native dependency loaded");\n');
    await writeFile(resolve(dependency, "ink-native.json"), JSON.stringify(declaration));
    await writeFile(resolve(root, "app/index.tsx"), 'import "contract-native";\n' + plainPage);
    const result = await compile(root);
    expect(result.exitCode).not.toBe(0);
    expect(result.output).toContain(message);
    expect(await Bun.file(resolve(root, ".ink/android/assets/app.js")).exists()).toBe(false);
  });
}, 60_000);

test("unknown configured capabilities fail before publishing an application", async () => {
  await withProject(async root => {
    await writeFile(resolve(root, "ink.toml"), 'name = "Compiler contract"\npackage = "dev.ink.compilercontract"\ncapabilities = ["invented-capability"]\n');
    const result = await compile(root);
    expect(result.exitCode).not.toBe(0);
    expect(result.output).toContain("invented-capability");
    expect(await Bun.file(resolve(root, ".ink/android/assets/app.js")).exists()).toBe(false);
  });
}, 60_000);

test("a catalogue-absent capability produces an actionable configuration error rather than a compiler panic", async () => {
  await withProject(async root => {
    await writeFile(resolve(root, "ink.toml"), 'name = "Compiler contract"\npackage = "dev.ink.compilercontract"\ncapabilities = ["text-input-full"]\n');
    const result = await compile(root);
    expect(result.exitCode).not.toBe(0);
    expect(result.output).toContain("text-input-full");
    expect(result.output).not.toContain("panicked");
    expect(await Bun.file(resolve(root, ".ink/android/assets/app.js")).exists()).toBe(false);
  });
}, 60_000);

test("an Ink package missing its native requirements declaration cannot silently omit capabilities", async () => {
  await withProject(async root => {
    const dependency = resolve(root, "node_modules/@ink/contract-native");
    await mkdir(dependency);
    await writeFile(resolve(dependency, "package.json"), '{"name":"@ink/contract-native","exports":"./index.ts"}\n');
    await writeFile(resolve(dependency, "index.ts"), 'console.log("Native dependency loaded");\n');
    await writeFile(resolve(root, "app/index.tsx"), 'import "@ink/contract-native";\n' + plainPage);
    const result = await compile(root);
    expect(result.exitCode).not.toBe(0);
    expect(result.output).toContain("Package @ink/contract-native is missing ink-native.json");
    expect(await Bun.file(resolve(root, ".ink/android/assets/app.js")).exists()).toBe(false);
  });
}, 60_000);

test("a TypeScript error rejects an otherwise bundleable application before publishing assets", async () => {
  await withProject(async root => {
    await writeFile(resolve(root, "app/index.tsx"), 'const title: string = 123;\nimport { Screen, Text } from "ink";\nexport default function Page() { return <Screen><Text>{title}</Text></Screen>; }\n');
    const result = await compile(root);
    expect(result.exitCode).not.toBe(0);
    expect(result.output).toContain("TS2322");
    expect(await Bun.file(resolve(root, ".ink/android/assets/app.js")).exists()).toBe(false);
    expect(await Bun.file(resolve(root, ".ink/android/assets/ink-capabilities-v1.json")).exists()).toBe(false);
  });
}, 60_000);

test("changing split-web mode removes the old optional asset while retaining the network capability", async () => {
  await withProject(async root => {
    await writeFile(resolve(root, "app/index.tsx"), 'import "@ink/network";\n' + plainPage);
    expect(await compile(root)).toMatchObject({ exitCode: 0 });
    const asset = resolve(root, ".ink/android/assets/ink-assets/ink-web.js");
    expect(await Bun.file(asset).exists()).toBe(true);
    // Reintroducing tr46's tables grows this runtime beyond 350 kB.
    expect(Bun.file(asset).size).toBeLessThan(160_000);
    expect(await manifest(root)).toEqual({ version: 1, capabilities: ["external", "network"] });
    expect(await compile(root, false)).toMatchObject({ exitCode: 0 });
    expect(await Bun.file(asset).exists()).toBe(false);
    expect(await manifest(root)).toEqual({ version: 1, capabilities: ["external", "network"] });
    await writeFile(resolve(root, "app/index.tsx"), plainPage);
    expect(await compile(root)).toMatchObject({ exitCode: 0 });
    expect(await manifest(root)).toEqual({ version: 1, capabilities: ["external"] });
  });
}, 60_000);

test.each([
  'new WebSocket("wss://example.test/events")',
  'new globalThis.WebSocket("wss://example.test/events")',
  'new globalThis["WebSocket"]("wss://example.test/events")',
  '(() => { const globals = globalThis; return globals.WebSocket; })()',
])("WebSocket consumers retain their transport: %s", async expression => {
  await withProject(async root => {
    await writeFile(resolve(root, "app/index.tsx"), `import "@ink/network";\nconsole.log(${expression});\n${plainPage}`);
    expect(await compile(root)).toMatchObject({ exitCode: 0 });
    expect(await manifest(root)).toEqual({ version: 1, capabilities: ["external", "network", "web-sockets"] });
  });
}, 60_000);

test("explicit WebSocket capabilities support dynamically supplied native code", async () => {
  await withProject(async root => {
    await writeFile(resolve(root, "ink.toml"), 'name = "Compiler contract"\npackage = "dev.ink.compilercontract"\ncapabilities = ["web-sockets"]\n');
    expect(await compile(root)).toMatchObject({ exitCode: 0 });
    expect(await manifest(root)).toEqual({ version: 1, capabilities: ["external", "network", "web-sockets"] });
  });
}, 60_000);

test("PlayingScreen accepts 15-second skips and bundles both derived filled icons", async () => {
  await withProject(async root => {
    await writeFile(resolve(root, "app/index.tsx"), `
import { PlayingScreen, type TransportControl } from "ink";
const skip: TransportControl = { kind: "skip", seconds: 15 };
export default function Page() {
  return <PlayingScreen title="Seek contract" artists={[]} previous={skip} next={skip}
    playback={{ state: { position: 42000, duration: 213000, playWhenReady: false },
      toggle() {}, seek() {}, seekBy() {} }} />;
}`);
    const result = await compile(root);
    expect(result).toMatchObject({ exitCode: 0 });
    const assets = await readFile(resolve(root, ".ink/android/assets/ink-icons-v1.bin"));
    expect(assets.includes(Buffer.from("forward_15"))).toBe(true);
    expect(assets.includes(Buffer.from("replay_15"))).toBe(true);
  });
}, 60_000);

test("Tool Manager configuration publishes a cold-start manifest and removes it after opt-out", async () => {
  await withProject(async root => {
    const base = 'name = "Compiler contract"\npackage = "dev.ink.compilercontract"\n';
    await writeFile(resolve(root, "ink.toml"), base + `
[tool_manager]
title = "Music"
[[tool_manager.folders]]
label = "Tracks"
path = "tracks"
read_only = true
show_hidden_files = true
[[tool_manager.folders]]
label = "Playlists"
path = "playlists"
`);
    const result = await compile(root);
    expect(result, result.output).toMatchObject({ exitCode: 0 });
    expect((await manifest(root)).capabilities).toEqual(["background", "external", "light-sdk", "light-sdk-tool-manager", "network"]);
    const path = resolve(root, ".ink/android/assets/ink-tool-manager.json");
    expect(JSON.parse(await readFile(path, "utf8"))).toEqual({
      title: "Music",
      folders: [
        { label: "Tracks", path: "tracks", header_text: null, read_only: true, show_hidden_files: true },
        { label: "Playlists", path: "playlists", header_text: null, read_only: false, show_hidden_files: false },
      ],
    });
    await writeFile(resolve(root, "ink.toml"), base);
    expect(await compile(root)).toMatchObject({ exitCode: 0 });
    expect(await Bun.file(path).exists()).toBe(false);
    expect((await manifest(root)).capabilities).toEqual(["external"]);
  });
}, 60_000);

test.each([
  { extra: 'on_change = "app.import"', path: "imports", message: "unknown field" },
  { extra: "", path: "../private", message: "single relative segments without traversal" },
  { extra: "", path: "/private", message: "single relative segments without traversal" },
])("rejects invalid Tool Manager configuration: $message $path", async ({ extra, path, message }) => {
  await withProject(async root => {
    await writeFile(resolve(root, "ink.toml"), `name = "Compiler contract"
package = "dev.ink.compilercontract"
[tool_manager]
title = "Files"
${extra}
[[tool_manager.folders]]
label = "Imports"
path = "${path}"
`);
    const result = await compile(root);
    expect(result.exitCode).not.toBe(0);
    expect(result.output).toContain(message);
  });
}, 60_000);

test("app exposes the name, package and version from ink.toml", async () => {
  await withProject(async root => {
    await writeFile(resolve(root, "ink.toml"), 'name = "Compiler contract"\npackage = "dev.ink.compilercontract"\nversion = "4.5.6"\n');
    await writeFile(resolve(root, "app/index.tsx"), 'import { app, Screen, Text } from "ink";\nexport default function Page() { return <Screen><Text>{`${app.name} ${app.package} v${app.version}`}</Text></Screen>; }\n');
    expect(await compile(root)).toMatchObject({ exitCode: 0 });
    const bundle = await readFile(resolve(root, ".ink/android/assets/app.js"), "utf8");
    for (const value of ["Compiler contract", "dev.ink.compilercontract", "4.5.6"]) expect(bundle).toContain(JSON.stringify(value));
  });
}, 60_000);

test.each([
  ["", ["overlays", "overlays-application"]],
  ['host = "application"\n', ["overlays", "overlays-application"]],
  ['host = "accessibility"\n', ["overlays", "overlays-accessibility-service"]],
])("overlay host %j selects only its own window permissions and services", async (host, capabilities) => {
  await withProject(async root => {
    await writeFile(resolve(root, "overlays.tsx"),
      'import { defineOverlay } from "@ink/overlays";\nexport const empty = defineOverlay({ id: "contract.empty", component: () => null });\n');
    await writeFile(resolve(root, "ink.toml"),
      `name = "Compiler contract"\npackage = "dev.ink.compilercontract"\n[overlays]\nentry = "./overlays.tsx"\n${host}`);
    expect(await compile(root)).toMatchObject({ exitCode: 0 });
    expect((await manifest(root)).capabilities.filter(name => name.startsWith("overlays"))).toEqual(capabilities);
  });
}, 60_000);

test("an unknown overlay host is rejected", async () => {
  await withProject(async root => {
    await writeFile(resolve(root, "overlays.tsx"), "export {};\n");
    await writeFile(resolve(root, "ink.toml"),
      'name = "Compiler contract"\npackage = "dev.ink.compilercontract"\n[overlays]\nentry = "./overlays.tsx"\nhost = "keyguard"\n');
    const result = await compile(root);
    expect(result.exitCode).not.toBe(0);
    expect(result.output).toContain("unknown variant `keyguard`");
  });
}, 60_000);

test("a closed native screen keeps the router when another route is present", async () => {
  await withProject(async root => {
    const source = '"use native";\n' + plainPage;
    await writeFile(resolve(root, "app/index.tsx"), source);
    const output = resolve(root, ".ink/android/assets/app.js");
    const single = await compile(root);
    expect(single.exitCode, single.output).toBe(0);
    const screen = await readFile(output, "utf8");
    expect(screen).toContain("Compiler contract");
    expect(screen.length).toBeLessThan(2048);
    await writeFile(resolve(root, "app/other.tsx"), plainPage.replace("Compiler contract", "Other route"));
    const multiple = await compile(root);
    expect(multiple.exitCode, multiple.output).toBe(0);
    expect(await readFile(output, "utf8")).toContain("Other route");
  });
}, 120_000);

async function analyse(root: string, ...options: string[]) {
  const child = Bun.spawn([
    "cargo", "run", "--quiet", "--profile", "ink-dev", "-p", "ink-cli", "--",
    "-C", root, "analyse", "--json", "--samples", "3", ...options,
  ], { cwd: repository, stdout: "pipe", stderr: "pipe" });
  const [code, stdout, stderr] = await Promise.all([
    child.exited, new Response(child.stdout).text(), new Response(child.stderr).text(),
  ]);
  if (!stdout) throw new Error(stderr);
  return { code, report: JSON.parse(stdout) };
}

test("an ordinary counter skips QuickJS only when all its state and actions stay local", async () => {
  await withProject(async root => {
    await writeFile(resolve(root, "package.json"), JSON.stringify({
      name: "counter-contract", dependencies: { ink: "file:" + resolve(repository, "packages/ink") },
    }));
    const page = resolve(root, "app/index.tsx");
    const counter = (step: string) => `import { useState } from "react";
import { Button, Screen, Text } from "ink";
export default function Counter() {
  const [count, setCount] = useState(0);
  return <Screen><Text>{count}</Text>
    <Button onPress={() => setCount(value => value + ${step})}>Next</Button>
  </Screen>;
}`;
    await writeFile(page, counter("1"));
    expect((await analyse(root, "--require-native")).code).toBe(0);
    await writeFile(page, counter("1").replace("{ useState }", "{ useState, useEffect }")
      .replace("return <Screen>", `useEffect(() => {
        const timer = setInterval(() => setCount(value => value + 1), 1000);
        return () => clearInterval(timer);
      }, []);
      return <Screen>`));
    // The timer still needs a runtime to start and cancel its effect.
    expect((await analyse(root)).report.runtime).toBe("quickjs");
    await writeFile(page, counter("Date.now()"));
    expect((await analyse(root)).report.runtime).toBe("quickjs");
    await writeFile(page, counter("1"));
    await writeFile(resolve(root, "app/other.tsx"), plainPage);
    expect((await analyse(root)).report.runtime).toBe("quickjs");
  });
}, 120_000);

async function compiledProps(root: string) {
  const result = await compile(root);
  expect(result.exitCode, result.output).toBe(0);
  const bundle = await readFile(resolve(root, ".ink/android/assets/app.js"), "utf8");
  const props: Record<string, unknown>[] = [];
  runInNewContext(bundle, {
    __inkCommit(batch: { props?: Record<string, unknown> }[]) {
      for (const op of batch) if (op.props) props.push(op.props);
    },
  });
  return props;
}

const namedCounter = `import { useState } from "react";
import { Button, Screen, Text } from "ink";
export default function Counter() {
  const [count, setCount] = useState(12);
  const amount = 3;
  const decrease = () => { setCount(n => { return n - amount; }); };
  return <Screen centered><Text>{count}</Text><Button onPress={decrease}>Less</Button></Screen>;
}`;

test("a named handler keeps the signed step and its label's state binding", async () => {
  await withProject(async root => {
    await writeFile(resolve(root, "app/index.tsx"), namedCounter);
    const props = await compiledProps(root);
    const action = props.find(p => p.inkAction)?.inkAction as { id: number };
    expect(action).toMatchObject({ initial: 12, step: -3 });
    expect(props.find(p => p.inkLive)?.inkLive).toMatchObject({ value: { source: { id: action.id, initial: 12 } } });
  });
}, 60_000);

test.each([
  ["setCount(n", "console.log(count); setCount(n"],
  ["return n - amount;", "n - amount;"],
  ["return n - amount;", "console.log(n); return n - amount;"],
  ["n => { return n - amount;", "amount => { return amount - amount;"],
  ["const amount", "let amount"],
])("preserves React when a named callback uses %s as %s", (original, replacement) => {
  const source = namedCounter.replace(original, replacement);
  expect(compileNativeActions(ts, "index.tsx", source, {
    nativeSteps: true, closedScreen: () => { throw new Error("unsafe native callback"); },
  })).toBe(source);
});

const toggle = `import { useState } from "react";
import { Button, Screen, Text } from "ink";
export default function Page() {
  const [liked, setLiked] = useState(false);
  const [muted, setMuted] = useState(true);
  return <Screen>
    <Button onPress={() => setLiked(!liked)}>{liked ? "Unlike" : "Like"}</Button>
    <Text onPress={() => setMuted(value => !value)}>{muted ? "Muted" : "Playing"}</Text>
  </Screen>;
}`;

test("ordinary toggle labels skip QuickJS only when every handler is local", async () => {
  await withProject(async root => {
    await writeFile(resolve(root, "package.json"), JSON.stringify({
      name: "toggle-contract", dependencies: { ink: "file:" + resolve(repository, "packages/ink") },
    }));
    const page = resolve(root, "app/index.tsx");
    await writeFile(page, toggle);
    expect((await analyse(root, "--require-native")).code).toBe(0);
    await writeFile(page, toggle.replace("setLiked(!liked)", "{ console.log(liked); setLiked(!liked); }"));
    expect((await analyse(root)).report.runtime).toBe("quickjs");
  });
}, 120_000);

test.each([
  ["() => setLiked(!liked)", "liked => setLiked(!liked)"],
  ["setLiked(!liked)", "setLiked(!muted)"],
  ["value => !value", "liked => !muted"],
  ["value => !value", "value => value + 1"],
  ["value => !value", "value => { console.log(value); return !value; }"],
  ['liked ? "Unlike"', 'liked ? String(Date.now())'],
  ['{liked ? "Unlike" : "Like"}', '{String(liked)}'],
  ["<Button onPress", "<Button selected={liked} onPress"],
  ["setLiked(!liked)", "setLiked(Date.now() > 0)"],
  ["useState(false)", "useState(() => false)"],
])("preserves the React page when a toggle changes from %s to %s", (original, replacement) => {
  const source = toggle.replace(original, replacement);
  let captured = false;
  expect(compileNativeActions(ts, "index.tsx", source, {
    nativeSteps: true, closedScreen: () => { captured = true; },
  })).toBe(source);
  expect(captured).toBe(false);
});

const countdown = `import { useState } from "react";
import { Button, Screen, Text } from "ink";
export default function Timer() {
  const [elapsed, setElapsed] = useState(0);
  const left = Math.max(0, 61 - elapsed);
  const minutes = Math.floor(left / 60);
  const seconds = String(left % 60).padStart(2, "0");
  const label = \`Left \${minutes}:\${seconds}\`;
  const progress = elapsed > 61 ? 61 : elapsed;
  return <Screen><Text>{label}</Text><Text>{\`Done \${progress}\`}</Text>
    <Button onPress={() => setElapsed(n => n + 1)}>Tick</Button></Screen>;
}`;

test("a countdown binds the clock and capped progress to the same native button", async () => {
  await withProject(async root => {
    await writeFile(resolve(root, "app/index.tsx"), countdown);
    const props = await compiledProps(root);
    const action = props.find(p => p.inkAction)?.inkAction as { id: number };
    expect(action).toMatchObject({ initial: 0, step: 1 });
    const elapsed = { source: { id: action.id, initial: 0 } };
    expect(props.filter(p => p.inkLive).map(p => p.inkLive)).toEqual([
      { format: "clock", prefix: "Left ", suffix: "", value: {
        binary: ["max", { constant: 0 }, { binary: ["subtract", { constant: 61 }, elapsed] }],
      } },
      { format: "number", prefix: "", suffix: "", value: { binary: ["min", elapsed, { constant: 61 }] } },
    ]);
  });
}, 60_000);

test.each([
  ["left % 60", "elapsed % 60"],
  ['padStart(2, "0")', 'padStart(2, " ")'],
  ["61 : elapsed", "60 : elapsed"],
  ["61 : elapsed", '"Done" : "Running"'],
  ["Math.max(0,", "Math.max(Date.now(),"],
  ["const left", "const Math = [1, 2]; const left"],
  ["const left", "const String = [1, 2]; const left"],
  ["n => n + 1", "elapsed + 1"],
  ["n => n + 1", "n => n + progress"],
  ["return <Screen>", "console.log(label); return <Screen>"],
  ["{label}", "{minutes}"],
  ["const left = Math.max(0, 61 - elapsed);", `const square = elapsed * elapsed;
    const fourth = square * square;
    const eighth = fourth * fourth;
    const left = Math.max(0, eighth * eighth - eighth * eighth);`],
])("keeps the countdown in React when replacing %s with %s", (original, replacement) => {
  const source = countdown.replace(original, replacement);
  let captured = false;
  expect(compileNativeActions(ts, "index.tsx", source, {
    nativeSteps: true, closedScreen: () => { captured = true; },
  })).toBe(source);
  expect(captured).toBe(false);
});

test("a literal list needs no JavaScript unless its rows need actions or window callbacks", async () => {
  await withProject(async root => {
    await writeFile(resolve(root, "package.json"), JSON.stringify({
      name: "list-contract", dependencies: { ink: "file:" + resolve(repository, "packages/ink") },
    }));
    const page = resolve(root, "app/index.tsx");
    const albums = Array.from({ length: 100 }, (_, index) => ({ id: String(index), title: "Album " + index }));
    const source = `import { List, Row, Screen, Text } from "ink";
const albums = ${JSON.stringify(albums)};
export default function Page() {
  return <Screen><List items={albums} keyExtractor={album => album.id}
    renderItem={album => <Row title={album.title} />} /></Screen>;
}`;
    await writeFile(page, source);
    const compiled = await analyse(root, "--require-native");
    expect(compiled.code).toBe(0);
    expect(compiled.report.max_text_runs).toBeGreaterThan(1);
    for (const row of [
      "<Row title={album.title} onPress={() => console.log(album.id)} />",
      "<Text>{album.title} &amp; more</Text>",
    ]) {
      await writeFile(page, source.replace("<Row title={album.title} />", row));
      const fallback = await analyse(root, "--require-native");
      expect(fallback.report.runtime).toBe("quickjs");
    }
  });
}, 180_000);

test("analyse enforces startup budgets without changing an existing Android build", async () => {
  await withProject(async root => {
    await writeFile(resolve(root, "package.json"), JSON.stringify({
      name: "analysis-contract", dependencies: { ink: "file:" + resolve(repository, "packages/ink") },
    }));
    const assets = resolve(root, ".ink/android/assets");
    await mkdir(assets, { recursive: true });
    await writeFile(resolve(assets, "app.js"), "existing build");
    await writeFile(resolve(root, "app/index.tsx"), plainPage.replace("Compiler contract", "{Date.now()}"));
    const failed = await analyse(root, "--max-bytes", "1", "--max-p95-ms", "0", "--require-native");
    expect(failed.code).toBe(1);
    expect(failed.report.runtime).toBe("quickjs");
    expect(failed.report.failures).toHaveLength(3);
    await writeFile(resolve(root, "app/index.tsx"), plainPage);
    const passed = await analyse(root, "--max-bytes", "2048", "--require-native");
    expect(passed.code).toBe(0);
    expect(passed.report.runtime).toBe("native");
    expect(passed.report.host_startup.samples_ns).toHaveLength(3);
    expect(passed.report.max_text_runs).toBe(1);
    expect(passed.report.failures).toEqual([]);
    expect(await readFile(resolve(assets, "app.js"), "utf8")).toBe("existing build");
  });
}, 180_000);
