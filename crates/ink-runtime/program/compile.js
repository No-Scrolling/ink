// Compiles JavaScript bundles to one C file exporting `ink_program_<name>`.
// Usage: bun compile.js <app.js> <output.c> <name> [worker=<bundle.js>] [overlay=<bundle.js>]
import fs from "node:fs";
import path from "node:path";
import { TYPES } from "../../../vendor/porffor/compiler/types.js";
import { instanceState } from "./state.js";
import { unicodeTables } from "./unicode.js";

// In the order of `InkEntry` in `ink_program.h`.
const entries = ["app", "worker", "overlay"];
const [input, output, name, ...others] = process.argv.slice(2);
// A `.json` input is what `ink-compiler` links a release's entries into.
const linked = input?.endsWith(".json") ? JSON.parse(fs.readFileSync(input, "utf8")) : undefined;
const bundles = linked
  ? entries.map(entry => linked.entries[entry]?.file)
  : [input, ...entries.slice(1).map(entry => others.find(other => other.startsWith(`${entry}=`))?.slice(entry.length + 1))];
if (!name || !/^[A-Za-z][A-Za-z0-9_]{0,10}$/.test(name) || !linked && others.length !== bundles.slice(1).filter(Boolean).length) {
  console.error("usage: bun compile.js <app.js> <output.c> <name> [worker=<bundle.js>] [overlay=<bundle.js>]\n<name> is a C identifier part of at most 11 characters");
  process.exit(2);
}

const directory = import.meta.dirname;
const read = file => fs.readFileSync(path.join(directory, file), "utf8");

// Porffor reads its options from the command line.
process.argv = process.argv.slice(0, 2);
await import("../../../vendor/porffor/compiler/prefs.js");
const { default: parse } = await import("../../../vendor/porffor/compiler/parse.js");
const { default: codegen } = await import("../../../vendor/porffor/compiler/codegen.js");
const { default: render } = await import("../../../vendor/porffor/compiler/render.js");

// The globals Ink provides. A module is linked only when the bundle names one of its globals.
const modules = {
  core: ["__inkRuntime", "__inkEntry"],
  // Imported by the other modules, and no global of its own.
  values: [],
  host: ["__inkCommit", "__inkPost", "__inkSchedule", "__inkCancelTimer", "__inkNow", "__inkNextId",
    "__inkUrl", "__inkIsProxy", "__inkIsDenseArray", "__inkSameArrayRange", "__inkEncodeUtf8", "__inkDecodeUtf8"],
  bytes: ["__inkPostBytes"],
  timers: ["setTimeout", "setInterval", "clearTimeout", "clearInterval", "queueMicrotask", "performance", "console"],
  encoding: ["TextEncoder", "TextDecoder"],
  events: ["DOMException", "Event", "CustomEvent", "EventTarget", "AbortSignal", "AbortController"],
};
const runtimeGlobals = {}, runtimeImports = {};
for (const [module, names] of Object.entries(modules)) {
  runtimeImports[`/@porffor-runtime/node/internal/ink/${module}.js`] = read(`runtime/${module}.js`);
  for (const global of names) runtimeGlobals[global] = [`internal/ink/${module}`, global];
}

let c;
try {
  globalThis.version = "ink";
  globalThis.pageSize = 16384;
  // A fixed path, so that the output depends only on the bundle.
  globalThis.file = "/ink/bundle.js";
  Object.assign(Prefs, { target: "c", O: 2, library: true, interruptible: true, rawHead: read("declarations.h") });
  let source, options = { classicScript: true };
  if (linked) {
    // The chunks are linked here, and each instance evaluates its entry's modules of them.
    Prefs.module = true;
    globalThis.file = path.join(path.dirname(path.resolve(input)), "program.js");
    source = [linked.web, ...bundles].filter(Boolean).map(file => `import ${JSON.stringify(`./${file}`)};\n`).join("");
    options = { segments: new Set(Object.values(linked.entries).flatMap(entry => entry.order)) };
  } else {
    const sources = bundles.map(bundle => bundle && fs.readFileSync(bundle, "utf8").replace(/^#!.*/, ""));
    // Each instance evaluates one bundle. A bundle's names are its own, so only one of several needs a branch.
    const body = sources.length === 1 || sources.every((source, entry) => entry === 0 || !source) ? sources[0]
      : sources.map((source, entry) => source && `if (__inkEntry() === ${entry}) {\n${source}\n;}\n`).join("");
    // Strict, as the previous engine evaluates bundles, which come from modules.
    source = '"use strict";' + body;
  }
  const program = parse(source + "\n;__inkRuntime;\n", { file: globalThis.file, runtimeImports, runtimeGlobals, noPolyfills: true, keepMembers: true, ...options });
  if (linked) program._entries = entries.map(entry => linked.entries[entry]?.order ?? []);
  const ir = codegen(program);
  if (process.env.INK_WHY) (await import("./why.js")).why(ir, process.env.INK_WHY.split(","));
  c = render({ ...ir, prefs: { ...Prefs, split: false } });
} catch (error) {
  console.error(`could not compile ${input}: ${error.message ?? error}`);
  process.exit(1);
}

const header = read("ink_program.h");
const glue = read("glue.c");
// Porffor declares the heap's address itself, and `prologue.h` keeps it in a register.
const heapDeclaration = "static u8* PORF_SET_ONCE porf_mem;\n";
if (!c.includes(heapDeclaration)) throw new Error("Porffor no longer declares porf_mem as expected");
const state = instanceState();
const program = state.apply(read("prologue.h") + c.replace(heapDeclaration, ""));
// Only String.prototype.normalize needs the compatibility forms.
const tables = unicodeTables(c.includes("= ink_normalize("));
const defines = `#define INK_PROGRAM ${name}\n#define INK_RANGE_ERROR_TYPE ${TYPES.rangeerror}\n`
  + `#define INK_ENTRIES ${bundles.reduce((mask, bundle, entry) => bundle ? mask | 1 << entry : mask, 0)}u\n`;
fs.writeFileSync(output, [defines, header, program, tables, read("unicode.c"), state.apply(glue), state.finish()].join(""));
