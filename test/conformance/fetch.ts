// Fetches the pinned test262 commit into `test262/`, which Git ignores.
// Usage: bun test/conformance/fetch.ts
import { resolve } from "node:path";
import { existsSync } from "node:fs";
import { commit } from "./slice";

export const checkout = resolve(import.meta.dir, "test262");

function git(...args: string[]) {
  const result = Bun.spawnSync(["git", "-C", checkout, ...args], { stdout: "pipe", stderr: "inherit" });
  if (result.exitCode) throw new Error(`git ${args[0]} failed`);
  return result.stdout.toString().trim();
}

export function fetched() {
  return existsSync(resolve(checkout, ".git")) && git("rev-parse", "HEAD") === commit;
}

if (import.meta.main && !fetched()) {
  if (!existsSync(resolve(checkout, ".git"))) {
    const result = Bun.spawnSync(["git", "init", "--quiet", checkout], { stderr: "inherit" });
    if (result.exitCode) throw new Error("git init failed");
  }
  git("fetch", "--depth", "1", "https://github.com/tc39/test262", commit);
  git("checkout", "--quiet", "--detach", commit);
}
