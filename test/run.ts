import { parseArgs } from "node:util";
import { mkdir, readFile, writeFile } from "node:fs/promises";
import { existsSync } from "node:fs";
import { resolve } from "node:path";
import { affected, changedFiles, inputHash } from "./changed";
import { limitedTo, processors, shareBuilds, withTurns } from "./turns";

const root = resolve(import.meta.dir, "..");
const { values, positionals } = parseArgs({
  args: process.argv.slice(2), allowPositionals: true,
  options: {
    profile: { type: "string", default: "ink-dev" },
    engine: { type: "string", default: "compiled" },
    filter: { type: "string" },
    base: { type: "string" },
    serial: { type: "string" },
    help: { type: "boolean" },
  },
});
const hostSuites = ["unit", "compiler", "sdk", "runtime", "scene", "audio", "packages"];
const onlyChanged = positionals.includes("changed");
let suites = positionals.length ? [...new Set(positionals)] : hostSuites;
if (values.help) {
  console.log("Usage: bun run test [unit|compiler|sdk|runtime|scene|audio|packages|android|android-app|visual|conformance|web-platform|leave-out ...] [--profile ink-dev|release] [--engine compiled|quickjs] [--filter NAME] [--serial SERIAL]");
  console.log("       bun run test changed [--base REF]  Runs the suites that the branch's changes can break, unless they passed on the same files.");
  console.log("Default: host correctness suites. Android requires an explicit serial. Performance is not timed by this runner.");
  process.exit(0);
}
if (!["ink-dev", "release"].includes(values.profile!)) throw new Error("Profile must be ink-dev or release.");
if (!["quickjs", "compiled"].includes(values.engine!)) throw new Error("Engine must be quickjs or compiled.");
if (onlyChanged && (positionals.length > 1 || values.filter || values.serial)) throw new Error("changed chooses the suites itself; omit other suites, --filter and --serial.");
if (values.base && !onlyChanged) throw new Error("--base requires changed.");
process.env.INK_ENGINE = values.engine;
shareBuilds();
// The suites start hundreds of short Bun processes, which end before the work of JavaScriptCore's last optimiser pays off.
process.env.BUN_JSC_useFTLJIT = "0";
if (!onlyChanged) for (const suite of suites) if (![...hostSuites, "android", "android-app", "visual", "conformance", "web-platform", "leave-out"].includes(suite)) throw new Error(`Unknown suite: ${suite}`);
const deviceSuites = suites.filter(suite => ["android", "android-app", "visual"].includes(suite));
if (deviceSuites.length && !values.serial) throw new Error("Android tests require --serial SERIAL.");
if (values.serial && !deviceSuites.length) throw new Error("--serial requires an Android suite.");
if (values.filter && deviceSuites.length) throw new Error("Android contract filtering is not supported; omit --filter.");

const git = (...args: string[]) => {
  const result = Bun.spawnSync(["git", ...args], { cwd: root, stdout: "pipe", stderr: "pipe" });
  if (result.exitCode !== 0) throw new Error(result.stderr.toString());
  return result.stdout.toString();
};
async function hashSources() {
  const files = git("ls-files", "--cached", "--others", "--exclude-standard", "-z").split("\0").filter(Boolean);
  const hashes: Record<string, string> = {};
  for (const file of new Set(files)) {
    if (!existsSync(resolve(root, file))) continue;
    hashes[file] = new Bun.CryptoHasher("sha256").update(await readFile(resolve(root, file))).digest("hex");
  }
  return hashes;
}
const sourceHashes = await hashSources();

// An empty file for each suite and the files it passed on, for `changed`. The worktrees of a repository share them.
const passes = resolve(root, git("rev-parse", "--git-common-dir").trim(), "ink-passed-tests");
const passOf = (suite: string, hashes: Record<string, string>) =>
  resolve(passes, [suite, values.engine, values.profile, Bun.version, inputHash(suite, hashes)].join("-"));
if (onlyChanged) {
  const { base, files } = changedFiles(git, root, values.base);
  const found = affected(files);
  suites = found.suites.filter(suite => !existsSync(passOf(suite, sourceHashes)));
  const again = found.suites.filter(suite => !suites.includes(suite));
  console.log(`${files.length} files differ from ${base.slice(0, 8)}.`);
  if (again.length) console.log(`Already passed on these files: ${again.join(", ")}`);
  if (found.others.length) console.log(`May be affected too, but not run: ${found.others.join(", ")}`);
  console.log(suites.length ? `Running: ${suites.join(", ")}` : "No suites to run.");
  if (!suites.length) process.exit(0);
}

const output = resolve(root, ".test-output", new Date().toISOString().replaceAll(":", "-") + `-${process.pid}`);
await mkdir(output, { recursive: true });
await writeFile(resolve(output, "source-hashes.json"), JSON.stringify(sourceHashes, null, 2) + "\n");
await writeFile(resolve(output, "tracked-changes.patch"), git("diff", "--binary", "HEAD"));
const report = {
  revision: git("rev-parse", "HEAD").trim(), dirty: git("status", "--porcelain").length > 0,
  bun: Bun.version, profile: values.profile, engine: values.engine, suites, filter: values.filter,
  serial: values.serial, startedAt: new Date().toISOString(),
  commands: [] as { name: string; argv: string[]; exitCode: number; passed: number; failed: number }[],
};
const failures: string[] = [];
console.log(`Test evidence: ${output}`);

// These take a turn for each piece of work, or mostly wait for a device. The others share out what turns they get.
const takesTurns = new Set(["prepare", "leave-out-apps", "conformance", "web-platform", "android", "android-app", "visual"]);
const run = (name: string, argv: string[]) => takesTurns.has(name) ? execute(name, argv)
  : withTurns(4, count => execute(name, argv.map(argument => argument === "--parallel" ? `--parallel=${count}` : argument), limitedTo(count)), processors);

async function execute(name: string, argv: string[], limits = {}) {
  console.log(`\n${name}`);
  const child = Bun.spawn(argv, { cwd: root, env: { ...process.env, ...limits }, stdout: "pipe", stderr: "pipe" });
  const log = Bun.file(resolve(output, `${name}.log`)).writer();
  async function stream(input: ReadableStream<Uint8Array>, destination: typeof process.stdout) {
    for await (const chunk of input) { log.write(chunk); destination.write(chunk); }
  }
  const [code] = await Promise.all([child.exited, stream(child.stdout, process.stdout), stream(child.stderr, process.stderr)]);
  await log.end();
  const content = await readFile(resolve(output, `${name}.log`), "utf8");
  let passed = 0, failed = 0;
  for (const result of content.matchAll(/test result: (?:ok|FAILED)\. (\d+) passed; (\d+) failed/g)) {
    passed += Number(result[1]); failed += Number(result[2]);
  }
  for (const result of content.matchAll(/(?:^|\n)\s*(\d+) (pass|fail)\b/g)) {
    if (result[2] === "pass") passed += Number(result[1]); else failed += Number(result[1]);
  }
  const androidSummary = content.match(/^INSTRUMENTATION_RESULT: ink\.summary=(.+)$/m);
  if (androidSummary) {
    const summary = JSON.parse(androidSummary[1]);
    passed = summary.passed; failed = summary.failures.length;
  }
  let exitCode = code;
  if (hostSuites.includes(name) && passed + failed === 0) {
    console.error(`${name} executed no tests; refusing an empty success.`);
    exitCode = 1;
  }
  report.commands.push({ name, argv, exitCode, passed, failed });
  if (exitCode !== 0) failures.push(name);
  await writeFile(resolve(output, "result.json"), JSON.stringify({ ...report, failures }, null, 2) + "\n");
  return exitCode === 0;
}

const nativeSuites = suites.filter(suite => ["runtime", "scene", "audio", "packages"].includes(suite));
const fixtures = nativeSuites.filter(suite => suite !== "audio");
const prepared = !fixtures.length || await run("prepare", [process.execPath, "test/native/prepare.ts", ...fixtures, "--profile", values.profile!, "--engine", values.engine!]);
for (const suite of suites) {
  if (suite === "unit") {
    await run(suite, ["cargo", "test", "--no-fail-fast", "--profile", values.profile!, "--workspace", "--exclude", "ink-test", ...(values.filter ? [values.filter] : [])]);
  } else if (["compiler", "sdk"].includes(suite)) {
    // The files share the processors, so a test may wait a while for its turn.
    await run(suite, [process.execPath, "test", "--parallel", "--timeout", "60000", `./test/${suite}`, ...(values.filter ? ["--test-name-pattern", values.filter] : [])]);
  } else if (suite === "android") {
    await run(suite, [process.execPath, "test/android/run.ts", "--serial", values.serial!]);
  } else if (suite === "android-app") {
    await run(suite, [process.execPath, "test/android/app.ts", "--serial", values.serial!, "--engine", values.engine!]);
  } else if (suite === "conformance") {
    await run(suite, [process.execPath, "test/conformance/run.ts", "--engine", values.engine!, ...(values.filter ? ["--filter", values.filter] : [])]);
  } else if (suite === "web-platform") {
    await run(suite, [process.execPath, "test/web-platform/run.ts", "--engine", values.engine!, ...(values.filter ? ["--filter", values.filter] : [])]);
  } else if (suite === "leave-out") {
    if (await run("leave-out-apps", [process.execPath, "test/leave-out/prepare.ts"]))
      await run(suite, ["cargo", "test", "--profile", values.profile!, "-p", "ink-test", "--features", "leave-out", "--test", "leave_out", ...(values.filter ? [values.filter] : [])]);
  } else if (suite === "visual") {
    await run(suite, [process.execPath, "test/visual/run.ts", "--serial", values.serial!]);
  } else if (suite === "audio" || prepared) {
    const targets = suite === "runtime" ? ["runtime", "intl", "split_web", "data"] : suite === "scene" ? ["scene", "navigation", "images"] : suite === "packages" ? ["packages", "longevity"] : [suite];
    await run(suite, ["cargo", "test", "--no-fail-fast", "--profile", values.profile!, "-p", "ink-test", ...targets.flatMap(target => ["--test", target]), ...(values.filter ? [values.filter] : [])]);
  }
}
await writeFile(resolve(output, "result.json"), JSON.stringify({ ...report, failures, completedAt: new Date().toISOString() }, null, 2) + "\n");
if (!values.filter) {
  // Files may have changed during a long run, and then nothing says which of them a suite read.
  const hashes = await hashSources();
  await mkdir(passes, { recursive: true });
  for (const { name, exitCode } of report.commands) {
    const pass = passOf(name, sourceHashes);
    if (exitCode === 0 && suites.includes(name) && pass === passOf(name, hashes)) await writeFile(pass, "");
  }
}
console.log(failures.length ? `\nFailed: ${failures.join(", ")}. Evidence: ${output}` : "\nAll selected suites passed.");
process.exitCode = failures.length ? 1 : 0;
