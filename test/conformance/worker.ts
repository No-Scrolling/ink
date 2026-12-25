// Compiles, builds and runs groups of tests for `run.ts`. Each worker is a process, because one process takes
// about a millisecond to start a program, whichever thread asks, and every test is a program.
import { appendFile, mkdir, readFile, rm, writeFile } from "node:fs/promises";
import { existsSync } from "node:fs";
import { join } from "node:path";
import { compile, readLibrary } from "../../crates/ink-runtime/native/compile";
import { checkedEnvironment, firstError, programFlags } from "../native/program";
import { load, type Test } from "./load";

export interface Work { paths: string[]; id: string; flags: string[]; sharing: number }

const [engine, cacheFile, work, runner] = process.argv.slice(2);
// On macOS /usr/bin/cc looks up the real compiler each time, which this does once.
const xcrun = (...argv: string[]) => Bun.spawnSync(["/usr/bin/xcrun", ...argv]).stdout.toString().trim();
const cc = process.platform === "darwin" ? [xcrun("--find", "clang"), "-isysroot", xcrun("--show-sdk-path")] : ["/usr/bin/cc"];

const sha = (...parts: (string | Uint8Array)[]) => {
  const hash = new Bun.CryptoHasher("sha256");
  for (const part of parts) hash.update(part).update("\0");
  return hash.digest("hex");
};

export type Outcome = { failure?: string };

const library = readLibrary();

/** The C of a program for each script. Several scripts share one runtime, as the entries of an app do, and each has a program that starts it. */
function programs(scripts: string[], names: string[]): string {
  if (scripts.length === 1) return compile(scripts[0], scripts, names[0], library);
  const shared = compile(scripts[0], scripts, "shared", library);
  const table = shared.match(/^(__attribute__.* const InkProgram ink_program_)shared = \{ INK_PROGRAM_ABI, INK_ENTRIES, program_create, (.*) \};$/m);
  if (!table) throw new Error("The compiler no longer writes the table of a program as this expects.");
  const [whole, start, calls] = table;
  return shared.replace(whole, () => names.map((name, entry) =>
    `static InkInstance* create_${name}(const InkHost* host, uint32_t entry) { return program_create(host, ${entry}); }
${start}${name} = { INK_PROGRAM_ABI, 1, create_${name}, ${calls} };`).join("\n"));
}

const isChecking = !!process.env.INK_CHECK, environment = checkedEnvironment();
async function spawn(argv: string[], timeout: number, env?: typeof environment) {
  const child = Bun.spawn(argv, { stdout: "pipe", stderr: "pipe", timeout, killSignal: "SIGKILL", env });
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

/** What the runner was built from. Checkouts build different bytes from the same sources, because of their paths. */
async function sourcesOf(runner: string) {
  if (process.env.INK_TEST_RUNNER) return sha(await readFile(runner));
  const root = join(import.meta.dir, "../..");
  // Cargo lists the files, with a backslash before a space in a name.
  const [, listed] = (await readFile(`${runner}.d`, "utf8")).split(/:\s/, 2);
  const files = listed.trim().split(/(?<!\\)\s+/).map(file => file.replaceAll("\\ ", " "));
  const settings = ["Cargo.lock", "rust-toolchain.toml", ".cargo/config.toml", ...new Bun.Glob("{Cargo.toml,crates/*/Cargo.toml,test/native/Cargo.toml}").scanSync(root)];
  const hashes = await Promise.all([...files, ...settings.map(file => join(root, file))].map(async file => sha(await readFile(file))));
  return sha(...hashes.sort());
}

// Outcomes of earlier runs in any worktree, keyed by what was run: the sources of the runner, the C compiler
// and its flags, and the script, or for a compiled test the C it compiles to.
const cache = new Map<string, Outcome>();
const tools = sha(await sourcesOf(runner), engine === "compiled" ? (await spawn([...cc, "--version"], 10_000)).stdout : "", ...isChecking ? programFlags : []);
if (existsSync(cacheFile)) for (const line of (await readFile(cacheFile, "utf8")).split("\n")) {
  if (!line) continue;
  const [key, outcome] = JSON.parse(line);
  cache.set(key, outcome);
}

async function run(test: Test, key: string, argv: string[]): Promise<Outcome> {
  const result = await spawn([runner, engine, ...argv], isChecking ? 120_000 : 10_000, environment);
  // A timeout can come from a busy machine, so it is not cached.
  if (result.timedOut) return { failure: "timed out" };
  let outcome: Outcome;
  if (result.signal || result.code !== 0) {
    outcome = { failure: `crashed: ${result.signal ?? `exit ${result.code}`} ${firstError(result.stderr)}` };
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
async function executeCompiled(group: Test[], id: string, flags: string[], sharing: number): Promise<Outcome[]> {
  const directory = join(work, id);
  await mkdir(directory);
  const outcomes = new Array<Outcome>(group.length);
  try {
    const extension = process.platform === "darwin" ? "dylib" : "so";
    const link = (objects: string[], library: string) =>
      spawn([...cc, ...programFlags, "-shared", "-fPIC", ...objects, "-o", library, "-lm"], 600_000);
    const built: { object: string; tests: { index: number; key: string }[] }[] = [];
    for (let first = 0; first < group.length; first += sharing) {
      const indices = group.slice(first, first + sharing).map((_, offset) => first + offset);
      const fail = (outcome: Outcome) => { for (const index of indices) outcomes[index] = outcome; };
      const scripts = indices.map(index => join(directory, `p${index}.js`));
      await Promise.all(indices.map((index, at) => writeFile(scripts[at], group[index].script)));
      let text: string;
      try {
        text = programs(scripts, indices.map(index => `p${index}`));
      } catch (error) {
        fail({ failure: `compiler: ${String(error).split("\n")[0]}` });
        continue;
      }
      const program = sha(indices.length > 1 ? text : text.replace(programName, "$1app"));
      const tests = indices.map((index, at) => ({ index, key: keyOf(group[index], flags, `${at} ${program}`) }));
      for (const { index, key } of tests) {
        const cached = cache.get(key);
        if (cached) outcomes[index] = cached;
      }
      const left = tests.filter(({ index }) => !outcomes[index]);
      if (!left.length) continue;
      const source = join(directory, `p${first}.c`), object = join(directory, `p${first}.o`);
      await writeFile(source, text);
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
    const alone = await executeCompiled(failed.map(index => group[index]), `${id}-alone`, flags, 1);
    failed.forEach((index, at) => { outcomes[index] = alone[at]; });
  }
  return outcomes;
}

process.on("message", async ({ paths, id, flags, sharing }: Work) => {
  const group = (await Promise.all(paths.map(load))) as Test[];
  process.send!(engine === "compiled" ? await executeCompiled(group, id, flags, sharing) : await execute(group, id));
});
process.on("disconnect", () => process.exit());
process.send!("ready");
