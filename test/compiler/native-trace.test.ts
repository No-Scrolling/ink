import { afterAll, beforeAll, expect, test } from "bun:test";
import { mkdir, mkdtemp, readdir, rm, symlink, writeFile } from "node:fs/promises";
import { homedir } from "node:os";
import { resolve } from "node:path";
import { programCompiler } from "../native/program";

// Programs are built for Android as a release is, and run here by `native-android.c`. `ink trace` then reads
// what they printed. `test/android/app.ts` does the same with an installed release.

const repository = resolve(import.meta.dir, "../..");
const ndks = resolve(process.env.ANDROID_HOME ?? resolve(homedir(), "Library/Android/sdk"), "ndk");
const [ndk] = await readdir(ndks).then(versions => versions.sort().reverse(), () => []);
const tools = resolve(ndks, ndk ?? "", "toolchains/llvm/prebuilt/darwin-x86_64/bin");
const android = test.skipIf(!ndk || process.platform !== "darwin" || process.arch !== "arm64");

const files = {
  "load.ts": `
export class LoadError extends Error {
  constructor(message: string) {
    super(message);
    this.name = this.constructor.name;
  }
}
export function readSettings(path: string): string {
  if (path) throw new LoadError("no settings at " + path); // reads
  return path;
}`,
  // The same names as in the other file, so the bundler has to number them.
  "save.ts": `
export class LoadError extends TypeError {}
export const readSettings = (path: string) => { throw new LoadError(path); };`,
  "app.ts": `
import { LoadError, readSettings } from "./load";
import * as save from "./save";
function openSettings() {
  return readSettings("first"); // opens
}
__inkPost([LoadError.name, save.LoadError.name, readSettings.name, save.readSettings.name].join());
try { openSettings(); } catch (error) { __inkPost((error as Error).stack); }
async function sync() {
  await null;
  throw "late"; // rejects
}
void sync();`,
  "worker.ts": `
import { readSettings } from "./load";
class Job {
  run(paths: string[]) {
    const settings = paths.map(path => readSettings(path) + "/"); // maps
    return settings.length;
  }
}
const count = new Job().run(["worker", ""]); // runs
__inkPost("unreached " + count);`,
  "overlay.ts": `
function fill() {
  let kept: object | undefined;
  for (;;) kept = { kept }; // fills
}
fill(); // overlays`,
};

let directory: string;
beforeAll(async () => {
  await mkdir(resolve(repository, ".test-output"), { recursive: true });
  directory = await mkdtemp(resolve(repository, ".test-output/trace-"));
  await mkdir(resolve(directory, ".ink"));
  await mkdir(resolve(directory, "node_modules"));
  await symlink(resolve(repository, "packages/ink"), resolve(directory, "node_modules/ink"));
  await writeFile(resolve(directory, "package.json"), '{"name":"trace"}');
  await writeFile(resolve(directory, "tsconfig.json"), "{}");
});
afterAll(() => rm(directory, { recursive: true, force: true }));

function run(command: string[], stdin = "") {
  const { exitCode, stdout, stderr } = Bun.spawnSync(command, { stdin: Buffer.from(stdin), timeout: 60_000 });
  return { exitCode, stdout: stdout.toString(), stderr: stderr.toString() };
}
function succeed(command: string[]) {
  const { exitCode, stdout, stderr } = run(command);
  if (exitCode) throw new Error(`${command[0]} failed: ${stderr}`);
  return stdout;
}

/** Builds a release of an app, its worker and its overlay, which share their modules unless the app loads some on demand. Returns the library. */
async function build(sources: Record<string, string>, name: string, shared: boolean) {
  for (const [file, text] of Object.entries(sources)) await writeFile(resolve(directory, file), text);
  const output = resolve(directory, ".ink", name), bundle = (entry: string) => `${output}-${entry}.js`;
  const bundler = [process.execPath, resolve(repository, "crates/ink-compiler/src/bundle-javascript.js"), directory];
  const entries = Object.fromEntries(["app", "worker", "overlay"].map(entry => [entry, resolve(directory, `${entry}.ts`)]));
  if (shared) {
    succeed([...bundler, JSON.stringify(entries), output, "program"]);
    succeed([process.execPath, programCompiler, resolve(output, "program.json"), `${output}.c`, "test"]);
  } else {
    for (const [entry, path] of Object.entries(entries)) succeed([...bundler, path, bundle(entry), "native"]);
    succeed([process.execPath, programCompiler, bundle("app"), `${output}.c`, "test", `worker=${bundle("worker")}`, `overlay=${bundle("overlay")}`]);
  }
  // See `crates/ink-cli/src/app-build.rs`. The loader reads no packed relocations.
  succeed([resolve(tools, "clang"), "--target=aarch64-linux-android34", "-w", "-Os", "-gline-tables-only", "-ffixed-x27", "-ffixed-x28", "-mtune=cortex-a78",
    "-fvisibility=hidden", "-fno-unwind-tables", "-fno-asynchronous-unwind-tables", "-fomit-frame-pointer", "-mllvm", "-enable-post-misched=0", "-ffp-contract=off",
    "-fno-strict-float-cast-overflow", "-mllvm", "-inline-threshold=10", "-mno-outline", "-fno-ident", "-fPIC", "-shared",
    "-Wl,--build-id=fast,--icf=all,--pack-dyn-relocs=none", `${output}.c`, "-o", `${output}.so`, "-lm", "-licu"]);
  return `${output}.so`;
}
const trace = (library: string, log: string) => run([process.execPath, resolve(repository, "crates/ink-cli/src/trace.ts"), resolve(tools, "llvm-symbolizer"), library], log);

/** Where a line with this comment is, as a trace gives it. */
function place(file: keyof typeof files, comment: string) {
  const line = files[file].split("\n").findIndex(line => line.endsWith(`// ${comment}`));
  return `(${file}:${line + 1})`;
}

for (const shared of [true, false]) android(`a release's log names the functions, files and lines of the app, its worker and its overlay${shared ? ", which share modules" : ""}`, async () => {
  const library = await build(files, `first-${shared}`, shared), host = resolve(directory, "host");
  succeed(["cc", "-w", "-O1", `-I${repository}/crates/ink-runtime/program`, "-o", host, resolve(import.meta.dir, "native-android.c")]);
  const log = succeed([host, library]);
  expect(log).not.toContain("load.ts");

  const traced = trace(library, log);
  expect(traced.stderr).toBe("");
  expect(traced.exitCode).toBe(0);
  const thrown = `    at LoadError (load.ts:4)\n    at readSettings ${place("load.ts", "reads")}\n`;
  expect(traced.stdout).toBe([
    "LoadError,LoadError,readSettings,readSettings\n",
    `LoadError: no settings at first\n${thrown}    at openSettings ${place("app.ts", "opens")}\n    at <module> (app.ts:8)\n`,
    `Unhandled promise rejection: "late"\n    at sync ${place("app.ts", "rejects")}\n`,
    `LoadError: no settings at worker\n${thrown}    at <anonymous> ${place("worker.ts", "maps")}\n    at run ${place("worker.ts", "maps")}\n    at <module> ${place("worker.ts", "runs")}\n`,
    `InternalError: the app ran out of memory\n    at fill ${place("overlay.ts", "fills")}\n    at <module> ${place("overlay.ts", "overlays")}\n`,
  ].join(""));

  // The symbols of another build would name the wrong functions.
  const other = await build({ ...files, "overlay.ts": 'throw new Error("changed");' }, `second-${shared}`, shared);
  const mismatched = trace(other, log);
  expect(mismatched.stdout).toBe(log);
  expect(mismatched.stderr).toContain("no symbols of build");
  expect(mismatched.exitCode).toBe(3);
}, 120_000);
