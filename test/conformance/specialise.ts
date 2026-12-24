// Checks that the slice of test262 in `slice.ts` does the same after `specialise`, which leaves out of a
// program what its own calls show can never happen. Both run in Bun, because the pass turns JavaScript
// into JavaScript, so this only runs the tests that Bun itself passes.
// Usage: bun test/conformance/specialise.ts [--filter TEXT] [--jobs N]
import vm from "node:vm";
import { parseArgs } from "node:util";
import { specialise } from "../../crates/ink-runtime/native/specialise";
import { processors, withTurn } from "../turns";
import { load, select, type Test } from "./load";

const { values } = parseArgs({
  options: {
    filter: { type: "string" },
    jobs: { type: "string", default: String(processors) },
    // Runs one test in every `jobs`, starting at this one.
    part: { type: "string" },
  },
});
const jobs = Number(values.jobs);

/** Tests that need what no app has: variables of the whole program, which a module does not make, or source at run time. */
const excluded = [
  /^test\/language\/global-code\//,
  /^test\/language\/statements\/variable\/S12\.2_A(9|11)\.js$/,
  /^test\/built-ins\/Array\/from\/(elements-deleted-after|source-array-boundary)\.js$/,
  /^test\/built-ins\/Function\/S15\.3_A3_T[2-6]\.js$/,
  /^test\/built-ins\/Object\/defineProperty\/15\.2\.3\.6-4-625gs\.js$/,
  /^test\/built-ins\/String\/S15\.5\.1\.1_A1_T9\.js$/,
  /^test\/built-ins\/Function\/15\.3\.5\.4_2-13gs\.js$/,
  /^test\/language\/expressions\/optional-chaining\/eval-optional-call\.js$/,
];

// Leaving out a part of a function that is shown as text is no difference.
const setUp = `Function.prototype.toString = { toString() { return "function"; } }.toString;
Object.defineProperty(Function.prototype, "toString", { enumerable: false });`;

async function run(script: string, { async, negative }: Test): Promise<string> {
  const posted: string[] = [];
  const context = vm.createContext({ __inkPost: (message: string) => { posted.push(message); } });
  vm.runInContext(setUp, context);
  try {
    vm.runInContext(`"use strict";\n${script}`, context, { timeout: 2000 });
  } catch (error) {
    const name = (error as Error)?.constructor?.name;
    if (negative) return name === negative ? "pass" : `throws ${name}`;
    try { return `throws ${error}`; } catch { return `throws ${name}`; }
  }
  if (negative) return "throws nothing";
  for (let wait = 0; async && !posted.length && wait < 40; wait++) await Bun.sleep(wait < 5 ? 0 : 5);
  return posted[0] === (async ? "Test262:AsyncTestComplete" : "test262:end") ? "pass" : posted[0] ?? "never ends";
}

if (values.part === undefined) {
  const parts = Array.from({ length: jobs }, (_, part) => withTurn(async () => {
    const child = Bun.spawn(
      [process.execPath, import.meta.path, "--part", String(part), "--jobs", String(jobs), ...values.filter ? ["--filter", values.filter] : []],
      { stdout: "pipe", stderr: "inherit" });
    return { stdout: await new Response(child.stdout).text(), code: await child.exited };
  }));
  let ran = 0, failed = 0;
  for (const part of parts) {
    const { stdout, code } = await part;
    const lines = stdout.trimEnd().split("\n"), [tests, failures] = lines.pop()!.split(" ").map(Number);
    if (code || Number.isNaN(tests)) throw new Error("A part of the tests did not run to its end.");
    for (const line of lines) console.log(line);
    ran += tests;
    failed += failures;
  }
  if (!ran) throw new Error("No tests selected.");
  console.log(`\n${ran - failed} pass\n${failed} fail`);
  process.exit(failed ? 1 : 0);
}

// Some tests leave a promise that nothing handles.
process.on("unhandledRejection", () => {});
let ran = 0, failed = 0;
for (const path of (await select(values.filter)).filter((_, index) => index % jobs === Number(values.part))) {
  const test = await load(path);
  if (!test || excluded.some(pattern => pattern.test(test.path)) || await run(test.script, test) !== "pass") continue;
  ran++;
  let outcome: string;
  try { outcome = await run(specialise(test.script, { modules: new Set(), own: () => false }).text, test); } catch (error) {
    // Ink's parser does not read all that Bun does. An app that has such code is not built.
    if (error instanceof SyntaxError) { ran--; continue; }
    outcome = `stops the pass: ${error}`;
  }
  if (outcome === "pass") continue;
  failed++;
  console.log(`FAIL ${test.path}\n    ${outcome.slice(0, 300)}`);
}
console.log(`${ran} ${failed}`);
process.exit();
