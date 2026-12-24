import { beforeAll, expect, test } from "bun:test";
import { mkdir, mkdtemp, readFile, rm, symlink, writeFile } from "node:fs/promises";
import { availableParallelism } from "node:os";
import { dirname, resolve } from "node:path";
import { createContext, runInContext } from "node:vm";

const repository = resolve(import.meta.dir, "../..");
const plainPage = 'import { Screen, Text } from "ink";\nexport default function Page() { return <Screen><Text>Compiler contract</Text></Screen>; }\n';

const types = (options: object) => JSON.stringify({
  compilerOptions: { jsx: "react-jsx", module: "ESNext", moduleResolution: "bundler", noEmit: true, skipLibCheck: true, target: "ES2022", ...options },
  include: ["app/**/*.tsx"],
});

async function withProject(run: (root: string) => Promise<void>) {
  const output = resolve(repository, ".test-output");
  await mkdir(output, { recursive: true });
  const root = await mkdtemp(resolve(output, "compiler-contract-"));
  try {
    await mkdir(resolve(root, "app"));
    await mkdir(resolve(root, "node_modules/@ink"), { recursive: true });
    for (const [name, path] of [
      ["ink", resolve(repository, "packages/ink")],
      ["@ink/background", resolve(repository, "packages/background")],
      ["@ink/network", resolve(repository, "packages/network")],
      ["@ink/barcode", resolve(repository, "packages/barcode")],
      ["@ink/camera", resolve(repository, "packages/camera")],
      ["@ink/files", resolve(repository, "packages/files")],
      ["@ink/overlays", resolve(repository, "packages/overlays")],
      ["react", dirname(Bun.resolveSync("react/package.json", resolve(repository, "packages/ink")))],
    ] as const) await symlink(path, resolve(root, "node_modules", name));
    await writeFile(resolve(root, "package.json"), '{"name":"compiler-contract","private":true}\n');
    // Only the test of type errors is about types, and checking them would take most of a compile.
    await writeFile(resolve(root, "tsconfig.json"), types({ noCheck: true, noResolve: true, types: [] }));
    await writeFile(resolve(root, "ink.toml"), 'name = "Compiler contract"\npackage = "dev.ink.compilercontract"\n');
    await writeFile(resolve(root, "app/index.tsx"), plainPage);
    await run(root);
  } finally { await rm(root, { recursive: true, force: true }); }
}

beforeAll(() => {
  const { success, stderr } = Bun.spawnSync(["cargo", "build", "--profile", "ink-dev", "-p", "ink-compiler"], { cwd: repository, stderr: "pipe" });
  if (!success) throw new Error(stderr.toString());
}, 600_000);

// The tests run together, and each compile fills a processor.
const turns = Array.from({ length: availableParallelism() }, () => Promise.resolve());
let next = 0;

function compile(root: string, splitWeb = true, command: "compile" | "native" = "compile") {
  const turn = next++ % turns.length;
  const result = turns[turn].then(async () => {
    const child = Bun.spawn([resolve(repository, "target/ink-dev/ink-compiler"), command, resolve(root, "ink.toml")], {
      cwd: repository, stdout: "pipe", stderr: "pipe",
      env: { ...process.env, INK_SPLIT_WEB: splitWeb ? "1" : "0" },
    });
    const [exitCode, stdout, stderr] = await Promise.all([
      child.exited, new Response(child.stdout).text(), new Response(child.stderr).text(),
    ]);
    return { exitCode, output: stdout + stderr };
  });
  turns[turn] = result.then(() => {}, () => {});
  return result;
}

async function manifest(root: string) {
  return JSON.parse(await readFile(resolve(root, ".ink/android/assets/ink-capabilities-v1.json"), "utf8")) as { version: number; capabilities: string[]; without: string[]; drawnFormats: string[] | null; scannedFormats: string[] | null };
}

test.concurrent("explicit recording and detached-playback capabilities include their transitive requirements once", async () => {
  await withProject(async root => {
    await writeFile(resolve(root, "ink.toml"), 'name = "Compiler contract"\npackage = "dev.ink.compilercontract"\ncapabilities = ["audio-recording", "audio-detached", "audio-recording"]\n');
    expect(await compile(root)).toMatchObject({ exitCode: 0 });
    expect(await manifest(root)).toMatchObject({ version: 1, capabilities: [
      "audio", "audio-capture", "audio-detached", "audio-playback", "audio-recording", "external", "files", "microphone-permission", "network",
    ] });
  });
}, 60_000);

test.concurrent("surviving package code keeps its declared native requirement and discarded code does not", async () => {
  await withProject(async root => {
    const dependency = resolve(root, "node_modules/contract-native");
    await mkdir(dependency);
    await writeFile(resolve(dependency, "package.json"), '{"name":"contract-native","exports":"./index.ts","sideEffects":false}\n');
    await writeFile(resolve(dependency, "index.ts"), 'export function label() { return "Encrypted notes"; }\n');
    await writeFile(resolve(dependency, "ink-native.json"), '{"version":1,"modules":{"index.ts":["crypto"]}}\n');
    await writeFile(resolve(root, "app/index.tsx"), 'import { label } from "contract-native";\nimport { Screen, Text } from "ink";\nexport default function Page() { return <Screen><Text>{label()}</Text></Screen>; }\n');
    expect(await compile(root)).toMatchObject({ exitCode: 0 });
    expect(await manifest(root)).toMatchObject({ version: 1, capabilities: ["crypto", "external"] });
    await writeFile(resolve(root, "app/index.tsx"), 'import { label } from "contract-native";\n' + plainPage);
    expect(await compile(root)).toMatchObject({ exitCode: 0 });
    expect(await manifest(root)).toMatchObject({ version: 1, capabilities: ["external"] });
  });
}, 60_000);

// A release leaves all image code out without "image", so a picture would fail the whole screen.
test.concurrent("a message that may hold a picture asks for image support, and a plain page does not", async () => {
  await withProject(async root => {
    expect(await compile(root)).toMatchObject({ exitCode: 0 });
    expect((await manifest(root)).capabilities).not.toContain("image");
    await writeFile(resolve(root, "app/index.tsx"), `import { Message, Screen } from "ink";
export default function Page() { return <Screen><Message text="Photo" timestamp={0} image={{ src: "https://example.com/photo.jpg", width: 4, height: 3 }} /></Screen>; }
`);
    expect(await compile(root)).toMatchObject({ exitCode: 0 });
    expect((await manifest(root)).capabilities).toContain("image");
  });
}, 60_000);

test.concurrent("rows ask for image support only when one can have an image", async () => {
  await Promise.all(([
    ['<Row title="Settings" onPress={() => {}} />', false],
    ['<Row title="Artist" image="https://example.com/artist.jpg" />', true],
    ['<Entry title="Settings" />', false],
    ['<Entry title="Artist" cover="https://example.com/artist.jpg" />', true],
    ['cloneElement(<Row title="Artist" />, { image: "https://example.com/artist.jpg" })', true],
  ] as const).map(([row, needed]) => withProject(async root => {
    await writeFile(resolve(root, "app/index.tsx"), `import { cloneElement } from "react";
import { Row, Screen } from "ink";
export function Entry({ title, cover }: { title: string; cover?: string }) { return <Row title={title} image={cover} />; }
export default function Page() { return <Screen>{${row}}</Screen>; }
`);
    expect(await compile(root, true, "native")).toMatchObject({ exitCode: 0 });
    expect({ row, needed: (await manifest(root)).capabilities.includes("image") }).toEqual({ row, needed });
  })));
}, 60_000);

test.concurrent("pages ask to open links only when something can be one", async () => {
  await Promise.all(([
    ['<Button onPress={() => {}}>Next</Button>', false],
    ['<Line text="Read" />', false],
    ['<Button url="https://example.com">Read</Button>', true],
    ['<Line text="Read" link="https://example.com" />', true],
    ['<Text {...JSON.parse(\'{"url":"https://example.com"}\')}>Read</Text>', true],
    ['cloneElement(<Text>Read</Text>, { url: "https://example.com" })', true],
    ['createElement("Te" + "xt".slice(0), { url: "https://example.com" }, "Read")', true],
  ] as const).map(([content, needed]) => withProject(async root => {
    await writeFile(resolve(root, "app/index.tsx"), `import { cloneElement, createElement } from "react";
import { Button, Screen, Text } from "ink";
export function Line({ text, link }: { text: string; link?: string }) { return link ? <Text url={link}>{text}</Text> : <Text>{text}</Text>; }
export default function Page() { return <Screen>{${content}}</Screen>; }
`);
    expect(await compile(root, true, "native")).toMatchObject({ exitCode: 0 });
    expect({ content, needed: (await manifest(root)).capabilities.includes("external") }).toEqual({ content, needed });
  })));
}, 60_000);

test.concurrent("vibration is opt-in and does not require LightOS", async () => {
  await withProject(async root => {
    await symlink(resolve(repository, "packages/vibration"), resolve(root, "node_modules/@ink/vibration"));
    await writeFile(resolve(root, "app/index.tsx"), `import { vibrate } from "@ink/vibration";
import { Button, Screen } from "ink";
export default function Page() { return <Screen><Button onPress={() => vibrate(200)}>Vibrate</Button></Screen>; }
`);
    expect(await compile(root)).toMatchObject({ exitCode: 0 });
    expect(await manifest(root)).toMatchObject({ version: 1, capabilities: ["external", "vibration"] });
    await writeFile(resolve(root, "app/index.tsx"), plainPage);
    expect(await compile(root)).toMatchObject({ exitCode: 0 });
    expect(await manifest(root)).toMatchObject({ version: 1, capabilities: ["external"] });
  });
}, 60_000);

test.concurrent("contacts are opt-in", async () => {
  await withProject(async root => {
    await symlink(resolve(repository, "packages/contacts"), resolve(root, "node_modules/@ink/contacts"));
    await writeFile(resolve(root, "app/index.tsx"), `import { contacts } from "@ink/contacts";
import { Button, Screen } from "ink";
export default function Page() { return <Screen><Button onPress={() => contacts.list()}>Contacts</Button></Screen>; }
`);
    expect(await compile(root)).toMatchObject({ exitCode: 0 });
    expect(await manifest(root)).toMatchObject({ version: 1, capabilities: ["contacts", "external"] });
    await writeFile(resolve(root, "app/index.tsx"), plainPage);
    expect(await compile(root)).toMatchObject({ exitCode: 0 });
    expect(await manifest(root)).toMatchObject({ version: 1, capabilities: ["external"] });
  });
}, 60_000);

test.concurrent("media location is an explicit opt-in for media changes", async () => {
  await withProject(async root => {
    await writeFile(resolve(root, "ink.toml"), 'name = "Compiler contract"\npackage = "dev.ink.compilercontract"\ncapabilities = ["media-location"]\n');
    expect(await compile(root)).toMatchObject({ exitCode: 0 });
    expect(await manifest(root)).toMatchObject({ version: 1, capabilities: ["external", "files", "image", "media-images", "media-library", "media-library-manage", "media-location"] });
  });
}, 60_000);

test.concurrent.each([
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

test.concurrent("unknown configured capabilities fail before publishing an application", async () => {
  await withProject(async root => {
    await writeFile(resolve(root, "ink.toml"), 'name = "Compiler contract"\npackage = "dev.ink.compilercontract"\ncapabilities = ["invented-capability"]\n');
    const result = await compile(root);
    expect(result.exitCode).not.toBe(0);
    expect(result.output).toContain("invented-capability");
    expect(await Bun.file(resolve(root, ".ink/android/assets/app.js")).exists()).toBe(false);
  });
}, 60_000);

test.concurrent("a catalogue-absent capability produces an actionable configuration error rather than a compiler panic", async () => {
  await withProject(async root => {
    await writeFile(resolve(root, "ink.toml"), 'name = "Compiler contract"\npackage = "dev.ink.compilercontract"\ncapabilities = ["text-input-full"]\n');
    const result = await compile(root);
    expect(result.exitCode).not.toBe(0);
    expect(result.output).toContain("text-input-full");
    expect(result.output).not.toContain("panicked");
    expect(await Bun.file(resolve(root, ".ink/android/assets/app.js")).exists()).toBe(false);
  });
}, 60_000);

test.concurrent("an Ink package missing its native requirements declaration cannot silently omit capabilities", async () => {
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

test.concurrent("a TypeScript error rejects an otherwise bundleable application before publishing assets", async () => {
  await withProject(async root => {
    await writeFile(resolve(root, "tsconfig.json"), types({ strict: true }));
    await writeFile(resolve(root, "app/index.tsx"), 'const title: string = 123;\nimport { Screen, Text } from "ink";\nexport default function Page() { return <Screen><Text>{title}</Text></Screen>; }\n');
    const result = await compile(root);
    expect(result.exitCode).not.toBe(0);
    expect(result.output).toContain("TS2322");
    expect(await Bun.file(resolve(root, ".ink/android/assets/app.js")).exists()).toBe(false);
    expect(await Bun.file(resolve(root, ".ink/android/assets/ink-capabilities-v1.json")).exists()).toBe(false);
  });
}, 60_000);

test.concurrent("changing split-web mode removes the old optional asset while retaining the network capability", async () => {
  await withProject(async root => {
    await writeFile(resolve(root, "app/index.tsx"), 'import "@ink/network";\n' + plainPage);
    expect(await compile(root)).toMatchObject({ exitCode: 0 });
    const asset = resolve(root, ".ink/android/assets/ink-assets/ink-web.js");
    expect(await Bun.file(asset).exists()).toBe(true);
    // Reintroducing tr46's tables grows this runtime beyond 350 kB.
    expect(Bun.file(asset).size).toBeLessThan(160_000);
    expect(await manifest(root)).toMatchObject({ version: 1, capabilities: ["external", "network"] });
    expect(await compile(root, false)).toMatchObject({ exitCode: 0 });
    expect(await Bun.file(asset).exists()).toBe(false);
    expect(await manifest(root)).toMatchObject({ version: 1, capabilities: ["external", "network"] });
    await writeFile(resolve(root, "app/index.tsx"), plainPage);
    expect(await compile(root)).toMatchObject({ exitCode: 0 });
    expect(await manifest(root)).toMatchObject({ version: 1, capabilities: ["external"] });
  });
}, 60_000);

test.concurrent.each([
  'new WebSocket("wss://example.test/events")',
  'new globalThis.WebSocket("wss://example.test/events")',
  'new globalThis["WebSocket"]("wss://example.test/events")',
  '(() => { const globals = globalThis; return globals.WebSocket; })()',
])("WebSocket consumers retain their transport: %s", async expression => {
  await withProject(async root => {
    await writeFile(resolve(root, "app/index.tsx"), `import "@ink/network";\nconsole.log(${expression});\n${plainPage}`);
    expect(await compile(root)).toMatchObject({ exitCode: 0 });
    expect(await manifest(root)).toMatchObject({ version: 1, capabilities: ["external", "network", "web-sockets"] });
  });
}, 60_000);

test.concurrent("explicit WebSocket capabilities support dynamically supplied native code", async () => {
  await withProject(async root => {
    await writeFile(resolve(root, "ink.toml"), 'name = "Compiler contract"\npackage = "dev.ink.compilercontract"\ncapabilities = ["web-sockets"]\n');
    expect(await compile(root)).toMatchObject({ exitCode: 0 });
    expect(await manifest(root)).toMatchObject({ version: 1, capabilities: ["external", "network", "web-sockets"] });
  });
}, 60_000);

test.concurrent("connections in the background entry include the connection service, and foreground adds its service permissions", async () => {
  await withProject(async root => {
    await writeFile(resolve(root, "ink.toml"), 'name = "Compiler contract"\npackage = "dev.ink.compilercontract"\n[background]\nentry = "./app/workers.ts"\n');
    const definition = (extra: string) => `import { defineConnection } from "@ink/network/connections";
export const events = defineConnection({ id: "events", url: "wss://events.example.com", ${extra}async onMessage({ data }) { console.log(data); } });
`;
    await writeFile(resolve(root, "app/workers.ts"), definition(""));
    expect(await compile(root)).toMatchObject({ exitCode: 0 });
    expect(await manifest(root)).toMatchObject({ version: 1, capabilities: ["background", "connections", "external", "network", "web-sockets"] });
    await writeFile(resolve(root, "app/workers.ts"), definition('foreground: { title: "Events" }, '));
    expect(await compile(root)).toMatchObject({ exitCode: 0 });
    expect(await manifest(root)).toMatchObject({ version: 1, capabilities: [
      "background", "connections", "connections-foreground", "external", "network", "notification-permission", "web-sockets",
    ] });
    await writeFile(resolve(root, "app/workers.ts"), `export const events = connection({ id: "events", url: "wss://events.example.com", ["foreground"]: { title: "Events" }, onMessage() {} });
import { defineConnection as connection } from "@ink/network/connections";
`);
    expect(await compile(root)).toMatchObject({ exitCode: 0 });
    expect((await manifest(root)).capabilities).toContain("connections-foreground");
  });
}, 60_000);

test.concurrent("PlayingScreen accepts 15-second skips and bundles both derived filled icons", async () => {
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

test.concurrent("Tool Manager configuration publishes a cold-start manifest and removes it after opt-out", async () => {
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

test.concurrent.each([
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

test.concurrent("app exposes the name, package and version from ink.toml", async () => {
  await withProject(async root => {
    await writeFile(resolve(root, "ink.toml"), 'name = "Compiler contract"\npackage = "dev.ink.compilercontract"\nversion = "4.5.6"\n');
    await writeFile(resolve(root, "app/index.tsx"), 'import { app, Screen, Text } from "ink";\nexport default function Page() { return <Screen><Text>{`${app.name} ${app.package} v${app.version}`}</Text></Screen>; }\n');
    expect(await compile(root)).toMatchObject({ exitCode: 0 });
    const bundle = await readFile(resolve(root, ".ink/android/assets/app.js"), "utf8");
    for (const value of ["Compiler contract", "dev.ink.compilercontract", "4.5.6"]) expect(bundle).toContain(JSON.stringify(value));
  });
}, 60_000);

test.concurrent.each([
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

test.concurrent("an unknown overlay host is rejected", async () => {
  await withProject(async root => {
    await writeFile(resolve(root, "overlays.tsx"), "export {};\n");
    await writeFile(resolve(root, "ink.toml"),
      'name = "Compiler contract"\npackage = "dev.ink.compilercontract"\n[overlays]\nentry = "./overlays.tsx"\nhost = "keyguard"\n');
    const result = await compile(root);
    expect(result.exitCode).not.toBe(0);
    expect(result.output).toContain("unknown variant `keyguard`");
  });
}, 60_000);

const everyElement = `import { useState } from "react";
import { Avatar, Button, Canvas, CanvasPath, Confirmation, ConversationScreen, ErrorState, Field, Image, LinkPreview, Row, Screen, Tabs, Text, Toggle } from "ink";
export default function Page() {
  const [page, setPage] = useState(0);
  if (page === 1) return <ConversationScreen title="Chat" messages={[]} draft="" onDraftChange={() => {}} onSend={() => {}} />;
  if (page === 2) return <Confirmation title="Delete" confirmLabel="Delete" onConfirm={() => {}}>Sure?</Confirmation>;
  if (page === 3) return <Screen><ErrorState message="Failed" onRetry={() => {}} /></Screen>;
  if (page === 4) return <Tabs>{null}</Tabs>;
  return <Screen title="All" overlay={<Text>Over</Text>} overlayBars immersive scrollBar="auto" onTitlePress={() => {}} actionBar={[{ label: "Act", onPress: () => {} }]}>
    <Text scroll strikethrough align="justify" onDoubleTap={() => {}} onSwipe={() => {}}>Words</Text>
    <Button onPress={() => setPage(page + 1)}>Next</Button>
    <Field label="Name" onPress={() => {}}>Ink</Field>
    <Toggle label="On" value={false} onChange={() => {}} />
    <Row title="Row" />
    <Avatar src="https://example.com/b.jpg" />
    <Canvas width={4} height={4}><CanvasPath points={[[0, 0], [4, 4]]} /></Canvas>
    <LinkPreview url="https://example.com" />
    <Image src="https://example.com/a.jpg" width={4} height={3} zoomable horizontalGuides={[0.5]} />
  </Screen>;
}
`;

// A release is built without the elements it "cannot name", and fails to show them.
test.concurrent("a release leaves out an element or property only when its program cannot name it", async () => {
  await withProject(async root => {
    expect(await compile(root, true, "native")).toMatchObject({ exitCode: 0 });
    expect((await manifest(root)).without).toEqual(expect.arrayContaining([
      "action-bar", "avatar", "canvas-path", "field", "footer", "gestures", "justify", "link-preview", "marquee", "overlay-bars", "pinned-footer",
      "row", "strikethrough", "tabs", "title-action", "toggle",
      ".letterSpacing", ".maxLines", ".onLongPress", ".leftIcon",
    ]));
    await writeFile(resolve(root, "app/index.tsx"), everyElement);
    expect(await compile(root, true, "native")).toMatchObject({ exitCode: 0 });
    // Only other packages have these.
    const { without } = await manifest(root);
    expect(without.filter(name => !name.startsWith("."))).toEqual(["barcode", "capture", "media-picker", "pitch"]);
    expect(without).toEqual(expect.arrayContaining([".letterSpacing", ".cents"]));
    for (const used of [".strikethrough", ".scroll", ".onAction0", ".bottomActions", ".onSwipe", ".zoomable"]) expect(without).not.toContain(used);
  });
}, 90_000);

test.concurrent("a package that chooses its elements keeps those it can make, or all when a type comes from data", async () => {
  const imported = 'import { createElement } from "react";\nexport function Part({ Text, wide, type }) { return TYPE; }\n';
  const required = 'const react = require("react");\nexports.Part = function Part({ Text, wide, type }) { return react.TYPE; };\n';
  await Promise.all(([
    ['createElement(Text, null, "Read")', false, false],
    ['createElement(wide ? "Toggle" : "Text", null)', false, true],
    ['createElement(wide ? "Avatar" : "Text", null)', true, false],
    ["createElement(JSON.parse(type), null)", true, true],
  ] as const).flatMap(([element, image, toggle]) => [imported, required].map(module => withProject(async root => {
    const dependency = resolve(root, "node_modules/contract-kit");
    await mkdir(dependency);
    await writeFile(resolve(dependency, "package.json"), '{"name":"contract-kit","main":"./index.js","types":"./index.d.ts"}\n');
    await writeFile(resolve(dependency, "index.d.ts"), "export declare function Part(props: Record<string, unknown>): null;\n");
    await writeFile(resolve(root, "app/index.tsx"), `import { Screen, Text } from "ink";
import { Part } from "contract-kit";
export default function Page() { return <Screen><Part Text={Text} wide={Date.now() > 1} type={'"Text"'} /></Screen>; }
`);
    const source = module.replace("TYPE", element);
    await writeFile(resolve(dependency, "index.js"), source);
    expect(await compile(root, true, "native")).toMatchObject({ exitCode: 0 });
    const { capabilities, without } = await manifest(root);
    expect({ source, image: capabilities.includes("image"), toggle: !without.includes("toggle") }).toEqual({ source, image, toggle });
  }))));
}, 90_000);

test.concurrent("a release keeps every property when an element can have one whose name is not written", async () => {
  const page = (view: string, before = "") => `import { cloneElement, createElement, memo } from "react";
import { Screen, Text } from "ink";
const data = JSON.parse('{"maxLines":1}');
${before}
export default function Page() { return <Screen>${view}</Screen>; }
`;
  await Promise.all(([
    [page("<Text size={18}>Written</Text>"), false],
    [page("<Part size={18} />", "const Part = memo(function Part({ colour, ...rest }: { colour?: string; size: number }) { return <Text {...rest}>{colour}</Text>; });"), false],
    [page("<Text {...data}>Read</Text>"), true],
    [page("<Part {...data} />", "function Part(props: object) { return <Text {...props}>Read</Text>; }"), true],
    [page('<Text {...{ ["max" + data.name]: 1 }}>Made</Text>'), true],
    [page("<Text {...props}>Set</Text>", "const props: Record<string, number> = { size: 18 }; for (const name in data) props[name] = data[name];"), true],
    [page("<Text {...props}>Set</Text>", "const props = { size: 18 }; Object.assign(props, data);"), true],
    [page("{cloneElement(<Text>Read</Text>, data)}"), true],
    [page("{make(Text, data)}", "const make = createElement;"), true],
    [page("{part(data)}", "function part(props: object) { return <Text {...props}>Read</Text>; }"), true],
  ] as const).map(([source, every]) => withProject(async root => {
    await writeFile(resolve(root, "app/index.tsx"), source);
    const result = await compile(root, true, "native");
    expect({ source, output: result.exitCode ? result.output : "" }).toEqual({ source, output: "" });
    const { without } = await manifest(root);
    // Nothing else in these pages has it.
    expect({ source, every: !without.includes(".letterSpacing") }).toEqual({ source, every });
  })));
}, 90_000);

test.concurrent("only an app that takes photos asks for image support to scan codes", async () => {
  await Promise.all(([['useCodeScanner } from "@ink/barcode/scan', false], ['useCamera } from "@ink/camera', true]] as const).map(([hook, needed]) => withProject(async root => {
    const name = hook.split(" ")[0];
    await writeFile(resolve(root, "app/index.tsx"), `import { Screen } from "ink";
import { CameraPreview, ${hook}";
export default function Page() { const controller = ${name}(); return <Screen><CameraPreview controller={controller} /></Screen>; }
`);
    expect(await compile(root, true, "native")).toMatchObject({ exitCode: 0 });
    expect({ name, needed: (await manifest(root)).capabilities.includes("image") }).toEqual({ name, needed });
  })));
}, 60_000);

// Android leaves out the readers and writers of the formats which are not listed, so a missed one cannot be used.
test.concurrent("an app keeps only the barcode formats it and its packages draw and scan by name, or all when a format comes from data", async () => {
  const every = ["aztec", "codabar", "code-128", "code-39", "code-93", "data-matrix", "ean-13", "ean-8", "itf", "pdf417", "qr", "upc-a", "upc-e"];
  const page = (imports: string, body: string, element: string) => `${imports}
import { Screen } from "ink";
export default function Page() { ${body} return <Screen>${element}</Screen>; }
`;
  const barcode = 'import { Barcode } from "@ink/barcode";';
  const scan = 'import { CameraPreview, useCodeScanner } from "@ink/barcode/scan";';
  const preview = "<CameraPreview controller={scanner} />";
  await Promise.all([
    [page(barcode, "", '<Barcode format="qr" value="a" size={200} />'), ["qr"], []],
    [page(barcode, 'const pass = JSON.parse(String(Date.now())) as { format: "qr" };', '<Barcode format={pass.format} value="a" size={200} />'), every, []],
    [page(barcode, 'const props = { value: "a", size: 200, format: "qr" as const };', "<Barcode {...props} />"), every, []],
    [page(scan, 'const scanner = useCodeScanner({ formats: ["ean-13", "upc-a"] });', preview), [], ["ean-13", "upc-a"]],
    [page(scan, "const scanner = useCodeScanner();", preview), [], every],
    // A wallet draws the codes of its passes, and scans only one kind itself.
    [page(barcode + scan, 'const pass = JSON.parse(String(Date.now())) as { format: "qr" }; const scanner = useCodeScanner({ formats: ["qr"] });',
      `<Barcode format={pass.format} value="a" size={200} />${preview}`), every, ["qr"]],
    [page('import { Pass } from "contract-pass";', "", "<Pass />"), ["code-128"], []],
  ].map(([source, drawn, scanned]) => withProject(async root => {
    const dependency = resolve(root, "node_modules/contract-pass");
    await mkdir(dependency);
    await writeFile(resolve(dependency, "package.json"), '{"name":"contract-pass","exports":"./index.tsx"}\n');
    await writeFile(resolve(dependency, "index.tsx"), 'import { Barcode } from "@ink/barcode";\nexport function Pass() { return <Barcode format="code-128" value="a" size={200} />; }\n');
    await writeFile(resolve(root, "app/index.tsx"), source as string);
    expect(await compile(root)).toMatchObject({ exitCode: 0 });
    const { drawnFormats, scannedFormats } = await manifest(root);
    expect({ source, drawn: drawnFormats?.sort(), scanned: scannedFormats?.sort() }).toEqual({ source, drawn, scanned });
  })));
}, 240_000);

// React Compiler has turned these into `undefined`, which only shows as wrong numbers on the screen.
test.concurrent("BigInt literals keep their values in components and what they call", async () => {
  await withProject(async root => {
    await writeFile(resolve(root, "app/index.tsx"), `import { useEffect, useState } from "react";
import { Screen, Text } from "ink";
const step = 0xffn;
export default function Page() {
  const [total, setTotal] = useState<unknown>(-1n);
  useEffect(() => setTotal(2n ** 65n + step), []);
  return <Screen><Text>{\`\${String(total)} \${typeof 1_0n}\`}</Text></Screen>;
}
`);
    expect(await compile(root, true, "native")).toMatchObject({ exitCode: 0 });
    const operations: unknown[] = [];
    const context = createContext({ queueMicrotask, setTimeout, clearTimeout, console, performance, __inkNextId: () => 1, __inkPost() {}, __inkCommit: (batch: unknown[]) => operations.push(...batch) });
    runInContext(await readFile(resolve(root, ".ink/android/assets/app.js"), "utf8"), context);
    await new Promise(done => setTimeout(done, 100));
    expect(JSON.stringify(operations)).toContain("-1 bigint");
    expect(JSON.stringify(operations)).toContain("36893488147419103487 bigint");
  });
}, 60_000);

const page = (code: string) => `import { Screen, Text } from "ink";\n${code}\nexport default function Page() { return <Screen><Text>{shown()}</Text></Screen>; }\n`;
const intl = async (root: string) => (await manifest(root)).capabilities.filter(name => name.startsWith("intl"));

test.concurrent.each([
  ["nothing about a locale", "const shown = () => new Date(0).toISOString() + (1.5).toFixed(2);", []],
  ["only whether there is an Intl", "const shown = () => typeof Intl;", ["intl"]],
  ["a time", "const shown = () => new Date(0).toLocaleTimeString();", ["intl", "intl-dates"]],
  ["a number", "const shown = () => (1.5).toLocaleString();", ["intl", "intl-numbers"]],
  ["a list, which could hold either", "const shown = () => [new Date(0), 1.5].toLocaleString();", ["intl", "intl-dates", "intl-numbers"]],
  ["date formats", "const shown = () => new Intl.DateTimeFormat('en-GB').format(0);", ["intl", "intl-dates"]],
  ["plurals", "const shown = () => new globalThis.Intl.PluralRules('en').select(1);", ["intl", "intl-numbers"]],
  ["canonical locales", "const { getCanonicalLocales } = Intl; const shown = () => getCanonicalLocales('EN').join();", ["intl"]],
  ["a method whose name is joined as it runs", "const shown = () => (new Date(0) as any)[`toLocale${Date.now() ? 'Date' : 'Time'}String`]();", ["intl", "intl-dates", "intl-numbers"]],
  ["a constructor that is looked up", "const all = Intl as any; const shown = () => ['NumberFormat'].map(name => new all[name]('en').format(1)).join();", ["intl", "intl-numbers"]],
] as const)("a release which uses %s carries only the locale parts for it", async (_, code, expected) => {
  await withProject(async root => {
    await writeFile(resolve(root, "app/index.tsx"), page(code));
    expect(await compile(root, true, "native")).toMatchObject({ exitCode: 0 });
    expect(await intl(root)).toEqual([...expected]);
  });
}, 60_000);

test.concurrent("a worker's use of a locale counts for the release it is in", async () => {
  await withProject(async root => {
    await writeFile(resolve(root, "ink.toml"), 'name = "Compiler contract"\npackage = "dev.ink.compilercontract"\n[background]\nentry = "./worker.ts"\n');
    await writeFile(resolve(root, "worker.ts"), `import { defineTask } from "@ink/background";
export const tick = defineTask({
  id: "tick", decode: () => null,
  async run() { console.log(new Intl.RelativeTimeFormat("en").format(1, "day")); return { status: "success" }; },
});
`);
    expect(await compile(root, true, "native")).toMatchObject({ exitCode: 0 });
    expect(await intl(root)).toEqual(["intl", "intl-numbers"]);
  });
}, 60_000);
