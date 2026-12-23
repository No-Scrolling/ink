// Compiles JavaScript bundles to one C file exporting `ink_program_<name>`.
// Usage: bun compile.ts <app.js> <output.c> <name> [worker=<bundle.js>] [overlay=<bundle.js>]
import fs from "node:fs";
import path from "node:path";
import parse from "../../../vendor/porffor/compiler/parser/index.js";
import { Library } from "./library.ts";
import { entryNames, link } from "./link.ts";
import { lower } from "./lower.ts";
import { resolve } from "./scope.ts";

const [input, output, name, ...others] = process.argv.slice(2);
const bundles = [input, ...entryNames.slice(1).map(entry => others.find(other => other.startsWith(`${entry}=`))?.slice(entry.length + 1))];
if (!name || !/^[A-Za-z][A-Za-z0-9_]{0,10}$/.test(name) || others.length !== bundles.slice(1).filter(Boolean).length) {
  console.error("usage: bun compile.ts <app.js> <output.c> <name> [worker=<bundle.js>] [overlay=<bundle.js>]\n<name> is a C identifier part of at most 11 characters");
  process.exit(2);
}

const directory = import.meta.dirname;
const read = (file: string) => fs.readFileSync(path.join(directory, file), "utf8");

// The globals that Ink provides in JavaScript. A module is linked only when the bundle names one.
const modules: Record<string, string[]> = {
  timers: ["setTimeout", "setInterval", "clearTimeout", "clearInterval", "queueMicrotask", "performance", "console"],
  encoding: ["TextEncoder", "TextDecoder"],
  events: ["DOMException", "Event", "CustomEvent", "EventTarget", "AbortSignal", "AbortController"],
};
const moduleText = (module: string) => read(`../program/runtime/${module}.js`)
  .replace(/^import .*$/gm, "").replace(/^export (const|let|function|class) /gm, "$1 ").replace(/^export \{.*$/gm, "")
  .replaceAll("hook(FIRE_TIMER", "__inkHook(2");

const started = performance.now();
// A `.json` input is what `ink-compiler` links a release's entries into.
const linked = input.endsWith(".json") ? link(input) : undefined;
const sources = bundles.map(bundle => bundle && !linked && fs.readFileSync(bundle, "utf8").replace(/^#!.*/, ""));
const source = linked?.text ?? (sources.filter(Boolean).length === 1 ? sources[0]
  : sources.map((text, entry) => text && `if (__inkEntry() === ${entry}) {\n${text}\n;}\n`).filter(Boolean).join(""));
const entries = (linked?.segments.entries.map(segments => segments.length > 0) ?? sources).reduce((mask: number, held, entry) => held ? mask | 1 << entry : mask, 0);
let text = `"use strict";${source}`, names = resolve(parse(text, {}));
for (let again = true; again;) {
  again = false;
  for (const module in modules) if (modules[module].some(global => names.undeclared.has(global))) {
    text = `"use strict";${moduleText(module)}\n${text}`;
    delete modules[module];
    names = resolve(parse(text, {}));
    again = true;
    break;
  }
}
const library = new Library(path.join(directory, "runtime"));
for (const [global, uses] of names.undeclared) if (uses.some(use => use.write)) library.replaced.add(global);
const before = text.length - source.length;
const segments = linked && { ...linked.segments, places: linked.segments.places.map(({ start, end }) => ({ start: start + before, end: end + before })) };
const program = lower(names.program.node, names, library, segments);
const calls = ["create", "start", "receive", "resolve", "fire_timer", "run_jobs", "idle", "collect", "interrupt", "stop"].map(call => `program_${call}`);
const c = library.link(program, [...calls, "run_program"]).replace('#include "ink_program.h"', () => read("../program/ink_program.h"));
fs.writeFileSync(output, `${c}
__attribute__((visibility("default"), used)) const InkProgram ink_program_${name} = { INK_PROGRAM_ABI, ${entries}, ${calls.join(", ")} };
`);
if (process.env.INK_TIME) console.error(`${(performance.now() - started).toFixed(0)} ms`);
