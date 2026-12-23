// Writes random programs over classes of a module of Ink's own, specialises them as a release does, and
// prints the ones which then show something else. Members that nothing reads are left out, so the programs
// reach members in every way that counts. Both run in Bun, because the pass turns JavaScript into JavaScript.
// Usage: bun test/random/members.ts [--programs N] [--seed N] [--failures N]
import { parseArgs } from "node:util";
import { specialise } from "../../crates/ink-runtime/native/specialise";
import { Choices } from "./generate";

const { values: options } = parseArgs({
  options: {
    programs: { type: "string", default: "20000" },
    seed: { type: "string", default: String(Math.floor(Date.now() / 1000)) },
    failures: { type: "string", default: "3" },
  },
});

const names = ["m0", "m1", "m2", "m3", "m4", "m5", "m6"];

function program(choices: Choices): string {
  const pick = <T>(list: T[]) => list[choices.next(list.length)], rarely = (of: number) => choices.next(of) === 0;
  const library: string[] = [`var tagged = Symbol(), hidden = Symbol();`, `function tag(type, name) { Object.defineProperty(type.prototype, Symbol.toStringTag, { value: name, configurable: true }); }`];
  const classes: { name: string; parent?: string }[] = [];
  const log = (text: string) => `out.push(${text})`;
  /** A read of a member of `object`, in one of the ways that reads it. */
  const reach = (object: string, name: string, lists = true) => pick([
    () => `${object}.${name}?.()`,
    () => `${object}.${name}`,
    () => `${object}["${name}"]`,
    () => `(({ ${name}: taken }) => typeof taken)(${object})`,
    () => `${object}[\`${name}\`]`,
    () => `"${names.filter(() => rarely(3)).join(" ")} ${name}".split(" ").map(each => typeof ${object}[each]).join()`,
    // Only a library keeps a list of names as the keys of an object.
    ...lists ? [() => `Object.keys({ ${name}: 1 }).map(each => typeof ${object}[each]).join()`] : [],
    () => `"${name}" in ${object}`,
  ])();
  const show = (value: string) => log(`text(() => ${value})`);
  const body = (self: string, parent: boolean) => {
    const parts = [`"${pick(["a", "b", "c"])}${choices.next(100)}"`];
    if (rarely(3)) parts.push(`text(() => ${reach(self, pick(names), false)})`);
    if (parent && rarely(3)) parts.push(`text(() => super.${pick(names)}?.())`);
    if (rarely(5) && classes.length) parts.push(`(${self} instanceof ${pick(classes).name})`);
    return parts.join(" + ");
  };
  for (let index = 0, count = 1 + choices.next(4); index < count; index++) {
    const name = `K${index}`, parent = classes.length && rarely(3) ? pick(classes).name : undefined;
    const members = [`#kept = ${index};`];
    for (const member of names) {
      if (rarely(2)) continue;
      switch (choices.next(8)) {
        case 0: members.push(`get ${member}() { return ${body("this", !!parent)}; }`); if (rarely(2)) members.push(`set ${member}(value) { ${log(`"set ${member} " + value`)}; }`); break;
        case 1: members.push(`static ${member}() { return ${body("this", false)}; }`); break;
        case 2: members.push(`#${member}() { return this.#kept + ${body("this", !!parent)}; }`, `${member}() { return ${rarely(4) ? rarely(2) ? "0" : `#${member} in this` : `this.#${member}()`}; }`); break;
        case 3: members.push(`*${member}() { yield ${body("this", !!parent)}; }`); break;
        default: members.push(`${member}() { return this.#kept + ${body("this", !!parent)}; }`);
      }
    }
    if (rarely(4)) members.push(`[tagged]() { return ${body("this", !!parent)}; }`);
    if (rarely(6)) members.push(`toString() { return ${body("this", !!parent)}; }`);
    library.push(`class ${name}${parent ? ` extends ${parent}` : ""} {\n  ${members.join("\n  ")}\n}`);
    classes.push({ name, parent });
    if (rarely(3)) { const member = pick(names); library.push(`Object.defineProperty(${name}.prototype, "${member}x", { value: function() { return ${body("this", false)}; }, configurable: true });`); }
    if (rarely(5)) library.push(`${name}.prototype.extra = function() { return ${body("this", false)}; };`);
    if (rarely(5)) library.push(`${name}.prototype[hidden] = function() { return ${body("this", false)}; };`);
    if (rarely(4)) library.push(`tag(${name}, "tag of ${name}");`);
  }
  // What makes instances is only sometimes called, so some classes never have any.
  for (const { name } of classes) library.push(`function make${name}() { return new ${name}(); }`);
  library.push(`function is(value) { return [${classes.map(each => `value instanceof ${each.name}`).join(", ")}].join(); }`);
  library.push(`var fuel = 100; function text(of) { if (--fuel < 0) return "spent"; try { var value = of(); return typeof value === "function" ? "function" : value && value.next ? value.next().value : String(value); } catch (error) { return error.constructor.name; } }`);

  const app: string[] = ["var out = [];", `var plain = { m0: "plain" };`];
  const objects: string[] = [];
  for (const [index, { name }] of classes.entries()) if (!rarely(3)) {
    const object = `o${index}`;
    app.push(rarely(8) ? `class A${index} extends ${name} { ${pick(names)}() { return "app " + text(() => super.${pick(names)}?.()); } }\nvar ${object} = new A${index}();` : `var ${object} = make${name}();`);
    objects.push(object);
  }
  app.push(`out.push(is(plain));`);
  for (let index = 0, count = choices.next(9); index < count; index++) {
    const target = objects.length && !rarely(5) ? pick(objects) : pick(classes).name;
    const member = pick([...names, ...names, ...names, "extra", `${pick(names)}x`]);
    app.push(rarely(8) ? `${target}.${member} = 1;` : rarely(8) ? `${log(`is(${target})`)};` : rarely(9) ? show(`String(${target})`) : `${show(reach(target, member))};`);
  }
  app.push(`__inkPost(out.join("|"));`);
  return `// lib.js\n${library.join("\n")}\n// app.js\n${app.join("\n")}\n`;
}

const sources = { modules: new Set(["lib.js", "app.js"]), own: (module: string) => module === "lib.js", outside: new Set(["toString", "valueOf", "next", "then"]) };
function run(text: string): string {
  let shown = "nothing";
  try { new Function("__inkPost", `"use strict";\n${text}`)((value: string) => { shown = value; }); } catch (error) { shown = `does not run: ${(error as Error).constructor.name}`; }
  return shown;
}

const seed = Number(options.seed), programs = Number(options.programs);
// Leaving out a part of a class that is shown as text is no difference.
Function.prototype.toString = () => "function";
console.log(`Seed ${seed}`);
let failed = 0, next = seed, left = 0, written = 0;
for (; next < seed + programs && failed < Number(options.failures); next++) {
  const text = program(new Choices(next)), before = run(text);
  let specialised = "", after: string;
  try { after = run(specialised = specialise(text, sources).text); } catch (error) { after = String(error); }
  written += text.length;
  left += specialised.length;
  if (before === after) continue;
  failed++;
  console.log(`\nDIFFERS seed ${next}\n${text}\n// Specialised:\n${specialised}\n// Before:\n${before}\n// After:\n${after}`);
}
// A tester whose programs lose nothing tests nothing.
console.log(`\n${next - seed - failed} pass\n${failed} fail\n${Math.round(100 - 100 * left / written)}% of the text left out`);
process.exitCode = failed ? 1 : 0;
