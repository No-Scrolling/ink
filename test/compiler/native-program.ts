import { expect } from "bun:test";
import { mkdtemp, rm, writeFile } from "node:fs/promises";
import { tmpdir } from "node:os";
import { resolve } from "node:path";
import { compileC } from "../native/machine-code";
import { checkedEnvironment, minute, programCompiler, programFlags } from "../native/program";

export { minute };

const repository = resolve(import.meta.dir, "../..");

function run(command: string[], env = process.env) {
  const { exitCode, signalCode, stdout, stderr, resourceUsage } = Bun.spawnSync(command, { stdout: "pipe", stderr: "pipe", timeout: minute - 10_000, env });
  return { ended: signalCode ?? exitCode, stdout: stdout.toString(), stderr: stderr.toString(), memory: resourceUsage.maxRSS };
}

/** Compiles a script that gives its answer to `post`, and expects the answer which Bun gives. See `expectPosts`. */
export async function expectSameAsBun(source: string, flags: string[] = []) {
  return expectPosts(source, await new Promise<string>(post => new Function("post", source)(post)), flags);
}

/**
 * Compiles a script that gives its answer to `post`. Returns how many bytes of memory the script came to use.
 * `options` go to native-host.c. Builds with `-DCOLLECT_EVERY` collect that often, and also check each pointer they follow.
 */
export async function expectPosts(source: string, expected: string, flags: string[] = [], options: string[] = []) {
  const output = await mkdtemp(resolve(tmpdir(), "ink-program-"));
  try {
    await writeFile(`${output}/app.js`, source.replaceAll("post(", "__inkPost("));
    expect(run([process.execPath, programCompiler, `${output}/app.js`, `${output}/app.c`, "test"]).stderr).toBe("");
    const header = `${repository}/crates/ink-runtime/program/ink_program.h`;
    expect(await compileC([`${import.meta.dir}/native-host.c`, `${output}/app.c`], `${output}/app`, ["-w", "-O1", ...flags, ...programFlags], header)).toBe("");
    const { ended, stdout, stderr, memory } = run([`${output}/app`, ...options], checkedEnvironment());
    // AddressSanitizer says once that a program has stacks of its own, which it is told about in other ways.
    expect(stderr.replace(/==\d+==WARNING: ASan is ignoring requested __asan_handle_no_return.*\n(?:False|For) .*\n(?:For .*\n)?/, "")).toBe("");
    expect(ended).toBe(0);
    expect(stdout).toContain(expected);
    return memory;
  } finally { await rm(output, { recursive: true, force: true }); }
}
