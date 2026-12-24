// Runs random programs on QuickJS, or with `--wide` on Bun, and on the compiled engine and shrinks the ones which differ.
// Usage: bun test/random/run.ts [--wide|--specialised [--reference PROGRAM]] [--seconds N | --programs N] [--seed N] [--jobs N] [--release] [--collect] [--print]
import { parseArgs } from "node:util";
import { mkdir, readFile, rm, writeFile } from "node:fs/promises";
import { join, resolve } from "node:path";
import { specialise } from "../../crates/ink-runtime/native/specialise";
import { checkedEnvironment, firstError, programCompiler, programFlags } from "../native/program";
import { withTurn } from "../turns";
import * as narrow from "./generate";
import * as wide from "./wide";
import { Choices, smaller } from "./generate";

const { values } = parseArgs({
  options: {
    seconds: { type: "string", default: "60" },
    programs: { type: "string" },
    seed: { type: "string", default: String(Math.floor(Date.now() / 1000)) },
    jobs: { type: "string", default: "4" },
    failures: { type: "string", default: "5" },
    release: { type: "boolean" },
    collect: { type: "boolean" },
    print: { type: "boolean" },
    wide: { type: "boolean" },
    // Runs the wide programs without the compiled engine, before and after `specialise.ts`.
    specialised: { type: "boolean" },
    // What runs the wide programs to compare with, such as `node`.
    reference: { type: "string", default: process.execPath },
  },
});
if (values.specialised) values.wide = true;
const { program, script } = values.wide ? wide : narrow;
// QuickJS does not have all that the wide programs use, and does some of it wrong.
const reference = values.wide ? "Reference" : "QuickJS";
const whole = (name: "seconds" | "seed" | "jobs" | "failures" | "programs") => {
  const value = Number(values[name] ?? Infinity);
  if (!(value > 0) || (values[name] && !Number.isInteger(value))) throw new Error(`--${name} must be a positive number.`);
  return value;
};
const seconds = values.programs ? Infinity : whole("seconds");
const most = whole("programs"), seed = whole("seed"), jobs = whole("jobs"), enough = whole("failures");

const root = resolve(import.meta.dir, "../..");
const output = resolve(root, "target/random");
const work = join(output, `work-${process.pid}`);
const runner = process.env.INK_TEST_RUNNER ?? resolve(root, "target/ink-dev/ink-conformance");
// Programs share a build, because the parts of the engine they use take most of its time.
const batchSize = values.specialised ? 3 : 30;
const flags = values.release || values.collect
  ? ["-Os", "-mllvm", "-inline-threshold=10", "-fvisibility=hidden", "-fno-unwind-tables", "-fno-asynchronous-unwind-tables", "-mno-outline", "-fno-ident"]
  : ["-O0"];
// Frees whatever the collector cannot see soon after it is made.
if (values.collect) flags.push("-DCOLLECT_EVERY=61");

if (values.print) {
  console.log(script([{ id: "random", source: program(new Choices(seed), "random") }]));
  process.exit();
}

type Case = { seed: number; choices: number[] };
/** What each program logged, or why the script gave no answer. */
type Result = string[][] | string;

const transpiler = new Bun.Transpiler({ loader: "ts", target: "browser" });
const withoutTypes = (text: string) => values.wide ? text : transpiler.transformSync(text);
const sourceOf = (item: Case, id: string) => program(new Choices(0, item.choices), id);

const environment = checkedEnvironment();
async function spawn(argv: string[], timeout: number, env?: typeof environment) {
  const child = Bun.spawn(argv, { stdout: "pipe", stderr: "pipe", timeout, killSignal: "SIGKILL", env });
  const [stdout, stderr] = await Promise.all([new Response(child.stdout).text(), new Response(child.stderr).text(), child.exited]);
  return { stdout, stderr, code: child.exitCode, signal: child.signalCode };
}

async function execute(argv: string[]): Promise<Result> {
  const result = await spawn(argv[0] === "reference" ? [values.reference!, argv[1]] : [runner, ...argv], process.env.INK_CHECK ? 120_000 : 20_000, argv[0] === "compiled" ? environment : undefined);
  if (result.signal === "SIGKILL") return "timed out";
  if (result.code !== 0) return `crashed: ${result.signal ?? `exit ${result.code}`} ${firstError(result.stderr)}`;
  const [kind, ...text] = result.stdout.split("\t");
  return kind === "message" ? JSON.parse(text.join("\t")) : `${kind}: ${text.join("\t")}`;
}

let builds = 0;
const runBoth = (cases: Case[]) => withTurn(() => buildAndRun(cases));

async function buildAndRun(cases: Case[]): Promise<{ expected: Result; actual: Result }> {
  const directory = join(work, String(builds++));
  await mkdir(directory, { recursive: true });
  const file = (extension: string) => join(directory, `random.${extension}`);
  try {
    // Bun can write a getter wrongly when it takes types out, so programs without types stay as they are.
    const text = withoutTypes(script(cases.map((item, index) => ({ id: `t${index}`, source: sourceOf(item, `t${index}`) }))));
    await writeFile(file("js"), text);
    // Bun would change the text of a module before it runs it.
    const toRun = (text: string) => `globalThis.__inkPost = text => process.stdout.write("message\\t" + text, () => process.exit());\nprocess.on("unhandledRejection", () => {});\nnew Function(${JSON.stringify(`"use strict";${text}`)})();`;
    const compile = async (): Promise<Result> => {
      let specialised: string;
      try { specialised = specialise(text, { modules: new Set(), own: () => false }).text; }
      catch (error) { return `specialise: ${String(error)}`; }
      if (values.specialised) {
        await writeFile(file("release.mjs"), toRun(specialised));
        return execute(["reference", file("release.mjs")]);
      }
      await writeFile(file("release.js"), specialised);
      for (const [step, argv] of [
        ["compiler", [process.execPath, programCompiler, file("release.js"), file("c"), "random"]],
        ["C compiler", ["/usr/bin/cc", ...programFlags, ...flags, "-w", "-fPIC", "-ffp-contract=off", "-shared", file("c"), "-o", file("dylib"), "-lm"]],
      ] as const) {
        const result = await spawn([...argv], 300_000);
        if (result.code !== 0) return `${step}: ${result.stderr.trim().split("\n").find(line => /error/i.test(line)) ?? result.signal}`;
      }
      return execute(["compiled", file("dylib"), "random"]);
    };
    if (values.wide) await writeFile(file("mjs"), toRun(text));
    const [expected, actual] = await Promise.all([execute(values.wide ? ["reference", file("mjs")] : ["quickjs", file("js")]), compile()]);
    return { expected, actual };
  } finally {
    await rm(directory, { recursive: true, force: true });
  }
}

/** The cases whose programs differ. A build which fails as a whole is split until its cause is alone. */
async function differing(cases: Case[]): Promise<Case[]> {
  const { expected, actual } = await runBoth(cases);
  if (typeof expected === "string" || typeof actual === "string") {
    if (expected === actual && typeof expected === "string" && cases.length === 1) return [];
    if (cases.length === 1) return cases;
    const middle = cases.length >> 1;
    return (await Promise.all([differing(cases.slice(0, middle)), differing(cases.slice(middle))])).flat();
  }
  return cases.filter((_, index) => expected[index]?.join("\n") !== actual[index]?.join("\n"));
}

/** What went wrong, without the details that change while a program shrinks. */
function symptom({ expected, actual }: { expected: Result; actual: Result }): string | undefined {
  if (typeof actual === "string") return actual === expected ? undefined : actual.replace(/\d+/g, "N").slice(0, 80);
  if (typeof expected === "string") return `${reference} ${expected.slice(0, 80)}`;
  if (expected[0].join("\n") === actual[0].join("\n")) return undefined;
  return "output";
}

async function shrink(item: Case) {
  let best = item, found = await runBoth([best]);
  const wanted = symptom(found);
  // A program can depend on what shares its build.
  if (!wanted) return undefined;
  const deadline = Date.now() + 120_000;
  const seen = new Set([sourceOf(best, "t0")]);
  for (let progress = true; progress && Date.now() < deadline;) {
    progress = false;
    const length = sourceOf(best, "t0").length;
    const candidates: Case[] = [];
    for (const choices of smaller(best.choices)) {
      // The choices a program really makes, so that ones it does not read disappear.
      const made = new Choices(0, choices);
      const source = program(made, "t0");
      if (source.length >= length || seen.has(source)) continue;
      seen.add(source);
      candidates.push({ seed: item.seed, choices: made.made });
    }
    // Several at a time, smallest programs last to be tried first in each round.
    for (let start = 0; start < candidates.length && !progress && Date.now() < deadline; start += jobs) {
      const tried = await Promise.all(candidates.slice(start, start + jobs).map(async candidate => ({ candidate, result: await runBoth([candidate]) })));
      const kept = tried.filter(({ result }) => symptom(result) === wanted)
        .sort((a, b) => sourceOf(a.candidate, "t0").length - sourceOf(b.candidate, "t0").length)[0];
      if (kept) { best = kept.candidate; found = kept.result; progress = true; }
    }
  }
  return { best, ...found };
}

const cargo = process.env.INK_TEST_RUNNER ? undefined : Bun.spawnSync(["cargo", "build", "--quiet", "--profile", "ink-dev", "-p", "ink-test", "--bin", "ink-conformance"],
  { cwd: root, stdout: "inherit", stderr: "inherit" });
if (cargo?.exitCode) throw new Error("Could not build the runner.");
await rm(work, { recursive: true, force: true });
await mkdir(work, { recursive: true });

const started = Date.now();
const failed: Case[] = [];
let next = seed, ran = 0;
console.log(`Seed ${seed}`);
await Promise.all(Array.from({ length: jobs }, async () => {
  while (Date.now() - started < seconds * 1000 && next - seed < most && failed.length < enough) {
    const first = next;
    next += Math.min(batchSize, most - (next - seed));
    const cases = Array.from({ length: next - first }, (_, index) => {
      const choices = new Choices(first + index);
      program(choices, "t0");
      return { seed: first + index, choices: choices.made };
    });
    failed.push(...await differing(cases));
    ran += cases.length;
  }
}));
console.log(`${ran} programs in ${Math.round((Date.now() - started) / 1000)} s, ${failed.length} differ${failed.length ? `: ${failed.map(item => item.seed).join(" ")}` : ""}`);

const body = (source: string) => source.split("\n").slice(1, -2).map(line => line.slice(2)).join("\n");
for (const item of failed.slice(0, enough)) {
  const result = await shrink(item);
  console.log(`\nDIFFERS seed ${item.seed}`);
  if (!result) {
    console.log("  Only together with the other programs of its build.");
    continue;
  }
  const text = (value: Result) => typeof value === "string" ? value : value[0].join("\n");
  const report = `${body(sourceOf(result.best, "t0"))}\n\n// ${reference}:\n${text(result.expected).replace(/^/gm, "//   ")}\n// Compiled:\n${text(result.actual).replace(/^/gm, "//   ")}`;
  await writeFile(join(output, `${item.seed}.ts`), `${report}\n`);
  console.log(report.replace(/^/gm, "  "));
}
await rm(work, { recursive: true, force: true });
console.log(`\n${ran - failed.length} pass\n${failed.length} fail`);
process.exitCode = failed.length ? 1 : 0;
