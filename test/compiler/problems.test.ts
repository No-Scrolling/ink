import { beforeAll, expect, test } from "bun:test";
import { cp, mkdir, mkdtemp, readdir, rm, symlink } from "node:fs/promises";
import { dirname, resolve } from "node:path";
import { generateFileRoutes } from "../../crates/ink-compiler/src/file-routes.js";
import { build, buildCompiler, withApp } from "./helpers";

const repository = resolve(import.meta.dir, "../..");

beforeAll(buildCompiler, 600_000);

const warnings = async (root: string) => (await Bun.file(resolve(root, ".ink/bundle/ink-bundle-v1.json")).json()).warnings;
const page = (body: string, before = "") => `import { Text } from "ink";\n${before}\nexport default () => <Text>${body}</Text>;\n`;

test.concurrent("a release names the globals and modules that the app uses and Ink lacks, unless the app asks first", async () => {
  await withApp({
    "app/index.tsx": `import { Text } from "ink";
import fs from "fs";
const known = typeof navigator !== "undefined";
function agent() { return known ? navigator.userAgent : "none"; }
function late() { return document.title; }
export default function Page() {
  const press = () => { if (typeof WebAssembly === "undefined") return; WebAssembly.compile(new Uint8Array()); };
  return <Text onPress={press}>{agent()}{typeof document === "undefined" ? "" : late()}
    {typeof document === "undefined" ? document.title : ""}{fs.readFileSync("x", "utf8")}
    {(() => { try { return localStorage.length; } catch { return 0; } })()}{new URL("https://a.example").href}
    {eval("1")}{String(new Function("return 1"))}</Text>;
}
`,
  }, async root => {
    const { code, problems } = await build(root);
    expect(code).toBe(1);
    expect(problems.filter(problem => !problem.includes("(TS"))).toEqual([
      "app/index.tsx:2: Ink has no fs",
      "app/index.tsx:9: Ink has no document",
      "app/index.tsx:10: Ink has no localStorage; use @ink/store",
      'app/index.tsx:10: Ink has no URL without @ink/network; import "@ink/network" in the app',
      "app/index.tsx:11: Ink has no eval, because a release cannot compile code",
      "app/index.tsx:11: Ink has no new Function, because a release cannot compile code",
    ]);
  });
}, 60_000);

test.concurrent("a release warns of what packages use unguarded, and builds", async () => {
  const uses = (code: string) => ({ "package.json": '{"main":"index.js"}', "index.d.ts": "export const use: () => string;", "index.js": code });
  const packages = {
    bare: uses('exports.use = () =>\n  Buffer.from("x").toString();'),
    asks: uses('exports.use = () => typeof Buffer === "undefined" ? "" : Buffer.from("x").toString();'),
    tries: uses('exports.use = () => { try { return process.version + require("fs").readFileSync("x"); } catch { return ""; } };'),
    brings: uses('globalThis.setImmediate = run => setTimeout(run, 0);\nexports.use = () => String(setImmediate(() => {}));'),
    assigns: uses('const frames = { requestAnimationFrame: run => setTimeout(run, 0) };\nObject.assign(globalThis, frames, { WebAssembly: null });\nexports.use = () => String(requestAnimationFrame(() => {})) + WebAssembly;'),
    loads: uses('const threads = require("worker_threads");\nexports.use = () => String(threads);'),
  };
  const names = Object.keys(packages);
  await withApp({
    "app/index.tsx": page(names.map(name => `{${name}()}`).join(""), names.map(name => `import { use as ${name} } from "${name}";`).join(" ")),
    ...Object.fromEntries(Object.entries(packages).flatMap(([name, files]) => Object.entries(files).map(([file, text]) => [`node_modules/${name}/${file}`, text]))),
  }, async root => {
    expect(await build(root)).toEqual({ code: 0, problems: [""] });
    expect(await warnings(root)).toEqual([
      "node_modules/bare/index.js:2: Ink has no Buffer",
      "node_modules/loads/index.js:1: Ink has no worker_threads",
    ]);
  });
}, 60_000);

test.concurrent("a build names every import that it cannot find and each type error, with their lines", async () => {
  await withApp({
    "app/index.tsx": page("{picture}{store}{deep}", 'import picture from "./gone.png";\nimport { store } from "@ink/store";\nimport deep from "nowhere/deep";'),
    "app/other.tsx": 'import { Text } from "ink";\nimport "./other.css";\nconst size: number = "large";\nexport default () => <Text>{size}</Text>;\n',
    "app/other.css": "",
  }, async root => {
    const { code, problems } = await build(root);
    expect(code).toBe(1);
    expect(problems.toSorted()).toEqual([
      "app/index.tsx:2: Cannot find ./gone.png",
      "app/index.tsx:3: Cannot find @ink/store; run `ink add @ink/store` if @ink/store is not installed",
      "app/index.tsx:4: Cannot find nowhere/deep; run `bun add nowhere` if nowhere is not installed",
      "app/other.tsx:3: Type 'string' is not assignable to type 'number'. (TS2322)",
    ]);
    await Bun.write(resolve(root, "app/index.tsx"), page("x"));
    await Bun.write(resolve(root, "app/other.tsx"), 'import { Text } from "ink";\nimport "./other.css";\nexport default () => <Text>x</Text>;\n');
    expect((await build(root)).problems[0]).toStartWith("app/other.tsx:2: Ink has no style sheets, so ./other.css does nothing");
  });
}, 60_000);

test.concurrent("a mistake in the syntax has its line and no JSON", async () => {
  await withApp({ "app/index.tsx": 'import { Text } from "ink";\n\nexport default () => <Text>x</Tex>;\n' }, async root => {
    const { code, problems } = await build(root);
    expect(code).toBe(1);
    expect(problems[0]).toBe("app/index.tsx:3: Expected corresponding JSX closing tag for 'Text'.");
    expect(problems.join("\n")).not.toContain("{");
  });
}, 60_000);

// npm has the packages under other names, which are also those of their directories where Bun isolates packages.
test.concurrent("a release is the same with the packages from npm as with those of the SDK", async () => {
  const packages = ["ink", "network", "files", "barcode", "camera", "notifications"];
  const files = {
    "app/index.tsx": `import { Screen, Text } from "ink";
import "@ink/network";
import { Barcode } from "@ink/barcode";
import { notifications } from "@ink/notifications";
const load = () => fetch("https://a.example?" + new URLSearchParams({ q: "1" }));
export default () => <Screen><Text onPress={() => { void load(); void notifications.show({ id: "loaded", title: "Loaded", body: "" }); }}>Load</Text><Barcode format="qr" value="ink" size={200} /></Screen>;
`,
  };
  const releaseWith = async (install: (from: string, to: string, name: string) => Promise<void>, version: (name: string) => string, env = {}) => {
    let bundle: { capabilities: string[]; javascriptBytes: number };
    await withApp(files, async root => {
      await rm(resolve(root, "node_modules/ink"));
      await mkdir(resolve(root, "node_modules/@ink"));
      for (const name of packages) await install(resolve(repository, "packages", name), resolve(root, "node_modules", name === "ink" ? "ink" : `@ink/${name}`), name);
      await Bun.write(resolve(root, "package.json"), JSON.stringify({ dependencies: Object.fromEntries(packages.map(name => [name === "ink" ? "ink" : `@ink/${name}`, version(name)])) }));
      expect(await build(root, "native", env)).toEqual({ code: 0, problems: [""] });
      bundle = await Bun.file(resolve(root, ".ink/bundle/ink-bundle-v1.json")).json();
    });
    return bundle!;
  };
  const local = await releaseWith((from, to) => symlink(from, to), name => `file:../../packages/${name}`);
  const published = await releaseWith(async (from, link, name) => {
    const published = name === "ink" ? "ink-framework" : `ink-framework-${name}`, to = resolve(link, name === "ink" ? ".." : "../..", ".bun/node_modules", published);
    await cp(from, to, { recursive: true, filter: path => !path.endsWith("/node_modules") });
    // The other packages would find a second `ink` in theirs.
    if (name === "ink") await symlink(resolve(from, "node_modules"), resolve(to, "node_modules"));
    const manifest = await Bun.file(resolve(from, "package.json")).json();
    await Bun.write(resolve(to, "package.json"), JSON.stringify({ ...manifest, name: published }));
    await symlink(to, link);
  }, name => `npm:ink-framework${name === "ink" ? "" : `-${name}`}@0.0.0`, { INK_RELEASE_ROOT: repository });
  expect(local.capabilities).toContain("notifications");
  expect(published.capabilities).toEqual(local.capabilities);
  expect(published.javascriptBytes).toBe(local.javascriptBytes);
}, 120_000);

test.concurrent("a release built again has each change to what it was made from", async () => {
  await withApp({
    "app/index.tsx": page("{label}", 'import { label } from "label";'),
    "node_modules/label/package.json": '{"main":"index.js","types":"index.d.ts"}',
    "node_modules/label/index.d.ts": "export const label: string;",
    "node_modules/label/index.js": 'exports.label = "first label";',
    ".env": "INK_PUBLIC_NAME=first name",
  }, async root => {
    const program = () => Bun.file(resolve(root, ".ink/bundle/app.js")).text();
    expect(await build(root)).toMatchObject({ code: 0 });
    const first = await program();
    expect(first).toContain("first label");
    // A build for a browser writes the same file in another form.
    expect(await build(root, "compile")).toMatchObject({ code: 0 });
    expect(await program()).not.toBe(first);
    expect(await build(root)).toMatchObject({ code: 0 });
    expect(await program()).toBe(first);
    await Bun.write(resolve(root, "node_modules/label/index.js"), 'exports.label = "other label";');
    expect(await build(root)).toMatchObject({ code: 0 });
    expect(await program()).toContain("other label");
    await Bun.write(resolve(root, "app/index.tsx"), page("{process.env.INK_PUBLIC_NAME}", "declare const process: { env: Record<string, string> };"));
    expect(await build(root)).toMatchObject({ code: 0 });
    expect(await program()).toContain("first name");
    await Bun.write(resolve(root, ".env"), "INK_PUBLIC_NAME=other name");
    expect(await build(root)).toMatchObject({ code: 0 });
    expect(await program()).toContain("other name");
  });
}, 120_000);

// Bun reads modules in no fixed order, and a program that differs is compiled, linked and compressed again.
test.concurrent("an app with several entries is linked to the same program every time", async () => {
  const template = resolve(repository, "examples/light-template");
  const directory = await mkdtemp(resolve(repository, ".test-output/linked-"));
  try {
    const routes = resolve(directory, "routes.tsx"), entries = { app: resolve(directory, "entry.tsx"), worker: resolve(directory, "worker-entry.ts") };
    await generateFileRoutes(template, routes);
    await Bun.write(entries.app, `import { createElement } from "react";\nimport { render } from "ink/renderer";\nimport App from ${JSON.stringify(routes)};\nrender(createElement(App));\n`);
    await Bun.write(entries.worker, `import ${JSON.stringify(resolve(template, "workers.ts"))};\nimport { startWorker } from "@ink/background/worker";\nstartWorker();\n`);
    await symlink(resolve(template, "node_modules"), resolve(directory, "node_modules"));
    const programs = new Set<string>();
    for (let run = 0; run < 6; run++) {
      const output = resolve(directory, "program");
      const child = Bun.spawn([process.execPath, "--no-env-file", resolve(repository, "crates/ink-compiler/src/bundle-javascript.js"), template, JSON.stringify(entries), output, "program"], { cwd: template, stderr: "pipe" });
      expect([await child.exited, await new Response(child.stderr).text()]).toEqual([0, ""]);
      const files = (await readdir(output)).filter(name => name.endsWith(".js"));
      // The names of chunks can differ, and no program has them.
      programs.add((await Promise.all(files.map(name => Bun.file(resolve(output, name)).text()))).map(text => text.replace(/chunk-\w+/g, "chunk")).sort().join("\n"));
      await rm(output, { recursive: true });
    }
    expect(programs.size).toBe(1);
  } finally { await rm(directory, { recursive: true, force: true }); }
}, 120_000);
