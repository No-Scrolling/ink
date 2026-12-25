import { dirname, resolve } from "node:path";
import { copyFile, mkdir, readdir, realpath, symlink } from "node:fs/promises";
import { processors, withTurn } from "../turns";
import { compileProgram, libraryExtension } from "./program";

const arguments_ = Bun.argv.slice(2);
const profileIndex = arguments_.indexOf("--profile");
const profile = profileIndex < 0 ? "ink-dev" : arguments_[profileIndex + 1];
if (!["ink-dev", "release"].includes(profile))
  throw new Error("Expected --profile ink-dev or release");
if (profileIndex >= 0) arguments_.splice(profileIndex, 2);
const engineIndex = arguments_.indexOf("--engine");
const engine = engineIndex < 0 ? "compiled" : arguments_[engineIndex + 1];
if (!["quickjs", "compiled"].includes(engine))
  throw new Error("Expected --engine compiled or quickjs");
if (engineIndex >= 0) arguments_.splice(engineIndex, 2);
const suites = arguments_.length ? arguments_ : ["runtime", "scene"];
if (suites.some((suite) => !["runtime", "scene", "performance", "packages"].includes(suite)))
  throw new Error("Expected runtime, scene, performance or packages");
const root = resolve(import.meta.dir, "../..");
const fixtures = {
  runtime: ["bridge", "split-web"],
  scene: ["lists", "input", "navigation", "images", "canvas", "gestures", "updates"],
  performance: ["react", "list", "rows", "navigation", "conversation", "playback", "automatic", "journeys"],
  packages: (await readdir(resolve(root, "test/packages/apps"))).filter((name) => !name.startsWith("_")),
};
if (suites.includes("packages")) {
  // Their dependencies stay out of Ink's own workspace and lockfile.
  const code = await Bun.spawn([process.execPath, "install", "--frozen-lockfile", "--ignore-scripts"], {
    cwd: resolve(root, "test/packages"), stdout: "inherit", stderr: "inherit",
  }).exited;
  if (code) process.exit(code);
  await import("../packages/generate");
}
const code = await Bun.spawn(["cargo", "build", "--profile", profile, "-p", "ink-compiler"], {
  cwd: root, stdout: "inherit", stderr: "inherit",
}).exited;
if (code) process.exit(code);
const compiler = resolve(root, "target", profile, "ink-compiler");

/** Does the work on as many items at a time as there are processors, in order. */
async function parallel<T>(items: T[], work: (item: T) => Promise<void>) {
  const queue = items.values();
  await Promise.all(Array.from({ length: processors }, async () => {
    for (const item of queue) await withTurn(() => work(item));
  }));
}

const programs: [string, string][] = [];
await parallel(suites.flatMap((suite) => fixtures[suite as keyof typeof fixtures].map((fixture) => ({ suite, fixture }))), async ({ suite, fixture }) => {
  const fixtureRoot = resolve(root, suite === "packages" ? "test/packages/apps" : `test/fixtures/${suite}`, fixture);
  const modules = resolve(fixtureRoot, "node_modules");
  await mkdir(modules, { recursive: true });
  const dependencies = [
    ["ink", resolve(root, "packages/ink")],
    ["react", dirname(Bun.resolveSync("react/package.json", resolve(root, "packages/ink")))],
  ];
  if (fixture === "split-web") {
    await mkdir(resolve(modules, "@ink"), { recursive: true });
    dependencies.push(["@ink/network", resolve(root, "packages/network")]);
  }
  if (fixture === "journeys") {
    await mkdir(resolve(modules, "@ink"), { recursive: true });
    dependencies.push(["@ink/store", resolve(root, "packages/store")]);
  }
  for (const [name, target] of dependencies) {
    const link = resolve(modules, name);
    if (await Bun.file(resolve(link, "package.json")).exists()) {
      if ((await realpath(link)) !== (await realpath(target)))
        throw new Error(`Unexpected fixture dependency: ${link}`);
    } else await symlink(target, link);
  }
  for (const splitWeb of fixture === "split-web" ? ["0", "1"] : ["0"]) {
    const code = await Bun.spawn([compiler, "compile", resolve(fixtureRoot, "ink.toml")], {
      cwd: root, stdout: "inherit", stderr: "inherit", env: { ...process.env, INK_SPLIT_WEB: splitWeb },
    }).exited;
    if (code) throw new Error(`Could not bundle ${fixtureRoot}`);
    if (fixture === "split-web" && splitWeb === "0") {
      const assets = resolve(fixtureRoot, ".ink/android/assets");
      await copyFile(resolve(assets, "app.js"), resolve(assets, "app-inline.js"));
    }
  }
  if (engine === "compiled") {
    // Compiled apps have no lazy web runtime, so split-web builds its inline bundle.
    const bundle = fixture === "split-web" ? "app-inline.js" : "app.js";
    // Benchmarks save a fixture's assets together, so their program is one of them.
    programs.push([
      resolve(fixtureRoot, ".ink/android/assets", bundle),
      resolve(fixtureRoot, suite === "performance" ? ".ink/android/assets" : ".ink/program", `app.${libraryExtension}`),
    ]);
  }
});
// The largest start first, so that none is left compiling alone at the end.
programs.sort(([a], [b]) => Bun.file(b).size - Bun.file(a).size);
await parallel(programs, (program) => compileProgram(...program));
