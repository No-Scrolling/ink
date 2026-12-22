// Compiles a JavaScript bundle to one C file exporting `ink_program_<name>`.
// Usage: bun compile.js <bundle.js> <output.c> <name> [--interruptible]
// An interruptible program ends when the host stops it, even inside an endless loop.
import fs from "node:fs";
import path from "node:path";
import { TYPES } from "../../../vendor/porffor/compiler/types.js";
import { unicodeTables } from "./unicode.js";

const [input, output, name, option] = process.argv.slice(2);
const interruptible = option === "--interruptible";
if (!name || !/^[A-Za-z][A-Za-z0-9_]{0,10}$/.test(name)) {
  console.error("usage: bun compile.js <bundle.js> <output.c> <name> [--interruptible]\n<name> is a C identifier part of at most 11 characters");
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
  core: ["__inkRuntime"],
  host: ["__inkCommit", "__inkPost", "__inkPostBytes", "__inkSchedule", "__inkCancelTimer", "__inkNow", "__inkNextId",
    "__inkDomainToASCII", "__inkIsProxy", "__inkIsDenseArray", "__inkSameArrayRange", "__inkEncodeUtf8", "__inkDecodeUtf8"],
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
  Object.assign(Prefs, { target: "c", O: 2, library: true, interruptible, rawHead: read("declarations.h") });
  // Strict, as the previous engine evaluates bundles, which come from modules.
  const source = '"use strict";' + fs.readFileSync(input, "utf8").replace(/^#!.*/, "") + "\n;__inkRuntime;\n";
  const program = parse(source, { file: globalThis.file, runtimeImports, runtimeGlobals, classicScript: true, noPolyfills: true, keepMembers: true });
  c = render({ ...codegen(program), prefs: { ...Prefs, split: false } });
} catch (error) {
  console.error(`could not compile ${input}: ${error.message ?? error}`);
  process.exit(1);
}

const header = read("ink_program.h");
const glue = read("glue.c");
// Every variable the program can write goes in two sections of its own, so `stop` can restore them.
const sections = `#ifdef __APPLE__
#pragma clang section bss="__DATA,__ib_${name}" data="__DATA,__id_${name}"
#else
#pragma clang section bss="ink_bss_${name}" data="ink_data_${name}"
#endif
`;
// Only String.prototype.normalize needs the compatibility forms.
const tables = unicodeTables(c.includes("= ink_normalize("));
const defines = `#define INK_PROGRAM ${name}\n#define INK_RANGE_ERROR_TYPE ${TYPES.rangeerror}\n`
  + (interruptible ? "#define INK_INTERRUPTIBLE\n" : "");
fs.writeFileSync(output, [defines, header, read("prologue.h"), sections, c, tables, read("unicode.c"), glue].join(""));
