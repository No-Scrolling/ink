import { expect, test } from "bun:test";
import { mkdtemp, rm, writeFile } from "node:fs/promises";
import { tmpdir } from "node:os";
import { resolve } from "node:path";
import { programCompiler, programFlags } from "../native/program";

const repository = resolve(import.meta.dir, "../..");

// Leaves pointers to dead objects on the stack, makes others where the objects those held were, and then
// covers the old pointers with the frames of deeper calls.
const source = `
function rare(i) {
  const a = i + 1, b = { b: i }, c = [i], d = i * 2, e = { e: b }, f = "f" + i, g = [b, c], h = { h: g }, k = i + 0.5;
  return () => [a, b, c, d, e, f, g, h, k, i].length;
}
function deep(n, i) {
  const kept = rare(i), list = [kept, n];
  return n ? deep(n - 1, i + 1) + list.length : kept();
}
function wide(n) {
  try {
    const x = { n }, y = [x, x, x, x], z = { ...x, y };
    if (n) return wide(n - 1) + y.length;
    let total = 0;
    for (const each of y) for (const other of y) total += each.n + other.n + Object.keys(z).length;
    for (let i = 0; i < 60; i++) total += [i, i].length;
    return total;
  } finally { n++; }
}
function shallow(count) {
  let total = 0;
  for (let i = 0; i < count; i++) {
    total += { i, j: i }.j;
    if (i % 5 === 0) total += [i, i, i].length;
    if (i % 7 === 0) total += ("x" + i + "y" + i + "z").length;
  }
  return total;
}
async function wait(i) {
  const kept = rare(i), more = { kept, i };
  await null;
  const list = [more, kept, more];
  await i;
  return list.length + kept();
}
(async () => {
  let total = 0;
  for (let i = 0; i < 60; i++) {
    total += deep(12, i) + shallow(400) + wide(12);
    if (i % 3 === 0) total += await wait(i);
    if (i % 10 === 0) total += (await Promise.all([wait(1), wait(2), wait(3)])).length;
  }
  post(String(total));
})();
`;

test.skipIf(process.arch !== "arm64")("collecting often neither loses nor revives objects", async () => {
  const output = await mkdtemp(resolve(tmpdir(), "ink-collector-"));
  const run = (command: string[]) => {
    const { exitCode, signalCode, stdout, stderr } = Bun.spawnSync(command, { stdout: "pipe", stderr: "pipe" });
    return { ended: signalCode ?? exitCode, stdout: stdout.toString(), stderr: stderr.toString() };
  };
  try {
    await writeFile(`${output}/app.js`, source.replace("post(", "__inkPost("));
    expect(run([process.execPath, programCompiler, `${output}/app.js`, `${output}/app.c`, "test"]).stderr).toBe("");
    // Builds that collect this often also check each pointer they follow.
    const built = run(["cc", "-w", "-O1", "-DCOLLECT_EVERY=7", ...programFlags, `-I${repository}/crates/ink-runtime/program`, "-o", `${output}/app`, `${import.meta.dir}/native-host.c`, `${output}/app.c`, "-lm"]);
    expect(built.stderr).toBe("");
    const expected = await new Promise<string>(post => new Function("post", source)(post));
    const { ended, stdout } = run([`${output}/app`]);
    expect(ended).toBe(0);
    expect(stdout).toContain(expected);
  } finally { await rm(output, { recursive: true, force: true }); }
}, 60_000);
