import { expect, test } from "bun:test";
import { mkdtemp, rm, writeFile } from "node:fs/promises";
import { tmpdir } from "node:os";
import { join, resolve } from "node:path";

const repository = resolve(import.meta.dir, "../..");

/** The script that a release makes of its app and worker, as `ink-compiler` asks for it. */
async function link(sources: Record<string, string>): Promise<string> {
  // Any app of the repository gives the bundler its dependencies.
  const root = join(repository, "examples/counter"), directory = await mkdtemp(join(tmpdir(), "ink-entries-"));
  try {
    for (const [name, source] of Object.entries(sources)) await writeFile(join(directory, name), source);
    const entries = JSON.stringify({ app: join(directory, "app.ts"), worker: join(directory, "worker.ts") }), output = join(directory, "linked");
    const { exitCode, stderr } = Bun.spawnSync([process.execPath, join(repository, "crates/ink-compiler/src/bundle-javascript.js"), root, entries, output, "program"], { cwd: root, stderr: "pipe" });
    expect(exitCode, stderr.toString()).toBe(0);
    return await Bun.file(join(output, "program.js")).text();
  } finally { await rm(directory, { recursive: true }); }
}

test("a program leaves out what none of its entries can make happen", async () => {
  const text = await link({
    "shared.ts": `
      export function describe(kind: string, urgent?: boolean) {
        if (urgent) return "asked by nobody";
        if (kind === "app") return "asked by the app";
        if (kind === "worker") return "asked by the worker";
        return "asked for another kind";
      }`,
    "app.ts": `import { describe } from "./shared"; __inkPost(describe("app"));`,
    "worker.ts": `import { describe } from "./shared"; __inkPost(describe("worker"));`,
  });
  expect(text).toContain("asked by the app");
  expect(text).toContain("asked by the worker");
  expect(text).not.toContain("asked by nobody");
}, 60_000);
