import { dirname, resolve } from "node:path";
import { copyFile, mkdir, realpath, symlink } from "node:fs/promises";

const arguments_ = Bun.argv.slice(2);
const profileIndex = arguments_.indexOf("--profile");
const profile = profileIndex < 0 ? "ink-dev" : arguments_[profileIndex + 1];
if (!["ink-dev", "release"].includes(profile))
  throw new Error("Expected --profile ink-dev or release");
if (profileIndex >= 0) arguments_.splice(profileIndex, 2);
const suites = arguments_.length ? arguments_ : ["runtime", "scene"];
if (suites.some((suite) => !["runtime", "scene", "performance"].includes(suite)))
  throw new Error("Expected runtime, scene or performance");
const root = resolve(import.meta.dir, "../..");
const fixtures = {
  runtime: ["bridge", "split-web", "foreground"],
  scene: ["native-action", "native-toggle", "live", "lists", "collection", "input", "navigation", "images", "canvas", "gestures"],
  performance: ["react", "list", "rows", "navigation", "conversation", "playback", "automatic", "journeys"],
};
for (const suite of suites) {
  for (const fixture of fixtures[suite as keyof typeof fixtures]) {
    const fixtureRoot = resolve(root, "test/fixtures", suite, fixture);
    const modules = resolve(fixtureRoot, "node_modules");
    const dependencies = [
      ["ink", resolve(root, "packages/ink")],
      ["react", dirname(Bun.resolveSync("react/package.json", resolve(root, "packages/ink")))],
    ];
    if (fixture === "foreground") dependencies.push(["@ink/background", resolve(root, "packages/background")]);
    if (fixture === "split-web") dependencies.push(["@ink/network", resolve(root, "packages/network")]);
    if (fixture === "journeys") dependencies.push(["@ink/store", resolve(root, "packages/store")]);
    for (const [name, target] of dependencies) {
      const link = resolve(modules, name);
      if (await Bun.file(resolve(link, "package.json")).exists()) {
        if ((await realpath(link)) !== (await realpath(target)))
          throw new Error(`Unexpected fixture dependency: ${link}`);
      } else {
        await mkdir(dirname(link), { recursive: true });
        await symlink(target, link);
      }
    }
    if (fixture === "collection") {
      const generate = (length: number) => Array.from({ length }, (_, number) => ({
        id: String(number), number, title: (number % 2 ? "Odd " : "Even ") + number,
      }));
      await Bun.write(resolve(fixtureRoot, ".ink/catalogue.json"), JSON.stringify(generate(100_000)));
      const million = process.env.INK_BENCH_MILLION === "1";
      if (million) await Bun.write(resolve(fixtureRoot, ".ink/million.json"), JSON.stringify(generate(1_000_000)));
      await Bun.write(resolve(fixtureRoot, ".ink/catalogue.inkcollection"), JSON.stringify({
        source: million ? "million.json" : "catalogue.json", key: "id", searchFields: ["title"],
      }));
    }
    const configuration = resolve(fixtureRoot, "ink.toml");
    for (const splitWeb of fixture === "split-web" ? ["0", "1"] : ["0"]) {
      const child = Bun.spawn(
        [
          "cargo",
          "run",
          "--profile",
          profile,
          "-p",
          "ink-compiler",
          "--",
          "compile",
          configuration,
        ],
        {
          cwd: root,
          stdout: "inherit",
          stderr: "inherit",
          env: { ...process.env, INK_SPLIT_WEB: splitWeb },
        },
      );
      const code = await child.exited;
      if (code) process.exit(code);
      if (fixture === "split-web" && splitWeb === "0") {
        const assets = resolve(fixtureRoot, ".ink/android/assets");
        await copyFile(resolve(assets, "app.js"), resolve(assets, "app-inline.js"));
      }
    }
  }
}
