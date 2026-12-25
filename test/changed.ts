// Which suites the changes of a branch can break, for `bun run test changed`.
import { resolve } from "node:path";

type Git = (...args: string[]) => string;

// What `ink-compiler` is built from, and what the native test crate links.
const compiler = ["crates/ink-compiler/", "crates/ink-core/", "crates/ink-error/", "crates/ink-font/", "crates/ink-protocol/", "crates/ink-runtime/", "assets/fonts/", "assets/icons/"];
const native = [...compiler, "crates/ink-audio/", "crates/ink-data/", "crates/ink-renderer-vulkan/", "test/native/"];

/** The files and directories that each suite reads. A file which nothing here names belongs to every suite. */
const inputs: Record<string, string[]> = {
  unit: ["crates/", "platform/", "assets/fonts/", "assets/icons/", "examples/counter/", "packages/background/", "packages/ink/", "packages/network/", "packages/overlays/", "scripts/install.sh", "test/unit/"],
  compiler: [...compiler, "crates/ink-cli/src/symbols.ts", "crates/ink-cli/src/trace.ts", "packages/", "examples/light-template/", "test/compiler/", "test/native/machine-code.ts", "test/native/program.ts"],
  sdk: ["packages/", "platform/web/", "scripts/push-server.ts", "tools/oxlint/", "oxlint.config.mjs", "test/sdk/"],
  // Cargo builds every program of the test crate for its first suite.
  runtime: [...native, "packages/ink/", "packages/network/", "packages/store/", "test/fixtures/runtime/", "test/performance/", "test/conformance/runner.rs", "test/web-platform/runner.rs"],
  scene: [...native, "packages/ink/", "packages/network/", "packages/store/", "platform/web/", "test/fixtures/scene/"],
  audio: ["crates/ink-audio/", "crates/ink-core/", "test/native/"],
  packages: [...native, "packages/ink/", "packages/network/", "packages/store/", "test/packages/"],
  "leave-out": [...native, "packages/ink/", "test/leave-out/"],
  "web-platform": [...native, "packages/ink/", "packages/network/", "test/web-platform/"],
};

/** Suites that take minutes or a device, which are named but not run. */
const others: Record<string, string[]> = {
  conformance: ["crates/ink-runtime/", "test/conformance/", "test/native/"],
  android: ["platform/android/", "test/android/", "test/fixtures/android/"],
  "android-app": ["crates/", "packages/", "platform/android/", "examples/light-template/", "test/android/", "test/fixtures/android-app/"],
};

const all = { ...inputs, ...others };

/** Files that no suite reads. Rust includes some of the Markdown in `crates`. */
const unread = [
  /^(docs|\.github|assets\/(images|licenses))\//, /^test\/(random|visual)\//, /^test\/fixtures\/performance\//,
  /^scripts\/(?!install\.sh|push-server\.ts)/, /^(?!crates\/).*\.md$/, /^(LICENSE|t3\.json|\.gitignore)$/,
];

const reads = (paths: string[], file: string) => paths.some(path => path.endsWith("/") ? file.startsWith(path) : file === path);

function suitesOf(file: string): string[] {
  if (unread.some(pattern => pattern.test(file))) return [];
  const suites = Object.keys(all).filter(suite => reads(all[suite], file));
  return suites.length ? suites : Object.keys(all);
}

/** The suites to run for some files, and those which they may break too. */
export function affected(files: string[]) {
  const found = new Set(files.flatMap(suitesOf));
  return {
    suites: Object.keys(inputs).filter(suite => found.has(suite)),
    others: Object.keys(others).filter(suite => found.has(suite)),
  };
}

/** What a suite reads, as one hash, from the hash of each file. */
export function inputHash(suite: string, hashes: Record<string, string>) {
  const hash = new Bun.CryptoHasher("sha256");
  for (const file of Object.keys(hashes).sort()) if (suitesOf(file).includes(suite)) hash.update(`${file}\0${hashes[file]}\0`);
  return hash.digest("hex");
}

/** The files that differ from where the branch started, committed or not. */
export function changedFiles(git: Git, root: string, ref?: string) {
  const attempt = (...args: string[]) => { try { return git(...args).trim(); } catch { return ""; } };
  // Agents branch from what the main checkout has, which may not be pushed.
  const [, checkout, head] = git("worktree", "list", "--porcelain").match(/^worktree (.+)\nHEAD (\w+)/)!;
  const refs = ref ? [ref] : [resolve(checkout) === resolve(root) ? "@{upstream}" : head, "origin/main"];
  const [base] = refs.map(ref => attempt("merge-base", "HEAD", ref)).filter(Boolean)
    .map(commit => ({ commit, ahead: Number(git("rev-list", "--count", `${commit}..HEAD`)) }))
    .sort((a, b) => a.ahead - b.ahead);
  if (!base) throw new Error(`The branch shares no commit with ${refs.join(" or ")}. Name another with --base.`);
  const list = (...args: string[]) => git(...args).split("\0").filter(Boolean);
  const files = [...list("diff", "--name-only", "--no-renames", "-z", base.commit), ...list("ls-files", "--others", "--exclude-standard", "-z")];
  return { base: base.commit, files: [...new Set(files)] };
}
