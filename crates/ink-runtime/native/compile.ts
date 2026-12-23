// Compiles a JavaScript bundle to one C file exporting `ink_program_<name>`.
// Usage: bun compile.ts <app.js> <output.c> <name>
import fs from "node:fs";
import path from "node:path";
import parse from "../../../vendor/porffor/compiler/parser/index.js";
import { Library } from "./library.ts";
import { lower } from "./lower.ts";
import { resolve } from "./scope.ts";

const [input, output, name] = process.argv.slice(2);
if (!name || !/^[A-Za-z][A-Za-z0-9_]{0,10}$/.test(name)) {
  console.error("usage: bun compile.ts <app.js> <output.c> <name>\n<name> is a C identifier part of at most 11 characters");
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

const source = fs.readFileSync(input, "utf8").replace(/^#!.*/, "");
const started = performance.now();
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
const program = lower(names.program.node, names, library);
const calls = ["create", "start", "receive", "resolve", "fire_timer", "run_jobs", "idle", "collect", "interrupt", "stop"].map(call => `program_${call}`);
const c = library.link(program, [...calls, "run_program"]).replace('#include "ink_program.h"', () => read("../program/ink_program.h"));
fs.writeFileSync(output, `${c}
__attribute__((visibility("default"), used)) const InkProgram ink_program_${name} = { INK_PROGRAM_ABI, 1, ${calls.join(", ")} };
`);
if (process.env.INK_TIME) console.error(`${(performance.now() - started).toFixed(0)} ms`);
