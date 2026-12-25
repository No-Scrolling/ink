// Runs the Web Platform Tests in `wpt/` against the web APIs of `@ink/network`, bundled and run as
// an app is, and compares the failures with `expected/`.
// Usage: bun run test web-platform [--engine compiled|quickjs] [--filter TEXT]
//        bun test/web-platform/run.ts [--engine ...] [--filter TEXT] [--jobs N] [--update]
import { parseArgs } from "node:util";
import { mkdir, readFile, realpath, rm, symlink, writeFile } from "node:fs/promises";
import { existsSync } from "node:fs";
import { dirname, join, resolve } from "node:path";
import { compileProgram, libraryExtension } from "../native/program";
import { withTurn } from "../turns";

const { values } = parseArgs({
  options: {
    engine: { type: "string", default: "compiled" },
    filter: { type: "string" },
    update: { type: "boolean" },
    jobs: { type: "string", default: "4" },
  },
});
const engine = values.engine!;
if (engine !== "quickjs" && engine !== "compiled") throw new Error("Engine must be quickjs or compiled.");
const jobs = Number(values.jobs);
if (!Number.isInteger(jobs) || jobs < 1) throw new Error("--jobs must be a positive number.");

const root = resolve(import.meta.dir, "../..");
const wpt = join(import.meta.dir, "wpt");
const output = resolve(root, ".test-output/web-platform");
const app = join(output, engine);
const runner = resolve(root, "target/ink-dev/ink-web-platform");

const files = [
  ...new Bun.Glob("{url,streams}/**/*.{any,window}.js").scanSync({ cwd: wpt }),
  "../percent-encoding.any.js",
  "../reachability.any.js",
  "../url-conversions.any.js",
].filter(file => !values.filter || file.includes(values.filter)).sort();
if (!files.length) throw new Error("No tests selected.");

async function prepare() {
  await rm(app, { recursive: true, force: true });
  await mkdir(join(app, "node_modules/@ink"), { recursive: true });
  for (const [name, target] of [
    ["ink", resolve(root, "packages/ink")],
    ["@ink/network", resolve(root, "packages/network")],
    ["react", dirname(Bun.resolveSync("react/package.json", resolve(root, "packages/ink")))],
  ]) await symlink(await realpath(target), join(app, "node_modules", name));
  await writeFile(join(app, "package.json"), JSON.stringify({ dependencies: { ink: `file:${resolve(root, "packages/ink")}` } }));
  await writeFile(join(app, "tsconfig.json"), "{}");
}

async function spawn(argv: string[], cwd: string, timeout: number) {
  const child = Bun.spawn(argv, { cwd, stdout: "pipe", stderr: "pipe", timeout, killSignal: "SIGKILL" });
  const [stdout, stderr, code] = await Promise.all([new Response(child.stdout).text(), new Response(child.stderr).text(), child.exited]);
  return { stdout, stderr, code };
}

/** The bundle of one test file: the data it loads, the harness, then the scripts it includes and itself. */
async function bundle(file: string, id: string) {
  // Some tests use what Ink does not have, which stops the build of an app but not of a package.
  const directory = join(app, "node_modules", id);
  await mkdir(directory);
  const source = await readFile(join(wpt, file), "utf8");
  const scripts: string[] = [];
  for (const [, include] of source.matchAll(/^\/\/ META: script=(\S+)$/gm)) {
    // The subset helpers choose variants, and every variant runs here.
    if (include.startsWith("/common/")) continue;
    scripts.push(await readFile(resolve(wpt, dirname(file), include), "utf8"));
  }
  scripts.push(source);
  let code = scripts.join("\n");
  // Some helpers are shared through the global object.
  const shared = [...new Set([...code.matchAll(/^\s*self\.(\w+) =/gm)].map(match => match[1]))]
    .filter(name => !new RegExp(`\\b(function\\*?|const|let|var|class) ${name}\\b`).test(code));
  if (shared.length) code = code.replace(source, () => `const { ${shared.join(", ")} } = self;\n${source}`);

  const data: Record<string, string> = {};
  for (const [, name] of source.matchAll(/["'`]resources\/([\w-]+\.json)["'`]/g)) {
    data[name] = await readFile(join(wpt, "url/resources", name), "utf8");
  }
  if (Object.keys(data).length) {
    code = `const fetch = name => name.startsWith("resources/") ? fetch_json(name.slice(10)) : globalThis.fetch(name);\n${code}`;
  }
  await writeFile(join(directory, "data.js"), `globalThis.__wptData = ${JSON.stringify(data)};\n`);
  await writeFile(join(directory, "case.js"), code);
  await writeFile(join(directory, "entry.js"), [
    `import "@ink/network";`,
    `import "./data.js";`,
    `import { finish } from ${JSON.stringify(join(import.meta.dir, "harness.js"))};`,
    `import "./case.js";`,
    `finish();`,
    "",
  ].join("\n"));
  const script = join(directory, "app.js");
  const built = await spawn([process.execPath, "--no-env-file", resolve(root, "crates/ink-compiler/src/bundle-javascript.js"),
    app, join(directory, "entry.js"), script, "native"], app, 120_000);
  if (built.code) throw new Error(`could not bundle: ${built.stderr || built.stdout}`);
  return script;
}

async function execute(file: string, id: string) {
  const failures: { name: string; error: string }[] = [];
  let total = 0;
  try {
    let script = await bundle(file, id);
    if (engine === "compiled") {
      const library = script.replace(/js$/, libraryExtension);
      await compileProgram(script, library);
      script = library;
    }
    const result = await spawn([runner, engine, script], app, 180_000);
    const reports = result.stdout.split("\n").filter(Boolean).map(line => JSON.parse(line));
    for (const report of reports) {
      if (report.done !== undefined) total = report.done;
      else failures.push(report);
    }
    if (result.code !== 0) failures.push({ name: "(file)", error: result.stderr.trim().split("\n")[0] || "crashed" });
  } catch (error) {
    failures.push({ name: "(file)", error: String(error).split("\n")[0] });
  }
  console.log(`${file.padEnd(60)} ${total - failures.length}/${total}`);
  return { file, total, failures };
}

const cargo = Bun.spawnSync(["cargo", "build", "--quiet", "--profile", "ink-dev", "-p", "ink-test", "--bin", "ink-web-platform"],
  { cwd: root, stdout: "inherit", stderr: "inherit" });
if (cargo.exitCode) throw new Error("Could not build the web platform runner.");
await prepare();

const results: Awaited<ReturnType<typeof execute>>[] = [];
let next = 0;
await Promise.all(Array.from({ length: jobs }, async () => {
  while (next < files.length) {
    const index = next++;
    results[index] = await withTurn(() => execute(files[index], String(index)));
  }
}));
await writeFile(join(output, `${engine}.json`), JSON.stringify(results, null, 1) + "\n");

// A failure is listed by its file and test, under a `#` line which gives the reason.
// Release bundles rename classes, which some test names repeat.
const key = (file: string, name: string) =>
  `${file} | ${name.replace(/[\r\n]/g, " ").replace(/^[\w$]{1,3}(?=: subclassing)/, "<strategy>")}`;
const failed = new Set(results.flatMap(result => result.failures.map(failure => key(result.file, failure.name))));
const expectedFile = join(import.meta.dir, "expected", `${engine}.txt`);
const groups: { reason: string; keys: string[] }[] = [];
if (existsSync(expectedFile)) {
  for (const line of (await readFile(expectedFile, "utf8")).split("\n")) {
    if (line.startsWith("# ")) groups.push({ reason: line.slice(2), keys: [] });
    else if (line) groups.at(-1)!.keys.push(line);
  }
}
const expected = new Set(groups.flatMap(group => group.keys));
const selected = new Set(files);
const unexpectedFailures = [...failed].filter(failure => !expected.has(failure));
const unexpectedPasses = [...expected].filter(failure => selected.has(failure.split(" | ")[0]) && !failed.has(failure));

if (values.update) {
  for (const group of groups) group.keys = group.keys.filter(failure => !unexpectedPasses.includes(failure));
  if (unexpectedFailures.length) {
    let unsorted = groups.find(group => group.reason === "Unsorted");
    if (!unsorted) groups.push(unsorted = { reason: "Unsorted", keys: [] });
    unsorted.keys = [...unsorted.keys, ...unexpectedFailures].sort();
  }
  await mkdir(dirname(expectedFile), { recursive: true });
  await writeFile(expectedFile, groups.filter(group => group.keys.length).map(group => `# ${group.reason}\n${group.keys.join("\n")}\n`).join("\n"));
} else {
  for (const result of results) {
    for (const failure of result.failures) {
      if (unexpectedFailures.includes(key(result.file, failure.name))) console.log(`FAIL ${key(result.file, failure.name)}\n    ${failure.error}`);
    }
  }
  for (const failure of unexpectedPasses) console.log(`PASSES, but listed in expected/${engine}.txt: ${failure}`);
}

const total = results.reduce((sum, result) => sum + result.total, 0);
const failures = results.reduce((sum, result) => sum + result.failures.length, 0);
const unexpected = values.update ? 0 : unexpectedFailures.length + unexpectedPasses.length;
console.log(`\n${total - failures} of ${total} tests pass on ${engine} (${failures} fail)`);
console.log(`${total - unexpected} pass\n${unexpected} fail`);
process.exitCode = unexpected ? 1 : 0;
