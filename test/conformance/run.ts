// Runs the slice of test262 in `slice.ts` on one engine and compares it with `expected/`.
// Usage: bun run test conformance [--engine compiled|quickjs] [--filter TEXT]
//        bun test/conformance/run.ts [--engine ...] [--filter TEXT] [--every N] [--jobs N] [--alone] [--release] [--update]
import { parseArgs } from "node:util";
import { mkdir, readFile, rm, writeFile } from "node:fs/promises";
import { existsSync } from "node:fs";
import { join, resolve } from "node:path";
import { excluded, load, select, type Test } from "./load";
import { processors, withTurn } from "../turns";
import type { Outcome, Work } from "./worker";

const { values } = parseArgs({
  options: {
    engine: { type: "string", default: "compiled" },
    filter: { type: "string" },
    // Runs one test in this many.
    every: { type: "string", default: "1" },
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
// The worktrees of a repository share what earlier runs found.
const shared = resolve(root, Bun.spawnSync(["git", "rev-parse", "--git-common-dir"], { cwd: root }).stdout.toString().trim(), "ink-conformance");
const cacheFile = join(shared, `${engine}.cache`);
// INK_TEST_RUNNER names a runner that is already built, such as another checkout's.
const runner = process.env.INK_TEST_RUNNER ?? resolve(root, "target/ink-dev/ink-conformance");
const jobs = Number(values.jobs), every = Number(values.every);
if (!Number.isInteger(every) || every < 1) throw new Error("--every must be a positive number.");
const isWhole = !values.filter && every === 1;
if (!Number.isInteger(jobs) || jobs < 1) throw new Error("--jobs must be a positive number.");
// Most of a program is the runtime, so these many tests share one. Each still has a heap and a process of its own.
const sharing = values.alone ? 1 : 30;
// Most tests compile without optimisation, and with clang's fastest way to write machine code, to save time.
const quickFlags = ["-O0", "-mllvm", "-global-isel=0", "-mllvm", "-fast-isel"];
// The flags of release apps, as in `crates/ink-cli/src/app-build.rs`.
const releaseFlags = ["-Os", "-mllvm", "-inline-threshold=10", "-fvisibility=hidden", "-fno-unwind-tables", "-fno-asynchronous-unwind-tables", "-mno-outline", "-fno-ident"];
// One test in this many has a runtime of its own, as an app has, and also runs with the release flags.
const sampleInterval = 20;

const processes: Bun.Subprocess[] = [];
/** Starts a process that does one piece of work after another. */
async function startWorker() {
  let settle: { resolve(value: unknown): void; reject(error: Error): void };
  const answer = () => new Promise<unknown>((resolve, reject) => { settle = { resolve, reject }; });
  const ready = answer();
  const worker = Bun.spawn([process.execPath, join(import.meta.dir, "worker.ts"), engine, cacheFile, work, runner], {
    stdout: "inherit", stderr: "inherit", serialization: "advanced",
    ipc: message => settle.resolve(message),
    onExit: (_, code, signal) => settle.reject(new Error(`A worker ended: ${signal ?? code}`)),
  });
  processes.push(worker);
  await ready;
  return (piece: Work) => {
    const outcomes = answer() as Promise<Outcome[]>;
    worker.send(piece);
    return outcomes;
  };
}

const chunks = <T>(items: T[], size: number) =>
  Array.from({ length: Math.ceil(items.length / size) }, (_, index) => items.slice(index * size, (index + 1) * size));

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
await mkdir(shared, { recursive: true });
// Every worker reads all of it, and most of what is old is of no use.
if (existsSync(cacheFile) && Bun.file(cacheFile).size > 64 << 20) await rm(cacheFile);

const paths = (await select(values.filter)).filter((_, index) => index % every === 0);
const tests = (await pool(paths, load)).filter(test => test !== undefined);
if (!tests.length) throw new Error("No tests selected.");
console.log(`${tests.length} tests, ${paths.length - tests.length} left out of the slice`);
for (const [reason, count] of [...excluded].sort((a, b) => b[1] - a[1])) console.log(`  ${String(count).padStart(5)} ${reason}`);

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
const workers = await Promise.all(Array.from({ length: jobs }, startWorker));
const flags = values.release ? releaseFlags : quickFlags;
const sample = engine === "compiled" && !values.release
  ? tests.filter(test => parseInt(Bun.SHA256.hash(test.path, "hex").slice(0, 8), 16) % sampleInterval === 0) : [];
if (sample.length) console.log(`${sample.length} of them have a runtime of their own, and also run with the release flags`);
const sampled = new Set(sample);
const passes = [
  { tests: sample, flags: releaseFlags, sharing: 30 },
  { tests: sample, flags, sharing: 1 },
  { tests: tests.filter(test => !sampled.has(test)), flags, sharing },
].map(pass => ({ ...pass, failures: new Map<string, string>() }));
// All passes share a queue. The slowest pieces come first, so that no processor is left with one at the end.
const pieces = passes.flatMap(pass => {
  // With others, a test that should fail could find a part of the runtime that only they name.
  const listed = pass.tests.filter(test => expected.has(test.path)), unlisted = pass.tests.filter(test => !expected.has(test.path));
  // Tests share a library in groups, because macOS takes a while to check each new one.
  return [
    ...chunks(listed, 4).map(tests => ({ pass, tests, sharing: 1, order: 0 })),
    ...chunks(unlisted, pass.sharing === 1 ? 10 : 60).map(tests => ({ pass, tests, sharing: pass.sharing, order: 1 })),
  ];
}).sort((a, b) => a.order - b.order);
await pool(pieces, ({ pass, tests, sharing }, index, job) => withTurn(async () => {
  const outcomes = await workers[job]({ paths: tests.map(test => test.file), id: String(index), flags: pass.flags, sharing });
  for (const [at, { failure }] of outcomes.entries()) if (failure !== undefined) pass.failures.set(tests[at].path, failure.slice(0, 300));
}));
const [{ failures: released }, alone, together] = passes;
const failures = new Map([...alone.failures, ...together.failures]);
const differences = sample.filter(({ path }) => released.has(path) !== failures.has(path))
  .map(({ path }) => `${path}\n    quick: ${failures.get(path) ?? "pass"}\n    release: ${released.get(path) ?? "pass"}`);
for (const worker of processes) worker.kill();
await rm(work, { recursive: true, force: true });
await writeFile(join(output, `${engine}-failures.json`), JSON.stringify(Object.fromEntries(failures), null, 1) + "\n");

const selected = new Set(tests.map(test => test.path));
const unexpectedFailures = [...failures.keys()].filter(path => !expected.has(path)).sort();
const unexpectedPasses = [...expected].filter(path => selected.has(path) && !failures.has(path));
const stale = !isWhole ? [] : [...expected].filter(path => !selected.has(path));

if (values.update) {
  for (const group of groups) {
    group.paths = group.paths.filter(path => failures.has(path) || (!isWhole && !selected.has(path)));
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
for (const difference of differences) console.log(`DIFFERS ${difference}`);

const unexpected = (values.update ? 0 : unexpectedFailures.length + unexpectedPasses.length + stale.length) + differences.length;
console.log(`\n${tests.length - failures.size} of ${tests.length} tests pass on ${engine} (${failures.size} fail) in ${Math.round((Date.now() - started) / 1000)} s`);
console.log(`${tests.length - unexpected} pass\n${unexpected} fail`);
process.exitCode = unexpected ? 1 : 0;
