// Runs the slice of test262 in `slice.ts` on one engine and compares it with `expected/`.
// Usage: bun run test conformance [--engine quickjs|compiled] [--filter TEXT]
//        bun test/conformance/run.ts [--engine ...] [--filter TEXT] [--jobs N] [--release] [--update]
import { parseArgs } from "node:util";
import { mkdir, readdir, readFile, rm, writeFile, appendFile } from "node:fs/promises";
import { existsSync } from "node:fs";
import { join, relative, resolve } from "node:path";
import { checkout, fetched } from "./fetch";
import { excludedCode, excludedDirectories, excludedFeatures, excludedFlags, excludedParse, included } from "./slice";
import { nativeCompiler, programCompiler, programFlags } from "../native/program";

const { values } = parseArgs({
  options: {
    engine: { type: "string", default: "quickjs" },
    filter: { type: "string" },
    release: { type: "boolean" },
    update: { type: "boolean" },
    jobs: { type: "string", default: "5" },
  },
});
const engine = values.engine!;
if (engine !== "quickjs" && engine !== "compiled") throw new Error("Engine must be quickjs or compiled.");
if (!fetched()) throw new Error("test262 is missing. Run bun test/conformance/fetch.ts");

// The two compilers have their own outcomes.
const label = engine === "compiled" && nativeCompiler ? "native" : engine;

const root = resolve(import.meta.dir, "../..");
const output = resolve(root, "target/conformance");
const work = join(output, "work", `${engine}-${process.pid}`);
// INK_TEST_RUNNER names a runner that is already built, such as another checkout's.
const runner = process.env.INK_TEST_RUNNER ?? resolve(root, "target/ink-dev/ink-conformance");
const jobs = Number(values.jobs);
if (!Number.isInteger(jobs) || jobs < 1) throw new Error("--jobs must be a positive number.");
// Compiled tests share a library in groups, because macOS takes a while to check each new one.
const groupSize = 10;
// Most tests compile without optimisation to save time.
const quickFlags = ["-O0"];
// The flags of release apps, as in `crates/ink-cli/src/app-build.rs`.
const releaseFlags = ["-Os", "-fvisibility=hidden", "-fno-unwind-tables", "-fno-asynchronous-unwind-tables", "-mno-outline", "-fno-ident"];
// One test in this many also runs with the release flags.
const sampleInterval = 20;

type Test = { path: string; script: string; async: boolean; negative?: string };

const sha = (...parts: (string | Uint8Array)[]) => {
  const hash = new Bun.CryptoHasher("sha256");
  for (const part of parts) hash.update(part).update("\0");
  return hash.digest("hex");
};

async function files(directory: string): Promise<string[]> {
  const entries = await readdir(directory, { withFileTypes: true });
  const nested = await Promise.all(entries.map(entry => {
    const path = join(directory, entry.name);
    if (entry.isDirectory()) return files(path);
    return entry.name.endsWith(".js") && !entry.name.includes("_FIXTURE") ? [path] : [];
  }));
  return nested.flat();
}

const harness = new Map<string, string>();
async function include(name: string) {
  // Harness files which build from source what can be written out.
  if (name === "fnGlobalObject.js") return "function fnGlobalObject() { return globalThis; }\n";
  let source = harness.get(name);
  if (source === undefined) {
    source = await readFile(join(checkout, "harness", name), "utf8");
    if (name === "resizableArrayBufferUtils.js") source = source.replace(/const (\w+) = subClass\('(\w+)'\);/g, "class $1 extends $2 {}");
    harness.set(name, source);
  }
  return source;
}

const excluded = new Map<string, number>();
const exclude = (reason: string) => void excluded.set(reason, (excluded.get(reason) ?? 0) + 1);

async function load(path: string): Promise<Test | undefined> {
  const name = relative(checkout, path);
  const directory = Object.keys(excludedDirectories).find(directory => name.startsWith(directory + "/"));
  if (directory) return void exclude(excludedDirectories[directory]);
  const source = await readFile(path, "utf8");
  const header = source.match(/\/\*---([\s\S]*?)---\*\//);
  if (!header) throw new Error(`${name} has no header`);
  const meta = Bun.YAML.parse(header[1].replace(/\r\n?/g, "\n")) as {
    flags?: string[]; features?: string[]; includes?: string[]; negative?: { phase: string; type: string };
  };
  const flags = meta.flags ?? [];
  if (meta.negative && meta.negative.phase !== "runtime") return void exclude(excludedParse);
  const flag = flags.find(flag => Object.hasOwn(excludedFlags, flag));
  if (flag) return void exclude(excludedFlags[flag]);
  const feature = meta.features?.find(feature => Object.hasOwn(excludedFeatures, feature));
  if (feature) return void exclude(excludedFeatures[feature]);
  const code = source.replace(/\/\*[\s\S]*?\*\/|(?<![\\:'"`])\/\/.*/g, "");
  const match = excludedCode.find(([pattern]) => pattern.test(code));
  if (match) return void exclude(match[1]);

  const async = flags.includes("async");
  let script = source;
  if (!flags.includes("raw")) {
    const includes = ["sta.js", "assert.js", ...(async ? ["doneprintHandle.js"] : []), ...(meta.includes ?? [])];
    const prelude = [
      async ? "function print(message) { __inkPost(String(message)); }\n" : "",
      source.includes("$262") || includes.includes("detachArrayBuffer.js")
        ? "var $262 = { global: globalThis, detachArrayBuffer: function (buffer) { buffer.transfer(); }, gc: function () {} };\n"
        : "",
    ];
    script = [...prelude, ...await Promise.all(includes.map(include)), source].join("\n");
  }
  if (!async) script += '\n;__inkPost("test262:end");\n';
  return { path: name, script, async, negative: meta.negative?.type };
}

type Outcome = { failure?: string };

async function spawn(argv: string[], timeout: number) {
  const child = Bun.spawn(argv, { stdout: "pipe", stderr: "pipe", timeout, killSignal: "SIGKILL" });
  const [stdout, stderr, code] = await Promise.all([new Response(child.stdout).text(), new Response(child.stderr).text(), child.exited]);
  return { stdout, stderr, code, signal: child.signalCode, timedOut: child.signalCode === "SIGKILL" };
}

function judge(test: Test, kind: string, text: string): Outcome {
  if (test.negative) {
    // Test262Error is not an Error, so a runtime can only call a thrown one an object.
    const thrown = text.includes(test.negative) || (test.negative === "Test262Error" && text.includes(": Object"));
    return kind === "error" && thrown ? {} : { failure: `expected ${test.negative}, got ${kind} ${text}` };
  }
  const expected = test.async ? "Test262:AsyncTestComplete" : "test262:end";
  return kind === "message" && text === expected ? {} : { failure: text };
}

// Outcomes of earlier runs, keyed by what was run: the runner, the C compiler and its flags,
// and the script, or for a compiled test the C it compiles to.
const cache = new Map<string, Outcome>();
const cacheFile = join(output, `${label}.cache`);
let tools: string;

async function openCache() {
  const compiler = engine === "compiled" ? (await spawn(["/usr/bin/cc", "--version"], 10_000)).stdout : "";
  tools = sha(await readFile(runner), compiler);
  if (!existsSync(cacheFile)) return;
  for (const line of (await readFile(cacheFile, "utf8")).split("\n")) {
    if (!line) continue;
    const [key, outcome] = JSON.parse(line);
    cache.set(key, outcome);
  }
}

async function run(test: Test, key: string, argv: string[]): Promise<Outcome> {
  const result = await spawn([runner, engine, ...argv], 10_000);
  // A timeout can come from a busy machine, so it is not cached.
  if (result.timedOut) return { failure: "timed out" };
  let outcome: Outcome;
  if (result.signal || result.code !== 0) {
    outcome = { failure: `crashed: ${result.signal ?? `exit ${result.code}`} ${result.stderr.trim().split("\n")[0]}` };
  } else {
    const [kind, ...text] = result.stdout.split("\t");
    outcome = judge(test, kind, text.join("\t"));
  }
  cache.set(key, outcome);
  await appendFile(cacheFile, JSON.stringify([key, outcome]) + "\n");
  return outcome;
}

function failedStep(step: string, result: Awaited<ReturnType<typeof spawn>>): Outcome {
  if (result.timedOut) return { failure: `${step}: timed out` };
  // Temporary file names change from run to run.
  const message = result.stderr.trim().split("\n")[0].replace(/\/\S*\/p\d+\.(js|c)/g, "test.$1");
  return { failure: `${step}: ${message || result.signal}` };
}

const keyOf = (test: Test, flags: string[], program: string) =>
  sha(tools, flags.join(" "), String(test.async), test.negative ?? "", program);

// A program's name is all that differs between the C of a test in one place in a group and in another.
const programName = /(#define INK_PROGRAM |\bink_program_)p\d+\b/g;

async function execute(group: Test[], id: string, flags: string[]): Promise<Outcome[]> {
  const directory = join(work, id);
  await mkdir(directory);
  try {
    const outcomes = new Array<Outcome>(group.length);
    const built: { index: number; name: string; key: string; object: string }[] = [];
    for (const [index, test] of group.entries()) {
      const name = `p${index}`;
      const script = join(directory, `${name}.js`);
      await writeFile(script, test.script);
      if (engine === "quickjs") {
        const key = keyOf(test, [], test.script);
        outcomes[index] = cache.get(key) ?? await run(test, key, [script]);
        continue;
      }
      const source = join(directory, `${name}.c`);
      const compiled = await spawn([process.execPath, programCompiler, script, source, name], 600_000);
      if (compiled.code !== 0) {
        outcomes[index] = failedStep("compiler", compiled);
        continue;
      }
      const key = keyOf(test, flags, (await readFile(source, "utf8")).replace(programName, "$1app"));
      const cached = cache.get(key);
      if (cached) {
        outcomes[index] = cached;
        continue;
      }
      const object = join(directory, `${name}.o`);
      const result = await spawn(["/usr/bin/cc", ...programFlags, ...flags, "-w", "-fPIC", "-ffp-contract=off", "-c", source, "-o", object], 600_000);
      if (result.code !== 0) outcomes[index] = failedStep("C compiler", result);
      else built.push({ index, name, key, object });
    }
    if (!built.length) return outcomes;
    const extension = process.platform === "darwin" ? "dylib" : "so";
    const link = (objects: string[], library: string) =>
      spawn(["/usr/bin/cc", "-shared", "-fPIC", ...objects, "-o", library, "-lm"], 600_000);
    const shared = join(directory, `group.${extension}`);
    const together = (await link(built.map(program => program.object), shared)).code === 0;
    for (const { index, name, key, object } of built) {
      let library = shared;
      // One program can fail to link, so then each gets a library of its own.
      if (!together) {
        library = join(directory, `${name}.${extension}`);
        const result = await link([object], library);
        if (result.code !== 0) {
          outcomes[index] = failedStep("linker", result);
          continue;
        }
      }
      outcomes[index] = await run(group[index], key, [library, name]);
    }
    return outcomes;
  } finally {
    await rm(directory, { recursive: true, force: true });
  }
}

async function executeAll(tests: Test[], phase: string, flags: string[]) {
  const size = engine === "compiled" ? groupSize : 1;
  const groups = Array.from({ length: Math.ceil(tests.length / size) }, (_, index) => tests.slice(index * size, (index + 1) * size));
  return (await pool(groups, (group, index) => execute(group, `${phase}-${index}`, flags))).flat();
}

async function pool<T, R>(items: T[], run: (item: T, index: number) => Promise<R>) {
  const results = new Array<R>(items.length);
  let next = 0, done = 0, reported = Date.now();
  await Promise.all(Array.from({ length: jobs }, async () => {
    while (next < items.length) {
      const index = next++;
      results[index] = await run(items[index], index);
      done++;
      if (Date.now() - reported > 30_000) {
        reported = Date.now();
        console.log(`${done} of ${items.length}`);
      }
    }
  }));
  return results;
}

const cargo = process.env.INK_TEST_RUNNER ? undefined : Bun.spawnSync(["cargo", "build", "--quiet", "--profile", "ink-dev", "-p", "ink-test", "--bin", "ink-conformance"],
  { cwd: root, stdout: "inherit", stderr: "inherit" });
if (cargo?.exitCode) throw new Error("Could not build the conformance runner.");
await mkdir(work, { recursive: true });

const paths = (await Promise.all(included.map(directory => files(join(checkout, directory))))).flat()
  .filter(path => !values.filter || relative(checkout, path).includes(values.filter))
  .sort();
const tests = (await pool(paths, load)).filter(test => test !== undefined);
if (!tests.length) throw new Error("No tests selected.");
console.log(`${tests.length} tests, ${paths.length - tests.length} left out of the slice`);
for (const [reason, count] of [...excluded].sort((a, b) => b[1] - a[1])) console.log(`  ${String(count).padStart(5)} ${reason}`);

await openCache();

const started = Date.now();
const flags = values.release ? releaseFlags : quickFlags;
const results = await executeAll(tests, "main", flags);
const failures = new Map(tests.flatMap((test, index) =>
  results[index].failure === undefined ? [] : [[test.path, results[index].failure!.slice(0, 300)] as const]));

const differences: string[] = [];
if (engine === "compiled" && !values.release) {
  const sample = tests.filter(test => parseInt(sha(test.path).slice(0, 8), 16) % sampleInterval === 0);
  console.log(`Running ${sample.length} tests with the release flags`);
  const release = await executeAll(sample, "release", releaseFlags);
  for (const [index, test] of sample.entries()) {
    const quick = failures.get(test.path);
    if ((release[index].failure === undefined) !== (quick === undefined)) {
      differences.push(`${test.path}\n    -O0: ${quick ?? "pass"}\n    release: ${release[index].failure?.slice(0, 300) ?? "pass"}`);
    }
  }
}
await rm(work, { recursive: true, force: true });
await writeFile(join(output, `${label}-failures.json`), JSON.stringify(Object.fromEntries(failures), null, 1) + "\n");

// The expected failures: a `#` line names the reason for the tests under it.
const expectedFile = resolve(import.meta.dir, "expected", `${label}.txt`);
const groups: { reason: string; paths: string[] }[] = [];
if (existsSync(expectedFile)) {
  for (const line of (await readFile(expectedFile, "utf8")).split("\n")) {
    if (line.startsWith("# ")) groups.push({ reason: line.slice(2), paths: [] });
    else if (line) groups.at(-1)!.paths.push(line);
  }
}
const expected = new Set(groups.flatMap(group => group.paths));
const selected = new Set(tests.map(test => test.path));
const unexpectedFailures = [...failures.keys()].filter(path => !expected.has(path));
const unexpectedPasses = [...expected].filter(path => selected.has(path) && !failures.has(path));
const stale = values.filter ? [] : [...expected].filter(path => !selected.has(path));

if (values.update) {
  for (const group of groups) {
    group.paths = group.paths.filter(path => failures.has(path) || (values.filter && !selected.has(path)));
  }
  if (unexpectedFailures.length) {
    let unsorted = groups.find(group => group.reason === "Unsorted");
    if (!unsorted) groups.push(unsorted = { reason: "Unsorted", paths: [] });
    unsorted.paths = [...unsorted.paths, ...unexpectedFailures].sort();
  }
  await mkdir(resolve(import.meta.dir, "expected"), { recursive: true });
  await writeFile(expectedFile, groups.filter(group => group.paths.length)
    .map(group => `# ${group.reason}\n${group.paths.join("\n")}\n`).join("\n"));
} else {
  for (const path of unexpectedFailures) console.log(`FAIL ${path}\n    ${failures.get(path)}`);
  for (const path of unexpectedPasses) console.log(`PASSES, but listed in expected/${label}.txt: ${path}`);
  for (const path of stale) console.log(`NOT IN THE SLICE, but listed in expected/${label}.txt: ${path}`);
}
for (const difference of differences) console.log(`DIFFERS WHEN OPTIMISED ${difference}`);

const unexpected = (values.update ? 0 : unexpectedFailures.length + unexpectedPasses.length + stale.length) + differences.length;
console.log(`\n${tests.length - failures.size} of ${tests.length} tests pass on ${label} (${failures.size} fail) in ${Math.round((Date.now() - started) / 1000)} s`);
console.log(`${tests.length - unexpected} pass\n${unexpected} fail`);
process.exitCode = unexpected ? 1 : 0;
