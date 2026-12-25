// Compiles JavaScript bundles to one C file exporting `ink_program_<name>`.
// Usage: bun compile.ts <app.js> <output.c> <name> [worker=<bundle.js>] [overlay=<bundle.js>]
import fs from "node:fs";
import path from "node:path";
import { Library } from "./library.ts";
import { link, sourcesOf, type Origin, type Sources } from "./link.ts";
import { lower } from "./lower.ts";
import { parse } from "./parse.ts";
import { resolve } from "./scope.ts";

const directory = import.meta.dirname;

export const readLibrary = () => new Library(path.join(directory, "runtime"));

/** The C of a program. `bundles` are those of its app, worker and overlay. */
export function compile(input: string, bundles: (string | undefined)[], name: string, library = readLibrary()): string {
  const { text, places, entries, mask, origins } = link(input, bundles);
  const names = resolve(parse(text, "script"), places);
  const sourceOf = follow(origins);
  // `name` and errors say what the app calls something, whatever else it is called here.
  for (const func of names.funcs) if (func.nameAt !== undefined) func.name = sourceOf(func.nameAt).name ?? func.name;
  for (const binding of names.bindings) if (binding.checked && binding.kind !== "special") {
    const declared = binding.uses.find(use => use.declares);
    if (declared) binding.name = sourceOf(declared.node.start).name ?? binding.name;
  }
  library.replaced = new Set([...names.undeclared].filter(([, uses]) => uses.some(use => use.write)).map(([global]) => global));
  const program = lower(names.program.node, names, library, places.length ? entries : undefined);
  const calls = ["create", "start", "receive", "resolve", "fire_timer", "run_jobs", "idle", "collect", "interrupt", "stop"].map(call => `program_${call}`);
  const c = library.link(program, [...calls, "run_program"]).replace('#include "ink_program.h"', () => fs.readFileSync(path.join(directory, "../program/ink_program.h"), "utf8"));
  return `#define INK_ENTRIES ${mask}u
${placed(c, program.functions, sourceOf)}
#line 1 "app.c"
__attribute__((visibility("default"), used)) const InkProgram ink_program_${name} = { INK_PROGRAM_ABI, INK_ENTRIES, ${calls.join(", ")} };
`;
}

interface Source { file: string; line: number; /** What the app calls what is there, if the program calls it something else. */ name?: string }

/** The last index for which `at` is no more than `place`. */
function last(count: number, at: (index: number) => number, place: number) {
  let low = 0, high = count;
  while (low < high) { const middle = low + high >> 1; if (at(middle) <= place) low = middle + 1; else high = middle; }
  return low - 1;
}

/** Finds where in the app a place in the program comes from. */
function follow(origins: Origin[]): (place: number) => Source {
  const sources = new Map<string, Sources>(), names = new Map<string, Map<number, string>>(), starts = new Map<string, number[]>();
  return place => {
    const { at: start = 0, file, from = 0 } = origins[last(origins.length, index => origins[index].at, place)] ?? {}, at = from + place - start;
    if (!file) return { file: "app.c", line: 1 };
    if (!sources.has(file)) {
      const found = sourcesOf(file) ?? { files: [], parts: [], names: [] };
      sources.set(file, found);
      names.set(file, new Map(found.names));
      starts.set(file, [0, ...[...fs.readFileSync(file, "utf8").matchAll(/\n/g)].map(match => match.index + 1)]);
    }
    const { files, parts } = sources.get(file)!, part = last(parts.length, index => parts[index][0], at), name = names.get(file)!.get(at);
    if (part >= 0) return { file: files[parts[part][1]], line: parts[part][2], name };
    // Ink's own code comes from files that no app has.
    const lines = starts.get(file)!;
    return { file: path.basename(file), line: last(lines.length, index => lines[index], at) + 1 };
  };
}

/**
 * Tells the C compiler which line of the app each line of the program comes from, and gives each function the
 * name it has there. Only the symbols of a release hold this, so that whatever reads those can name both.
 */
function placed(c: string, functions: Map<number, string>, sourceOf: (place: number) => Source): string {
  let current = "";
  return c.replace(/\b(known|fn)_(\d+)\b/g, (all, kind, id) => {
    const name = functions.get(Number(id))?.replace(/\W+/g, "_");
    return name ? `${all}_${name}` : all;
  }).split("\n").map(each => {
    const mark = each.lastIndexOf("//@");
    if (mark < 0 || !/^\d+$/.test(each.slice(mark + 3))) return current ? `${current}\n${each}` : each;
    const { file, line } = sourceOf(Number(each.slice(mark + 3)));
    current = `#line ${line} ${JSON.stringify(file)}`;
    return `${current}\n${each.slice(0, mark)}`;
  }).join("\n");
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
