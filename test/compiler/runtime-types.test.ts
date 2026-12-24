import { expect, test } from "bun:test";
import { resolve } from "node:path";
import ts from "typescript";
import { expectPosts } from "./native-program";

const packageDirectory = resolve(import.meta.dir, "../../packages/ink");
const name = /^[A-Za-z]\w*$/;
// Installed by the host or by @ink/network, and not by the language.
const ofHost = new Set(["setTimeout", "setInterval", "clearTimeout", "clearInterval", "console", "performance", "DOMException"]);

/** An expression for each global, function and method that TypeScript offers to an app. */
function offered(): string[] {
  const { options } = ts.parseJsonConfigFileContent(ts.readConfigFile(`${packageDirectory}/tsconfig.app.json`, ts.sys.readFile).config, ts.sys, packageDirectory);
  const types = `${packageDirectory}/runtime.d.ts`, program = ts.createProgram([types], { ...options, types: [] });
  const checker = program.getTypeChecker(), file = program.getSourceFile(types)!;
  const typeOf = (symbol: ts.Symbol) => checker.getTypeOfSymbolAtLocation(symbol, file);
  return checker.getSymbolsInScope(file, ts.SymbolFlags.Value).filter(each => name.test(each.name) && !["undefined", "NaN", "Infinity", "globalThis"].includes(each.name) && !ofHost.has(each.name)).flatMap(global => {
    const type = typeOf(global), prototype = type.getProperty("prototype");
    const methods = (type: ts.Type, holder: string) => type.getProperties().filter(each => name.test(each.name) && typeOf(each).getCallSignatures().length).map(each => `${holder}.${each.name}`);
    return [global.name, ...methods(type, global.name), ...prototype ? methods(typeOf(prototype), `${global.name}.prototype`) : []];
  });
}

test("a release has what the types offer an app", async () => {
  const names = offered();
  expect(names.length).toBeGreaterThan(700);
  expect(names).toEqual(expect.arrayContaining(["structuredClone", "atob", "Object.groupBy", "Promise.withResolvers", "Set.prototype.union"]));
  // What ES2017 brings as threads, what only old pages use, and what no engine has yet.
  const absent = /^(?:Intl|SharedArrayBuffer|Atomics)\b|^String\.prototype\.(?:anchor|big|blink|bold|fixed|fontcolor|fontsize|italics|link|small|strike|sub|sup)$|^Iterator\.prototype\.(?:next|return|throw)$/;
  const probes = names.filter(each => !absent.test(each)).map(each => `try { if (typeof ${each} === "undefined") missing.push("${each}"); } catch { missing.push("${each}"); }`);
  await expectPosts(`const missing = [];\n${probes.join("\n")}\npost(\`missing: \${missing.join(" ")}.\`);`, "missing: .");
}, 60_000);
