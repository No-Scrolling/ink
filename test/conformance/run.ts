// Runs the slice of test262 in `slice.ts` on one engine and compares it with `expected/`.
// Usage: bun run test conformance [--engine compiled|quickjs] [--filter TEXT]
//        bun test/conformance/run.ts [--engine ...] [--filter TEXT] [--jobs N] [--alone] [--release] [--update]
import { parseArgs } from "node:util";
import { mkdir, readFile, rm, writeFile, appendFile } from "node:fs/promises";
import { existsSync } from "node:fs";
import { join, resolve } from "node:path";
import { excluded, load, select, type Test } from "./load";
import { programFlags } from "../native/program";
import { processors, withTurn } from "../turns";

const { values } = parseArgs({
  options: {
    engine: { type: "string", default: "compiled" },
    filter: { type: "string" },
    alone: { type: "boolean" },
    release: { type: "boolean" },
    update: { type: "boolean" },
    jobs: { type: "string", default: String(processors) },
  },
});
const engine = values.engine!;
if (engine !== "quickjs" && engine !== "compiled") throw new Error("Engine must be quickjs or compiled.");

const root = resolve(import.meta.dir, "../..");
const output = resolve(root, "target/conformance");
const work = join(output, "work", `${engine}-${process.pid}`);
// INK_TEST_RUNNER names a runner that is already built, such as another checkout's.
const runner = process.env.INK_TEST_RUNNER ?? resolve(root, "target/ink-dev/ink-conformance");
const jobs = Number(values.jobs);
if (!Number.isInteger(jobs) || jobs < 1) throw new Error("--jobs must be a positive number.");
// Compiled tests share a library in groups, because macOS takes a while to check each new one.
const groupSize = 40;
// Most of a program is the runtime, so these many tests share one. Each still has a heap and a process of its own.
const sharing = values.alone || values.release ? 1 : 20;
// Most tests compile without optimisation, and with clang's fastest way to write machine code, to save time.
const quickFlags = ["-O0", "-mllvm", "-global-isel=0", "-mllvm", "-fast-isel"];
// The flags of release apps, as in `crates/ink-cli/src/app-build.rs`.
const releaseFlags = ["-Os", "-mllvm", "-inline-threshold=10", "-fvisibility=hidden", "-fno-unwind-tables", "-fno-asynchronous-unwind-tables", "-mno-outline", "-fno-ident"];
// On macOS /usr/bin/cc looks up the real compiler each time, which this does once.
const xcrun = (...argv: string[]) => Bun.spawnSync(["/usr/bin/xcrun", ...argv]).stdout.toString().trim();
const cc = process.platform === "darwin" ? [xcrun("--find", "clang"), "-isysroot", xcrun("--show-sdk-path")] : ["/usr/bin/cc"];
// One test in this many also runs with the release flags and a runtime of its own, as an app has.
const sampleInterval = 20;

const sha = (...parts: (string | Uint8Array)[]) => {
  const hash = new Bun.CryptoHasher("sha256");
  for (const part of parts) hash.update(part).update("\0");
  return hash.digest("hex");
};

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
const cacheFile = join(output, `${engine}.cache`);
let tools: string;

async function openCache() {
  const compiler = engine === "compiled" ? (await spawn([...cc, "--version"], 10_000)).stdout : "";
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

function compileWith(compiler: Worker, scripts: string[], names: string[]) {
  return new Promise<{ source?: string; failure?: string }>((resolve, reject) => {
    compiler.onmessage = ({ data }) => resolve(data);
    compiler.onerror = ({ message }) => reject(new Error(message));
    compiler.postMessage({ scripts, names });
  });
}

async function execute(group: Test[], id: string): Promise<Outcome[]> {
  const directory = join(work, id);
  await mkdir(directory);
  try {
    const outcomes = new Array<Outcome>(group.length);
    for (const [index, test] of group.entries()) {
      const script = join(directory, `p${index}.js`);
      await writeFile(script, test.script);
      const key = keyOf(test, [], test.script);
      outcomes[index] = cache.get(key) ?? await run(test, key, [script]);
    }
    return outcomes;
  } finally {
    await rm(directory, { recursive: true, force: true });
  }
}

/** Runs tests as programs of `sharing` tests each. One that fails with others runs again alone, which is what counts. */
async function executeCompiled(group: Test[], id: string, flags: string[], compiler: Worker, sharing: number): Promise<Outcome[]> {
  const directory = join(work, id);
  await mkdir(directory);
  const outcomes = new Array<Outcome>(group.length);
  try {
    const extension = process.platform === "darwin" ? "dylib" : "so";
    const link = (objects: string[], library: string) =>
      spawn([...cc, "-shared", "-fPIC", ...objects, "-o", library, "-lm"], 600_000);
    const built: { object: string; tests: { index: number; key: string }[] }[] = [];
    for (let first = 0; first < group.length; first += sharing) {
      const indices = group.slice(first, first + sharing).map((_, offset) => first + offset);
      const fail = (outcome: Outcome) => { for (const index of indices) outcomes[index] = outcome; };
      const scripts = indices.map(index => join(directory, `p${index}.js`));
      await Promise.all(indices.map((index, at) => writeFile(scripts[at], group[index].script)));
      const compiled = await compileWith(compiler, scripts, indices.map(index => `p${index}`));
      if (compiled.source === undefined) {
        fail({ failure: `compiler: ${compiled.failure}` });
        continue;
      }
      const program = indices.length > 1 ? compiled.source : compiled.source.replace(programName, "$1app");
      const tests = indices.map((index, at) => ({ index, key: keyOf(group[index], flags, indices.length > 1 ? `${at} ${program}` : program) }));
      for (const { index, key } of tests) {
        const cached = cache.get(key);
        if (cached) outcomes[index] = cached;
      }
      const left = tests.filter(({ index }) => !outcomes[index]);
      if (!left.length) continue;
      const source = join(directory, `p${first}.c`), object = join(directory, `p${first}.o`);
      await writeFile(source, compiled.source);
      const result = await spawn([...cc, ...programFlags, ...flags, "-w", "-fPIC", "-ffp-contract=off", "-c", source, "-o", object], 600_000);
      if (result.code !== 0) fail(failedStep("C compiler", result));
      else built.push({ object, tests: left });
    }
    const shared = join(directory, `group.${extension}`);
    const together = built.length > 0 && (await link(built.map(program => program.object), shared)).code === 0;
    for (const { object, tests } of built) {
      let library = shared;
      // One program can fail to link, so then each gets a library of its own.
      if (!together) {
        library = object.replace(/o$/, extension);
        const result = await link([object], library);
        if (result.code !== 0) {
          for (const { index } of tests) outcomes[index] = failedStep("linker", result);
          continue;
        }
      }
      for (const { index, key } of tests) outcomes[index] = await run(group[index], key, [library, `p${index}`]);
    }
  } finally {
    await rm(directory, { recursive: true, force: true });
  }
  const failed = sharing > 1 ? [...group.keys()].filter(index => outcomes[index].failure !== undefined) : [];
  if (failed.length) {
    const alone = await executeCompiled(failed.map(index => group[index]), `${id}-alone`, flags, compiler, 1);
    failed.forEach((index, at) => { outcomes[index] = alone[at]; });
  }
  return outcomes;
}

async function executeAll(tests: Test[], phase: string, flags: string[], sharing: number) {
  const size = engine === "compiled" ? groupSize : 1;
  const groups = Array.from({ length: Math.ceil(tests.length / size) }, (_, index) => tests.slice(index * size, (index + 1) * size));
  return (await pool(groups, (group, index, job) => withTurn(() => engine === "compiled"
    ? executeCompiled(group, `${phase}-${index}`, flags, compilers[job], sharing) : execute(group, `${phase}-${index}`)))).flat();
}

async function pool<T, R>(items: T[], run: (item: T, index: number, job: number) => Promise<R>) {
  const results = new Array<R>(items.length);
  let next = 0, done = 0, reported = Date.now();
  await Promise.all(Array.from({ length: jobs }, async (_, job) => {
    while (next < items.length) {
      const index = next++;
      results[index] = await run(items[index], index, job);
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

const paths = await select(values.filter);
const tests = (await pool(paths, load)).filter(test => test !== undefined);
if (!tests.length) throw new Error("No tests selected.");
console.log(`${tests.length} tests, ${paths.length - tests.length} left out of the slice`);
for (const [reason, count] of [...excluded].sort((a, b) => b[1] - a[1])) console.log(`  ${String(count).padStart(5)} ${reason}`);

await openCache();

// The expected failures: a `#` line names the reason for the tests under it.
const expectedFile = resolve(import.meta.dir, "expected", `${engine}.txt`);
const groups: { reason: string; paths: string[] }[] = [];
if (existsSync(expectedFile)) {
  for (const line of (await readFile(expectedFile, "utf8")).split("\n")) {
    if (line.startsWith("# ")) groups.push({ reason: line.slice(2), paths: [] });
    else if (line) groups.at(-1)!.paths.push(line);
  }
}
const expected = new Set(groups.flatMap(group => group.paths));

const started = Date.now();
const compilers = engine === "compiled" ? Array.from({ length: jobs }, () => new Worker(new URL("compile.ts", import.meta.url).href)) : [];
const flags = values.release ? releaseFlags : quickFlags;
// With others, a test that should fail could find a part of the runtime that only they name.
const listed = tests.filter(test => expected.has(test.path)), unlisted = tests.filter(test => !expected.has(test.path));
const outcomes = new Map([
  ...(await executeAll(unlisted, "main", flags, sharing)).map((outcome, index) => [unlisted[index], outcome] as const),
  ...(await executeAll(listed, "listed", flags, 1)).map((outcome, index) => [listed[index], outcome] as const),
]);
const results = tests.map(test => outcomes.get(test)!);
const failures = new Map(tests.flatMap((test, index) =>
  results[index].failure === undefined ? [] : [[test.path, results[index].failure!.slice(0, 300)] as const]));

const differences: string[] = [];
if (engine === "compiled" && !values.release) {
  const sample = tests.filter(test => parseInt(sha(test.path).slice(0, 8), 16) % sampleInterval === 0);
  console.log(`Running ${sample.length} tests with the release flags`);
  const release = await executeAll(sample, "release", releaseFlags, 1);
  for (const [index, test] of sample.entries()) {
    const quick = failures.get(test.path);
    if ((release[index].failure === undefined) !== (quick === undefined)) {
      differences.push(`${test.path}\n    -O0: ${quick ?? "pass"}\n    release: ${release[index].failure?.slice(0, 300) ?? "pass"}`);
    }
  }
}
for (const compiler of compilers) compiler.terminate();
await rm(work, { recursive: true, force: true });
await writeFile(join(output, `${engine}-failures.json`), JSON.stringify(Object.fromEntries(failures), null, 1) + "\n");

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
  for (const path of unexpectedPasses) console.log(`PASSES, but listed in expected/${engine}.txt: ${path}`);
  for (const path of stale) console.log(`NOT IN THE SLICE, but listed in expected/${engine}.txt: ${path}`);
}
for (const difference of differences) console.log(`DIFFERS WHEN OPTIMISED ${difference}`);

const unexpected = (values.update ? 0 : unexpectedFailures.length + unexpectedPasses.length + stale.length) + differences.length;
console.log(`\n${tests.length - failures.size} of ${tests.length} tests pass on ${engine} (${failures.size} fail) in ${Math.round((Date.now() - started) / 1000)} s`);
console.log(`${tests.length - unexpected} pass\n${unexpected} fail`);
process.exitCode = unexpected ? 1 : 0;
