// Compiles JavaScript bundles to one C file exporting `ink_program_<name>`.
// Usage: bun compile.ts <app.js> <output.c> <name> [worker=<bundle.js>] [overlay=<bundle.js>]
import fs from "node:fs";
import path from "node:path";
import { Library } from "./library.ts";
import { link } from "./link.ts";
import { lower } from "./lower.ts";
import { parse } from "./parse.ts";
import { resolve, type Resolution } from "./scope.ts";

const directory = import.meta.dirname;

export const readLibrary = () => new Library(path.join(directory, "runtime"));

/** The C of a program. `bundles` are those of its app, worker and overlay. */
export function compile(input: string, bundles: (string | undefined)[], name: string, library = readLibrary()): string {
  const { text, places, entries, mask } = link(input, bundles);
  const names = resolve(parse(text, "script"), places);
  // Bun's names for a script that several entries share take more text than these.
  if (input.endsWith(".json")) shorten(names);
  library.replaced = new Set([...names.undeclared].filter(([, uses]) => uses.some(use => use.write)).map(([global]) => global));
  const program = lower(names.program.node, names, library, places.length ? entries : undefined);
  const calls = ["create", "start", "receive", "resolve", "fire_timer", "run_jobs", "idle", "collect", "interrupt", "stop"].map(call => `program_${call}`);
  const c = library.link(program, [...calls, "run_program"]).replace('#include "ink_program.h"', () => fs.readFileSync(path.join(directory, "../program/ink_program.h"), "utf8"));
  return `#define INK_ENTRIES ${mask}u
${c}
__attribute__((visibility("default"), used)) const InkProgram ink_program_${name} = { INK_PROGRAM_ABI, INK_ENTRIES, ${calls.join(", ")} };
`;
}

/** Gives functions and variables short names, which a program keeps as text for `name` and for errors. */
function shorten({ funcs, bindings }: Resolution) {
  const letters = "abcdefghijklmnopqrstuvwxyzABCDEFGHIJKLMNOPQRSTUVWXYZ", short = new Map<string, string>();
  const nameOf = (name: string) => {
    let made = short.get(name);
    if (made === undefined) {
      made = "";
      for (let left = short.size + 1; left; left = Math.floor((left - 1) / letters.length)) made = letters[(left - 1) % letters.length] + made;
      short.set(name, made);
    }
    return made;
  };
  for (const func of funcs) if (func.name && func.binding?.name === func.name) func.name = nameOf(func.name);
  for (const binding of bindings) if (binding.checked && binding.kind !== "special") binding.name = nameOf(binding.name);
}

if (import.meta.main) {
  const [input, output, name, ...others] = process.argv.slice(2);
  const bundles = [input, ...["worker", "overlay"].map(entry => others.find(other => other.startsWith(`${entry}=`))?.slice(entry.length + 1))];
  if (!name || !/^[A-Za-z][A-Za-z0-9_]{0,10}$/.test(name) || others.length !== bundles.slice(1).filter(Boolean).length) {
    console.error("usage: bun compile.ts <app.js> <output.c> <name> [worker=<bundle.js>] [overlay=<bundle.js>]\n<name> is a C identifier part of at most 11 characters");
    process.exit(2);
  }
  const started = performance.now();
  fs.writeFileSync(output, compile(input, bundles, name));
  if (process.env.INK_TIME) console.error(`${(performance.now() - started).toFixed(0)} ms`);
}
