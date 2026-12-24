// Calls every function that the runtime has in many ways, and compares what each call gives in Bun with
// what `flow.ts` says it can give. Prints how many programs did that, and each value that `flow.ts` did not expect.
import { readLibrary } from "../../crates/ink-runtime/native/compile";
import { Flow, hasRule, type Value } from "../../crates/ink-runtime/native/flow";
import { parse } from "../../crates/ink-runtime/native/parse";
import { resolve, type Node } from "../../crates/ink-runtime/native/scope";

// Giving a value to this function gives it to no code that could change it.
const SEE = "__inkPost";
// Installed by the host or only for Ink's own modules, or given code to run later.
const skipped = /^(__ink\w*|console|setTimeout|setInterval|clearTimeout|clearInterval|queueMicrotask|eval|Function)$/;

/** Whether a value is one of those that `flow.ts` found. */
function covers(found: Value | undefined, value: unknown): boolean {
  if (!found) return false;
  if (found.any) return true;
  const things = [...found.objects ?? []], isInherited = things.some(each => each.builtin === "anything");
  switch (typeof value) {
    case "string": return !!(found.kinds & 1) || !!found.consts?.has(value) || isInherited;
    case "number": return !!(found.kinds & 2) || !!found.consts?.has(value) && !Object.is(value, -0) || isInherited;
    case "bigint": return !!(found.kinds & 4);
    case "boolean": case "undefined": return !!found.consts?.has(value);
    case "symbol": return things.some(each => each.symbol !== undefined || each.escaped);
    case "function": return things.some(each => each.func || each.builtin || each.base === "Function" || each.escaped);
  }
  if (value === null) return !!found.consts?.has(null);
  if (Array.isArray(value)) return things.some(each => each.base === "Array" || each.base === "Data" || each.builtin || each.escaped);
  return things.some(each => !each.func && each.symbol === undefined);
}

/** The values that a program gives to `see` and `flow.ts` does not expect there. */
async function unexpected(source: string): Promise<string[]> {
  const text = source.replaceAll("see(", `${SEE}(`), tree = parse(text, "module"), calls: Node[] = [];
  const flow = new Flow(text, resolve(tree), tree.body);
  if (!flow.complete) return ["was not followed to the end"];
  const walk = (node: Node) => {
    if (node.type === "CallExpression" && node.callee.name === SEE) calls.push(node);
    for (const key in node) for (const child of [node[key]].flat()) if (key !== "type" && typeof child?.type === "string") walk(child);
  };
  walk(tree);
  let numbered = text;
  for (const [index, { callee }] of [...calls.entries()].sort(([, a], [, b]) => b.callee.end - a.callee.end)) numbered = `${numbered.slice(0, callee.end + 1)}${index}, ${numbered.slice(callee.end + 1)}`;
  const wrong = new Set<string>();
  new Function(SEE, `"use strict";\n${numbered}`)((index: number, ...values: unknown[]) => values.forEach((value, at) => {
    const node = calls[index].arguments[at];
    if (!covers(flow.valueOf(node), value)) wrong.add(`${text.slice(node.start, node.end)} was ${typeof value} ${Bun.inspect(value)}`);
  }));
  // What a promise is kept with comes later.
  if (/Promise|then/.test(text)) await new Promise(resolve => setImmediate(resolve));
  return [...wrong];
}

/** What methods are called on, by the name of their class or the C name of their prototype. */
const receivers: Record<string, string[]> = {
  Object: ["{ a: 1, b: undefined }", "Object.create({ a: 1 })"],
  Function: ["function (a, ...rest) { return a ?? this; }", "class { static a = 1 }", "function* () {}"],
  Array: ["[1, , undefined, 'a']", "[]", "[[1, 'b'], [, 2]]", "new Array(2)", "[NaN, -0, null]"],
  String: ["'a1b'", "''", "'é\\ud800'"], Number: ["1.5", "-0", "NaN"], Boolean: ["true", "false"], Symbol: ["Symbol('a')", "Symbol()"], BigInt: ["2n"],
  Map: ["new Map([['a', 1], [NaN, undefined]])", "new Map()"], Set: ["new Set(['a', NaN])", "new Set()"],
  WeakMap: ["new WeakMap()"], WeakSet: ["new WeakSet()"], WeakRef: ["new WeakRef({})"], FinalizationRegistry: ["new FinalizationRegistry(() => {})"],
  Promise: ["Promise.resolve(1)", "Promise.reject(2)"], RegExp: ["/(x)|b/g", "/a/"], Date: ["new Date(0)"], Error: ["new Error('a')", "new Error()"],
  Iterator: ["[1, , 'a'].values()", "new Set([1]).entries()"], ArrayBuffer: ["new ArrayBuffer(8)"], DataView: ["new DataView(new ArrayBuffer(8))"], TypedArray: ["new Uint8Array(2)"], Uint8Array: ["new Uint8Array(2)"],
  AsyncDisposableStack: ["new AsyncDisposableStack()"], DisposableStack: ["new DisposableStack()"], ITERATOR: ["[1].values()"],
  ARRAY_ITERATOR: ["[1, , 'a'][Symbol.iterator]()"], MAP_ITERATOR: ["new Map([[1, 'a']]).entries()"], SET_ITERATOR: ["new Set([1]).values()"], STRING_ITERATOR: ["'ab'[Symbol.iterator]()"],
  // Only what has no rule makes these.
  Proxy: [], ITERATOR_HELPER: [], FROM_SYNC: [], ASYNC_GENERATOR: [], ASYNC_ITERATOR: [],
  REGEXP_ITERATOR: ["'ab'.matchAll(/(x)|a/g)"], GENERATOR: ["(function* () { const got = yield 1; see(got); yield 2; return 'a'; })()"],
};
const given = [
  "", "undefined", "null", "true", "0", "1", "-1", "'a'", "'ab'", "'length'", "Symbol.iterator", "/(x)|1/",
  "{ a: 1, length: 2 }", "{ toString() { return 'a'; } }", "{ then(settle) { settle('a'); } }", "{ *[Symbol.iterator]() { yield ['a', 1]; } }", "Object.assign([1], { [Symbol.isConcatSpreadable]: false })",
  "[1, , 'a']", "[['a', 1], ['b']]", "[Promise.resolve('a'), Promise.reject('b'), 1]", "new Set(['a'])", "new Map([['a', { b: 1 }]])", "(function* () { yield 'a'; return 1; })()",
  "(...all) => { see(all[0], all[1], all[2]); return all[0]; }", "(a, b) => { see(a, b); return [b, a]; }", "() => {}", "() => 1", "each => each?.a", "async () => 'a'", "() => [1, , 'a']",
  "0, 1", "1, 1, 'new'", "'a', 'b'", "undefined, undefined", "1, 'a'", "...[1, 'a']", "[1, , 2], (a, b) => { see(a, b); return b; }", "[], [1, , 2]",
  "(a, b) => { see(a, b); return undefined; }, 'start'", "(a, b) => { see(a, b); return a; }, undefined", "(a, b) => { see(a, b); return b; }, ...[]",
  "{ a: 1 }, 'a'", "{ a: 1 }, 'b', {}", "{ a: 1 }, 'b', { get() { return 1; } }", "{}, { b: 'x' }", "{}, 'ab', undefined, { c: 1 }", "{ b: 1 }, null", "{}, { x: { value: 1 }, y: { enumerable: true } }",
];

const look = `see(result, result?.[0], result?.[1], result?.length, result?.a, result?.b, result?.value, result?.done, result?.x, result?.y, result?.name, result?.message, typeof result);
  if (typeof result?.then === "function") result.then(kept => see(kept, kept?.[0], kept?.[0]?.status, kept?.[0]?.value, kept?.length), lost => see(lost));
  if (typeof result === "object" && result) for (const name in result) see(name, result[name]);`;
const loop = "let left = 5; for (const each of result) { see(each, each?.[0], each?.[1]); if (!--left) break; }";
const lookAgain = `see(self, self?.[0], self?.[1], self?.[3], self?.length, self?.a, self?.size);
  if (Array.isArray(self)) for (const each of self) see(each);`;

/** Programs that use one of the runtime's functions, in one way if nothing says what it gives. */
function programs({ holder, name, kind }: { holder: string; name: string; kind: string }): string[] {
  const key = name.startsWith("@") ? `[Symbol.${name.slice(1)}]` : `.${name}`;
  const base = holder.replace(/\.prototype$/, ""), isStatic = base === holder && !/^[A-Z_]{5,}$/.test(holder);
  if (!isStatic && !receivers[base]) throw new Error(`Give an example of ${holder} to call ${name} on`);
  const rule = kind === "new" ? `new:${name}` : `${/_ITERATOR$/.test(base) ? "Iterator" : base === "GENERATOR" ? "Generator" : base}${isStatic ? ":" : "."}${name}`;
  const all = hasRule(rule) ? given : given.slice(0, 1);
  const made = kind === "new" ? all.flatMap(args => [`const result = new ${name}(${args});`, `const result = ${name}(${args});`])
    : !holder ? all.map(args => `const result = ${name}(${args});`)
    : (isStatic ? [holder] : receivers[base]).flatMap(self => kind === "get" ? `const self = ${self}, result = self${key};` : kind === "set" ? `const self = ${self}; self${key} = 1; const result = self${key};`
      : all.map(args => `const self = ${self}, result = self${key}(${args});`));
  return made.flatMap(start => [isStatic || kind !== "method" ? look : `${look}\n  ${lookAgain}`, loop].map(rest => `try {\n  ${start}\n  ${rest}\n} catch {}`));
}

// The programs make promises that nothing waits for, which would fail a test.
process.on("unhandledRejection", () => {});
let count = 0;
const wrong: string[] = [];
for (const builtin of readLibrary().builtins) {
  // A constructor that is not a global only throws, as `Function` does.
  if (skipped.test(builtin.name) || skipped.test(builtin.holder) || builtin.kind === "new" && builtin.holder) continue;
  for (const program of programs(builtin)) {
    count++;
    for (const each of await unexpected(program)) wrong.push(`${program.split("\n")[1].trim()} ${each}`);
  }
}
console.log(JSON.stringify({ count, wrong }));
