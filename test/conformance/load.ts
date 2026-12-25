// Reads the tests of the slice in `slice.ts`, each with the harness that it needs.
import { readdir, readFile } from "node:fs/promises";
import { join, relative } from "node:path";
import { checkout, fetched } from "./fetch";
import { excludedCode, excludedDirectories, excludedFeatures, excludedFlags, excludedParse, included } from "./slice";

if (!fetched()) throw new Error("test262 is missing. Run bun test/conformance/fetch.ts");

export type Test = { path: string; file: string; script: string; async: boolean; negative?: string };

async function files(directory: string): Promise<string[]> {
  const entries = await readdir(directory, { withFileTypes: true });
  const nested = await Promise.all(entries.map(entry => {
    const path = join(directory, entry.name);
    if (entry.isDirectory()) return files(path);
    return entry.name.endsWith(".js") && !entry.name.includes("_FIXTURE") ? [path] : [];
  }));
  return nested.flat();
}

const harness = new Map<string, string>();
async function include(name: string) {
  // Harness files which build from source what can be written out.
  if (name === "fnGlobalObject.js") return "function fnGlobalObject() { return globalThis; }\n";
  let source = harness.get(name);
  if (source === undefined) {
    source = await readFile(join(checkout, "harness", name), "utf8");
    if (name === "resizableArrayBufferUtils.js") source = source.replace(/const (\w+) = subClass\('(\w+)'\);/g, "class $1 extends $2 {}");
    // The formatters that Ink has.
    if (name === "testIntl.js") source = source.replace('["Collator", ', "[");
    harness.set(name, source);
  }
  return source;
}

/** How many tests each reason leaves out. */
export const excluded = new Map<string, number>();
const exclude = (reason: string) => void excluded.set(reason, (excluded.get(reason) ?? 0) + 1);

export async function load(path: string): Promise<Test | undefined> {
  const name = relative(checkout, path);
  const directory = Object.keys(excludedDirectories).find(directory => name.startsWith(directory + "/"));
  if (directory) return void exclude(excludedDirectories[directory]);
  const source = await readFile(path, "utf8");
  const header = source.match(/\/\*---([\s\S]*?)---\*\//);
  if (!header) throw new Error(`${name} has no header`);
  const meta = Bun.YAML.parse(header[1].replace(/\r\n?/g, "\n")) as {
    flags?: string[]; features?: string[]; includes?: string[]; negative?: { phase: string; type: string };
  };
  const flags = meta.flags ?? [];
  if (meta.negative && meta.negative.phase !== "runtime") return void exclude(excludedParse);
  const flag = flags.find(flag => Object.hasOwn(excludedFlags, flag));
  if (flag) return void exclude(excludedFlags[flag]);
  const feature = meta.features?.find(feature => Object.hasOwn(excludedFeatures, feature));
  if (feature) return void exclude(excludedFeatures[feature]);
  const code = source.replace(/\/\*[\s\S]*?\*\/|(?<![\\:'"`])\/\/.*/g, "");
  const match = excludedCode.find(([pattern]) => pattern.test(code));
  if (match) return void exclude(match[1]);

  const async = flags.includes("async");
  let script = source;
  if (!flags.includes("raw")) {
    const includes = ["sta.js", "assert.js", ...(async ? ["doneprintHandle.js"] : []), ...(meta.includes ?? [])];
    const prelude = [
      async ? "function print(message) { __inkPost(String(message)); }\n" : "",
      source.includes("$262") || includes.includes("detachArrayBuffer.js")
        ? "var $262 = { global: globalThis, detachArrayBuffer: function (buffer) { buffer.transfer(); }, gc: function () {} };\n"
        : "",
    ];
    script = [...prelude, ...await Promise.all(includes.map(include)), source].join("\n");
  }
  if (!async) script += '\n;__inkPost("test262:end");\n';
  return { path: name, file: path, script, async, negative: meta.negative?.type };
}

/** The paths of the tests that have `filter` in them, some of which `load` leaves out. */
export async function select(filter = ""): Promise<string[]> {
  return (await Promise.all(included.map(directory => files(join(checkout, directory))))).flat()
    .filter(path => relative(checkout, path).includes(filter))
    .sort();
}
