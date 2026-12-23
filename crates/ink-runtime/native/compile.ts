// Compiles JavaScript bundles to one C file exporting `ink_program_<name>`.
// Usage: bun compile.ts <app.js> <output.c> <name> [worker=<bundle.js>] [overlay=<bundle.js>]
import fs from "node:fs";
import path from "node:path";
import parse from "../../../vendor/porffor/compiler/parser/index.js";
import { Library } from "./library.ts";
import { link } from "./link.ts";
import { lower } from "./lower.ts";
import { resolve } from "./scope.ts";

const [input, output, name, ...others] = process.argv.slice(2);
const bundles = [input, ...["worker", "overlay"].map(entry => others.find(other => other.startsWith(`${entry}=`))?.slice(entry.length + 1))];
if (!name || !/^[A-Za-z][A-Za-z0-9_]{0,10}$/.test(name) || others.length !== bundles.slice(1).filter(Boolean).length) {
  console.error("usage: bun compile.ts <app.js> <output.c> <name> [worker=<bundle.js>] [overlay=<bundle.js>]\n<name> is a C identifier part of at most 11 characters");
  process.exit(2);
}

const directory = import.meta.dirname, started = performance.now();
const { text, places, entries, mask } = link(input, bundles);
const names = resolve(parse(text, {}), places);
const library = new Library(path.join(directory, "runtime"));
for (const [global, uses] of names.undeclared) if (uses.some(use => use.write)) library.replaced.add(global);
const program = lower(names.program.node, names, library, places.length ? entries : undefined);
const calls = ["create", "start", "receive", "resolve", "fire_timer", "run_jobs", "idle", "collect", "interrupt", "stop"].map(call => `program_${call}`);
const c = library.link(program, [...calls, "run_program"]).replace('#include "ink_program.h"', () => fs.readFileSync(path.join(directory, "../program/ink_program.h"), "utf8"));
fs.writeFileSync(output, `#define INK_ENTRIES ${mask}u
${c}
__attribute__((visibility("default"), used)) const InkProgram ink_program_${name} = { INK_PROGRAM_ABI, INK_ENTRIES, ${calls.join(", ")} };
`);
if (process.env.INK_TIME) console.error(`${(performance.now() - started).toFixed(0)} ms`);
