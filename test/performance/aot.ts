// Standalone compiler probe. Capture the first screen and outgoing calls before
// any platform reply. Process timings include loading the executable and its VM.
import { deepStrictEqual, ok } from "node:assert";
import { execFileSync } from "node:child_process";
import { mkdtemp, readFile, rm, stat, writeFile } from "node:fs/promises";
import { tmpdir } from "node:os";
import { isAbsolute, join, resolve } from "node:path";
import { parseArgs } from "node:util";

const { values, positionals } = parseArgs({
  args: Bun.argv.slice(2),
  allowPositionals: true,
  options: {
    porf: { type: "string" },
    shermes: { type: "string" },
    samples: { type: "string", default: "20" },
    "android-clang": { type: "string" },
  },
});
const samples = Number(values.samples);
if (positionals.length !== 1 || !(values.porf || values.shermes) || !Number.isSafeInteger(samples) || samples < 1
  || (values["android-clang"] && !values.porf)) {
  throw new Error("Usage: bun run bench:aot <app.js> [--porf path [--android-clang path]] [--shermes path] [--samples 20]");
}

const bundle = await readFile(positionals[0], "utf8");
const events = await readFile(resolve(import.meta.dir, "../../crates/ink-runtime/src/events.js"), "utf8");
const bridge = `
var nextId = 0;
var __inkNextId = function () { return ++nextId; };
var __inkPost = function (message) { console.log(JSON.stringify(["message", JSON.parse(message)])); };
var __inkCommit = function (ops) { console.log(JSON.stringify(["commit", ops])); };
var queueMicrotask = function (fn) { Promise.resolve().then(fn); };
var setTimeout = function (fn) { queueMicrotask(fn); return 1; };
var clearTimeout = function () {};
`;
const cwd = await mkdtemp(join(tmpdir(), "ink-aot-"));
function run(binary: string, ...args: string[]) {
  const command = !isAbsolute(binary) && binary.includes("/") ? resolve(binary) : binary;
  return execFileSync(command, args, { cwd, encoding: "utf8", timeout: 120_000, stdio: ["ignore", "pipe", "pipe"] });
}
function transcript(output: string) {
  const rows = output.trim().split("\n").map(line => JSON.parse(line));
  ok(rows.some(([type, ops]) => type === "commit" && ops.length), "No initial screen");
  ok(!rows.some(([type, payload]) => type === "message" && payload.type === "error"), "Application failed at startup");
  return rows;
}

try {
  const source = join(cwd, "probe.js");
  await writeFile(source, [events, bridge, bundle].join("\n"));
  const reference = transcript(run(process.execPath, source));
  const builds = [];
  for (const [name, compiler] of [["porf", values.porf], ["shermes", values.shermes]] as const) {
    if (!compiler) continue;
    const output = join(cwd, name + "-app");
    const start = performance.now();
    run(compiler, ...(name === "shermes" ? ["-O"] : []), source, "-o", output);
    const compileMs = performance.now() - start;
    deepStrictEqual(transcript(run(output)), reference);
    const processMs = [];
    for (let i = 0; i < samples; i++) {
      const before = performance.now();
      const text = run(output);
      processMs.push(performance.now() - before);
      deepStrictEqual(transcript(text), reference);
    }
    let androidBytes;
    if (name === "porf" && values["android-clang"]) {
      run(compiler, "c", source, "-o", "probe.c");
      run(values["android-clang"], "-O2", "probe.c", "-lm", "-o", "android-app");
      androidBytes = (await stat(join(cwd, "android-app"))).size;
    }
    builds.push({ name, executableBytes: (await stat(output)).size, androidBytes, compileMs, processMs });
  }
  console.log(JSON.stringify({ bundleBytes: Buffer.byteLength(bundle), events: reference.length, builds }));
} finally {
  await rm(cwd, { recursive: true, force: true });
}
