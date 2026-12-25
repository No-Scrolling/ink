// Writes random programs of components and functions, specialises them as a release does, and shrinks the
// ones which then show something else, or an element that the pass did not find. Both run in Bun, because the pass turns JavaScript into JavaScript.
// Usage: bun test/random/components.ts [--programs N] [--seed N] [--failures N] [--print]
import { parseArgs } from "node:util";
import { specialise } from "../../crates/ink-runtime/native/specialise";
import { Choices, smaller } from "./generate";

const { values: options } = parseArgs({
  options: {
    programs: { type: "string", default: "20000" },
    seed: { type: "string", default: String(Math.floor(Date.now() / 1000)) },
    failures: { type: "string", default: "3" },
    print: { type: "boolean" },
  },
});

// The modules that the pass knows by their paths, and a renderer that writes elements as text.
const framework = `// packages/ink/src/fiber/element.ts
var ELEMENT = Symbol.for("react.transitional.element"), Fragment = Symbol.for("react.fragment");
function element(type, key, props) { return { $$typeof: ELEMENT, type, key: key === void 0 ? null : "" + key, props }; }
function jsx(type, incoming, key) {
  let props = incoming ?? {};
  if (props.key !== void 0) { let { key: spread, ...rest } = props; if (key === void 0) key = spread; props = rest; }
  return element(type, key, props);
}
function createElement(type, config, ...children) {
  let props = {}, key;
  for (let name in config) if (name === "key") key = config[name]; else props[name] = config[name];
  if (children.length) props.children = children.length === 1 ? children[0] : children;
  return element(type, key, props);
}
function cloneElement(source, config, ...children) {
  let props = { ...source.props }, key = source.key;
  for (let name in config) if (name === "key") key = config[name]; else props[name] = config[name];
  if (children.length) props.children = children.length === 1 ? children[0] : children;
  return element(source.type, key, props);
}
// packages/ink/src/fiber/memo.ts
function memo(type, compare) { return { $$typeof: Symbol.for("react.memo"), type, compare }; }
// packages/ink/src/fiber/core.ts
var fuel = 0, hosts = [];
function tick() { if (--fuel < 0) throw Error("fuel"); }
function show(value, depth) {
  tick();
  if (depth > 12) return "deep";
  let each = (item) => show(item, depth + 1), fields = (object, between) => Object.keys(object).filter((name) => object[name] !== void 0).sort().map((name) => name + between + each(object[name]));
  if (typeof value === "function") return "function:" + each(value());
  if (value === null || typeof value !== "object") return typeof value === "string" ? JSON.stringify(value) : Object.is(value, -0) ? "-0" : String(value);
  if (Array.isArray(value)) return "[" + value.map(each).join() + "]";
  if (value.$$typeof !== ELEMENT) return value.$$typeof ? "memo" : "{" + fields(value, ":").join() + "}";
  let { type, key, props } = value;
  if (typeof type === "function") return each(type(props));
  if (type.$$typeof) { type.compare?.(props, props); return each(type.type(props)); }
  hosts.push({ type: String(type), props: Object.keys(props).filter((name) => props[name] !== void 0) });
  return "<" + [String(type) + "#" + key, ...fields(props, "=")].join(" ") + ">";
}
// packages/ink/src/table.ts
var shared = {};
function find(name) { return shared[name]; }
// app.js
var Tag = "Tag", output = [], given = JSON.parse('{"a":"b","b":"size","c":null,"size":2}');
function log(value) { output.push(show(value, 0)); return value; }
`;
const sources = {
  modules: new Set([...framework.matchAll(/^\/\/ (.+)$/gm)].map(([, path]) => path)),
  own: (module: string) => module.startsWith("packages/"),
};

const names = ["a", "b", "c", "size", "children", "href"];
const literals = ["void 0", "null", "!0", "!1", "0", "1", "-1", "2.5", '""', '"x"', '"Box"', '"a longer text that is more than forty characters"', "NaN", "-0"];

/** `spreads` are objects, and `elements` are the results of `jsx`. */
interface Scope { values: string[]; spreads: string[]; elements: string[] }
interface Callable { name: string; parameters: number; /** The properties of its first parameter, if that is an object. */ options?: string[] }

class Generator {
  private readonly lines: string[] = [];
  private readonly components: string[] = [];
  private readonly functions: Callable[] = [];
  private readonly variables: string[] = [];
  /** Whether there is an object which code anywhere adds to by name and looks up in by any value, and one of Ink's own. */
  private readonly table: boolean;
  private readonly shared: boolean;
  private count = 0;
  /** Uses that the pass cannot follow, which leave it little to do, are in some programs only. */
  private readonly escapes: boolean;

  constructor(private readonly choices: Choices) { this.escapes = this.rarely(4); this.table = this.rarely(4); this.shared = this.rarely(4); }

  private rarely(count: number) { return this.choices.chance(count); }
  private fresh(prefix: string) { return `${prefix}${this.count++}`; }
  private several<T>(most: number, write: () => T) { return Array.from({ length: this.choices.next(most + 1) }, write); }

  program(): string {
    const none: Scope = { values: [], spreads: [], elements: [] };
    if (this.table) this.lines.push(`var table = { ${this.rarely(2) ? `a: ${this.literal()}` : ""} };`);
    for (let left = 4 + this.choices.next(8); left > 0; left--) [this.component, this.component, this.component, this.component, this.callable, this.callable, this.variable, this.object][this.choices.next(8)].call(this);
    const shown = Array.from({ length: 1 + this.choices.next(4) }, () => `() => log(${this.element(none, 3)})`);
    return `${framework}${this.lines.join("\n")}\nfor (const show of [${shown.join(", ")}]) try { fuel = 3000; show(); } catch (error) { output.push("throws " + error.name); }\n__inkPost(output.join("\\n"), hosts);\n`;
  }

  private literal() { return this.choices.pick(literals); }

  private variable() {
    const name = this.fresh("v");
    this.lines.push(`${this.choices.pick(["const", "var", "let"])} ${name} = ${this.rarely(8) ? "() => () => " : ""}${this.literal()};`);
    this.variables.push(name);
    if (!this.rarely(3)) return;
    const next = this.fresh("set");
    this.lines[this.lines.length - 1] = `var ${name} = ${this.literal()};\nfunction ${next}(value) { ${name} = value; return ${name}; }`;
    if (this.rarely(2)) this.functions.push({ name: next, parameters: 1 });
  }

  private object() {
    const name = this.fresh("o"), keys = names.slice(0, 1 + this.choices.next(3));
    this.lines.push(`var ${name} = { ${keys.map(key => `${key}: ${this.literal()}`).join(", ")} };`);
    if (this.rarely(6)) this.lines.push(`${name}.${this.choices.pick(keys)} = ${this.literal()};`);
    this.variables.push(...keys.map(key => `${name}.${key}`), `${name}.none`);
  }

  private value(scope: Scope, depth: number): string {
    if (depth <= 0 || this.rarely(3)) {
      // What comes from outside can be anything to the pass.
      if (this.rarely(10)) return `given.${this.choices.pick(names)}`;
      const known = [...scope.values, ...this.variables];
      return known.length && this.rarely(2) ? this.choices.pick(known) : this.literal();
    }
    const value = () => this.value(scope, depth - 1);
    if (this.shared && this.rarely(8)) return `find(given.${this.choices.pick(["a", "b"])})`;
    if (this.table && this.rarely(8)) {
      const key = () => `[${this.rarely(2) ? `given.${this.choices.pick(names)}` : value()}]`;
      return [`table${key()}`, `table${key()}?.(${value()})`, `(delete table${this.rarely(2) ? `.${this.choices.pick(names)}` : key()})`, `({ ...table })${key()}`, "Object.values(table)", `(${value()} in table)`][this.choices.next(6)];
    }
    switch (this.choices.next(21)) {
      case 0: case 1: case 2: case 3: return this.element(scope, depth);
      case 4: case 5: case 6: return this.call(scope, depth);
      case 7: return `(${value()} ? ${value()} : ${value()})`;
      case 8: return `(${value()} && ${value()})`;
      case 9: return `(${value()} || ${value()})`;
      case 10: return `(${value()} ?? ${value()})`;
      case 11: return `(${value()} ${this.choices.pick(["===", "!==", "==", "!="])} ${value()})`;
      case 12: return `(${value()} ${this.choices.pick(["+", "-", "*", "<", ">", "|", "&"])} ${value()})`;
      case 13: return `!${value()}`;
      case 14: return `(typeof ${value()} === ${this.choices.pick(['"undefined"', '"string"', '"object"', '"number"', '"function"'])})`;
      case 15: return `(${this.rarely(3) ? "{}" : value()})${this.choices.pick([`?.${this.choices.pick(names)}`, `?.[${value()}]`, `[${value()}]`])}${this.several(2, () => this.link(value)).join("")}`;
      case 16: return `(${this.rarely(4) ? "() => " : ""}() => ${value()})`;
      case 17: return `[${this.several(2, value).join(", ")}]`;
      case 18: return `({ ${names.slice(0, this.choices.next(3)).map(name => `${name}: ${value()}`).join(", ")} })`;
      // An object that may not be there.
      case 19: return `(given.${this.choices.pick(names)} ? { a: ${value()} } : ${this.choices.pick(["null", "void 0", value()])})?.a${this.several(1, () => this.link(value)).join("")}`;
      default: return `log(${value()})`;
    }
  }

  /** What a chain goes on with. */
  private link(value: () => string): string {
    switch (this.choices.next(6)) {
      case 0: return `.${this.choices.pick(names)}`;
      case 1: return `?.(${value()})`;
      case 2: return `(${value()})`;
      case 3: return `?.[${value()}]`;
      default: return `?.${this.choices.pick(names)}`;
    }
  }

  private call(scope: Scope, depth: number): string {
    if (!this.functions.length) return this.value(scope, depth - 1);
    const { name, parameters, options: keys } = this.choices.pick(this.functions), value = () => this.value(scope, depth - 1);
    const rest = Array.from({ length: Math.max(0, parameters - (keys ? 1 : 0) - (this.rarely(5) ? 1 : 0)) }, value);
    if (keys) return `${name}(${[`{ ${keys.filter(() => this.rarely(2)).map(key => `${key}: ${value()}`).join(", ")} }`, ...rest].join(", ")})`;
    if (this.escapes && this.rarely(10)) return `[${value()}, ${value()}].map(${name})`;
    if (this.escapes && this.rarely(20)) return `${name}(...[${value()}, ${value()}])`;
    const other = this.functions.filter(each => !each.options);
    return `${this.rarely(12) ? `(${value()} ? ${name} : ${this.choices.pick(other).name})` : name}(${rest.join(", ")})`;
  }

  /** What an element is given. */
  private properties(scope: Scope, depth: number): string {
    return `{ ${this.several(3, () => {
      const name = this.choices.pick(names), value = () => this.value(scope, depth - 1);
      switch (this.choices.next(14)) {
        case 11: return `...(${value()} && { ${name}: ${value()} })`;
        case 12: return `...(${value()} ? { ${name}: ${value()} } : ${this.choices.pick(["{}", "null", `{ ${this.choices.pick(names)}: 1 }`])})`;
        case 13: return `key: ${this.choices.next(3)}`;
        default: return scope.spreads.length && this.rarely(8) ? `...${this.choices.pick(scope.spreads)}` : `${name}: ${value()}`;
      }
    }).join(", ")} }`;
  }

  private element(scope: Scope, depth: number): string {
    if (this.escapes && scope.elements.length && this.rarely(3)) {
      const element = this.choices.pick(scope.elements), name = this.choices.pick(names);
      return [`${element}.props.${name}`, `cloneElement(${element}, ${this.properties(scope, 1)})`, `createElement(${element}.type, { ...${element}.props, ${name}: ${this.value(scope, 1)} })`,
        `({ ...${element}, props: { ...${element}.props, ${name}: ${this.value(scope, 1)} } })`][this.choices.next(4)];
    }
    const component = this.components.length ? this.choices.pick(this.components) : '"Box"';
    if (this.escapes && this.rarely(20)) return component;
    const type = this.rarely(6) ? this.choices.pick(['"Box"', "Tag", "Fragment"]) : this.rarely(10) ? `${this.value(scope, 1)} ? ${component} : "Box"` : component;
    if (this.rarely(3)) return `createElement(${type}, ${this.rarely(6) ? "null" : this.properties(scope, depth)}${this.several(2, () => `, ${this.value(scope, depth - 1)}`).join("")})`;
    return `jsx(${type}, ${this.properties(scope, depth)}${this.rarely(10) ? ', "k"' : ""})`;
  }

  /** The statements of a function that is given `scope`. */
  private body(scope: Scope, depth: number, start: string[]): string {
    const inner: Scope = { values: [...scope.values], spreads: [...scope.spreads], elements: [...scope.elements] };
    const lines = ["tick();", ...start, ...this.several(3, () => {
      const name = this.fresh("x"), value = (size: number) => this.value(inner, size);
      let line: string, held = name;
      if (this.shared && this.rarely(4)) return `shared.${this.choices.pick(names)} = ${value(1)};`;
      if (this.table && this.rarely(4)) return `table${this.rarely(4) ? `[${value(1)}]` : `.${this.choices.pick(names)}`} = ${value(1)};`;
      switch (this.choices.next(8)) {
        case 0: return `if (${value(1)}) return ${value(2)};`;
        case 1: return `log(${value(1)});`;
        case 2: line = `let ${name}; if (${value(1)}) ${name} = ${value(1)}; else ${name} = ${value(1)};`; break;
        case 3: line = `if (${value(1)}) { var ${name} = ${value(1)}; log(${name}); }`; break;
        case 4: {
          const parameter = this.fresh("p");
          line = `function ${name}(${parameter}) { return ${this.value({ ...inner, values: [...inner.values, parameter] }, 2)}; }`;
          held = `${name}(${this.value(inner, 0)})`;
          break;
        }
        case 5:
          line = `let ${name} = { a: ${value(1)}, b: ${value(1)} };${this.rarely(3) ? ` ${name}.a = ${value(1)};` : ""}${this.rarely(5) ? ` log(${name});` : ""}`;
          inner.values.push(`${name}.b`, `${name}.c`);
          inner.spreads.push(name);
          held = `${name}.a`;
          break;
        case 6:
          line = `const ${name} = jsx(${this.components.length ? this.choices.pick(this.components) : '"Box"'}, ${this.properties(inner, 1)});`;
          inner.elements.push(name);
          break;
        default: line = `${this.choices.pick(["const", "let", "var"])} ${name} = ${value(2)};`;
      }
      inner.values.push(held);
      return line;
    }), `return ${this.value(inner, depth)};`];
    return `{\n  ${lines.join("\n  ")}\n}`;
  }

  /** A pattern that takes some properties, whose names it adds to `scope`. */
  private pattern(scope: Scope, keys: string[], rest: boolean): string {
    const parts = keys.map(key => {
      const name = this.fresh("q");
      scope.values.push(name);
      return `${key}: ${name}${this.rarely(3) ? ` = ${this.literal()}` : ""}`;
    });
    if (rest) { const name = this.fresh("rest"); parts.push(`...${name}`); scope.spreads.push(name); scope.values.push(`${name}.a`); }
    return `{ ${parts.join(", ")} }`;
  }

  private callable() {
    const name = this.fresh("f"), scope: Scope = { values: [], spreads: [], elements: [] }, keys = this.rarely(3) ? names.filter(() => this.rarely(2)) : undefined;
    const parameters = this.several(3, () => this.fresh("p")), start: string[] = [], list = [...parameters.map(each => this.rarely(5) ? `${each} = ${this.literal()}` : each)];
    scope.values.push(...parameters);
    if (keys) {
      const whole = this.fresh("p");
      if (this.rarely(4)) { list.unshift(whole); scope.values.push(...keys.map(key => `${whole}.${key}`), `${whole}.none`); }
      else list.unshift(this.pattern(scope, keys, false));
    }
    if (this.escapes && this.rarely(10)) start.push("log(arguments.length);");
    if (parameters.length && this.rarely(8)) start.push(`if (${parameters[0]} === 1) return ${name}(${[...keys ? ["{}"] : [], ...parameters.map(() => this.literal())].join(", ")});`);
    if (parameters.length && this.rarely(10)) start.push(`${parameters[0]} = ${this.literal()};`);
    const text = `(${list.join(", ")}) ${this.body(scope, 2, start)}`;
    this.lines.push(this.rarely(4) ? `var ${name} = function${text};` : `function ${name}${text}`);
    this.functions.push({ name, parameters: list.length, options: keys });
  }

  private component() {
    const name = this.fresh("C"), scope: Scope = { values: [], spreads: [], elements: [] }, keys = names.filter(() => this.rarely(2)), rest = this.rarely(3);
    let parameter = "", start: string[] = [];
    switch (this.choices.next(4)) {
      case 0: case 1: parameter = this.pattern(scope, keys, rest); break;
      case 2: parameter = this.fresh("p"); scope.values.push(...keys.map(key => `${parameter}.${key}`)); if (rest) scope.spreads.push(parameter); break;
      case 3: parameter = this.fresh("p"); start = [`let ${this.pattern(scope, keys, rest)} = ${parameter};`]; break;
    }
    const body = this.body(scope, 3, start);
    this.lines.push([`function ${name}(${parameter}) ${body}`, `var ${name} = (${parameter}) => ${body};`, `var ${name} = function(${parameter}) ${body};`][this.choices.next(3)]);
    this.components.push(name);
    if (this.rarely(6)) this.lines.push(`${name}.displayName = "${name}";`);
    if (!this.rarely(4)) return;
    const made = this.fresh("M");
    this.lines.push(`var ${made} = ${this.rarely(3) ? name : `/* @__PURE__ */ memo(${name}${this.rarely(8) ? ", (left) => log(left.a)" : ""})`};`);
    this.components.push(made);
  }
}

/** What a program shows, or why it does not run, and the elements of the host that it shows. */
function run(text: string): { shown: string; hosts: { type: string; props: string[] }[] } {
  let result = { shown: "nothing", hosts: [] };
  try {
    new Function("__inkPost", `"use strict";\n${text}`)((shown: string, hosts: []) => { result = { shown, hosts }; });
  } catch (error) { result.shown = `does not run: ${error}`; }
  return result;
}

function compare(choices: number[]): { text: string; next: string; before: string; after: string } | undefined {
  const text = new Generator(new Choices(0, choices)).program(), { shown: before, hosts } = run(text);
  let next = "", after: string;
  try {
    const { text: left, elements } = specialise(text, sources);
    next = left;
    after = run(next).shown;
    // A release leaves out what the host needs only for elements that are not there.
    const missed = hosts.find(host => !host.type.startsWith("Symbol(") && !elements.some(({ type = host.type, props }) => type === host.type && host.props.every(name => props?.has(name) ?? true)));
    if (missed) after += `\nwithout ${JSON.stringify(missed)}`;
  } catch (error) { after = String(error); }
  return before === after ? undefined : { text, next, before, after };
}

const app = (text: string) => text.slice(text.indexOf("// app.js\n"));
const seed = Number(options.seed), programs = Number(options.programs);
if (options.print) {
  console.log(app(new Generator(new Choices(seed)).program()));
  process.exit();
}
// Leaving out a part of a function that is shown as text is no difference.
Function.prototype.toString = () => "function";
console.log(`Seed ${seed}`);
let failed = 0, next = seed;
for (; next < seed + programs && failed < Number(options.failures); next++) {
  const choices = new Choices(next);
  new Generator(choices).program();
  let found = compare(choices.made), best = choices.made;
  if (!found) continue;
  failed++;
  for (let progress = true; progress;) {
    progress = false;
    for (const candidate of smaller(best)) {
      const result = compare(candidate);
      if (!result || result.text.length >= found.text.length) continue;
      [found, best, progress] = [result, candidate, true];
      break;
    }
  }
  console.log(`\nDIFFERS seed ${next}\n${app(found.text)}\n// Specialised:\n${app(found.next)}\n// Before:\n${found.before}\n// After:\n${found.after}`);
}
console.log(`\n${next - seed - failed} pass\n${failed} fail`);
process.exitCode = failed ? 1 : 0;
