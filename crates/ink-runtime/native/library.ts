// Reads the runtime's C sources, and links the parts of them that a program uses.
//
// Sources are read as a list of top-level definitions. Starting from the program, each name that a
// definition mentions brings in the one that defines it. A comment above a function says which property
// of which object it is, and it comes in once the program or the runtime uses that property's name:
//
//   //: Array.prototype.at(1) *              a method with its `length` and the kinds it returns
//   //: get Map.prototype.size(0) I          a getter
//   //: new Map(0) MAP                       a constructor and the prototype of what it makes
//   //: new String(1) STRING S               the same, with what calling it without `new` returns
//   //: new ASYNC_FUNCTION.AsyncFunction(1) ASYNC_FUNCTION   a constructor that is not a global
//   //: ARRAY_ITERATOR.next(0) O             a method of a prototype that has no constructor
//   //= Math.PI 3.141592653589793            a constant: a number, text, a symbol as `@iterator`, or a prototype
//
// A line that ends in `//? MAP` is left out until something can make an object with that prototype, one that
// ends in `//? timer_start` until something uses that function, `//? SYM_toStringTag` that symbol, and
// `//? A_constructor` or `//? F_ASYNC` until the program itself mentions that property or kind of function.

import fs from "node:fs";
import path from "node:path";
import { onlyRecognises } from "./constructors.ts";
import { T } from "./lower.ts";
import { spelled } from "./spelled.ts";
import type { Program } from "./lower.ts";

interface Chunk { names: string[]; text: string; tokens: string[]; conditions: { needs: string[]; tokens: string[] }[]; prototype?: string; always: boolean; order: number; where: string }

export interface Builtin {
  code: string; id: string; holder: string; name: string; kind: "method" | "get" | "set" | "new"; length: number; proto?: string;
  /** What a call returns, and what `new` makes. */
  type(any: number): number;
  made: number;
  inline?: (args: { number: boolean; int: boolean }[], count: number) => { c: (args: string[]) => string; t: number } | undefined;
}
interface Constant { holder: string; name: string; value: string }

const letters: Record<string, number> = {
  U: T.undefined, N: T.null, B: T.bool, I: T.int, D: T.double | T.int, S: T.string, Y: T.symbol, G: T.bigint, A: T.array, F: T.function, O: T.object,
};

/** C for `Math` functions whose arguments are numbers. */
const arithmetic: Record<string, (args: string[]) => string> = {
  floor: ([x]) => `floor(${x})`, ceil: ([x]) => `ceil(${x})`, trunc: ([x]) => `trunc(${x})`, abs: ([x]) => `fabs(${x})`, sqrt: ([x]) => `sqrt(${x})`,
  round: ([x]) => `js_round(${x})`, sign: ([x]) => `js_sign(${x})`, sin: ([x]) => `sin(${x})`, cos: ([x]) => `cos(${x})`, tan: ([x]) => `tan(${x})`, atan: ([x]) => `atan(${x})`,
  atan2: ([y, x]) => `atan2(${y}, ${x})`, exp: ([x]) => `exp(${x})`, log: ([x]) => `log(${x})`, random: () => "js_random()", min: ([x, y]) => `js_min(${x}, ${y})`, max: ([x, y]) => `js_max(${x}, ${y})`, pow: ([x, y]) => `js_power(${x}, ${y})`,
};

const words = (text: string) => text.replace(/\bTEXT\((\w+)\)/g, "A_$1").replace(/"(?:[^"\\\n]|\\.)*"|'(?:[^'\\\n]|\\.)*'/g, " ").match(/[A-Za-z_]\w*/g) ?? [];

export class Library {
  chunks = new Map<string, Chunk>();
  always: Chunk[] = [];
  header: string;
  builtins: Builtin[] = [];
  constants: Constant[] = [];
  /** The prototypes that prototypes inherit from. */
  parents = new Map<string, string>();
  /** Names of globals that the program gives a value of its own. */
  replaced = new Set<string>();

  constructor(directory: string) {
    this.header = fs.readFileSync(path.join(directory, "ink.h"), "utf8");
    for (const file of fs.readdirSync(directory).filter(file => file.endsWith(".c")).sort()) this.#read(fs.readFileSync(path.join(directory, file), "utf8"), file);
  }

  #read(source: string, file: string) {
    for (const [, child, parent] of source.matchAll(/\bPARENT\((\w+), (\w+)\)[,;]/g)) this.parents.set(child, parent);
    const lines = source.split("\n");
    let notes: string[] = [];
    for (let at = 0; at < lines.length; at++) {
      const line = lines[at];
      if (line.startsWith("//:")) { notes.push(line.slice(3).trim()); continue; }
      if (line.startsWith("//=")) { const [, name, value] = line.match(/^\/\/=\s*(\S+)\s+(.*)$/)!; const symbol = name.match(/^(.*)\[Symbol\.(\w+)\]$/), dot = name.lastIndexOf("."); this.constants.push(symbol ? { holder: symbol[1], name: `@${symbol[2]}`, value } : { holder: name.slice(0, Math.max(dot, 0)), name: name.slice(dot + 1), value }); continue; }
      if (!line.trim() || line.startsWith("//")) continue;
      const start = at;
      if (line.startsWith("#if")) { while (!lines[at].startsWith("#endif")) at++; }
      else if (line.startsWith("#")) { while (lines[at].endsWith("\\")) at++; }
      else {
        let depth = 0;
        for (;; at++) {
          const bare = lines[at].replace(/"(?:[^"\\]|\\.)*"|'(?:[^'\\]|\\.)*'|\/\/.*$/g, "");
          for (const character of bare) depth += "{(".includes(character) ? 1 : "})".includes(character) ? -1 : 0;
          if (depth === 0 && /[;}]\s*$/.test(bare)) break;
          if (at + 1 >= lines.length) throw new Error(`${file}:${start + 1} does not end`);
        }
      }
      const text = lines.slice(start, at + 1).join("\n");
      this.#add(text, notes, `${file}:${start + 1}`);
      notes = [];
    }
  }

  #add(text: string, notes: string[], where: string) {
    const order = this.chunks.size + this.always.length;
    const conditions = [...text.matchAll(/^(.*)\/\/\?\s+(.+)$/gm)].map(match => ({ needs: match[2].trim().split(" "), tokens: words(match[1]) }));
    const code = text.replace(/\/\/.*$/gm, "");
    const chunk: Chunk = { names: [], text, tokens: words(text.replace(/^.*\/\/\?.*$/gm, "").replace(/\/\/.*$/gm, "")), conditions, always: false, order, where };
    const bare = code.replace(/__attribute__\s*\(\(.*?\)\)\)?/g, m => " ".repeat(m.length));
    if (/^#(include|if)|^(typedef|enum|struct|_Static_assert)\b/.test(text)) {
      if (text.startsWith("#if")) chunk.names = [...code.matchAll(/^[^\s#][^\n]*?\b(\w+)\s*\((?=[^\n]*\{$)/gm)].map(match => match[1]);
      if (!chunk.names.length) chunk.always = true;
    } else if (text.startsWith("#define")) chunk.names = [text.match(/^#define\s+(\w+)/)![1]];
    else {
      const head = bare.slice(0, /[={]/.exec(bare)?.index ?? bare.length);
      const fn = /\b(\w+)\s*\(/.exec(head);
      // A declaration of what is defined elsewhere.
      if (fn && !code.includes("{")) return;
      chunk.names = [fn ? fn[1] : head.match(/(\w+)\s*(?:\[[^\]]*\]\s*)*;?\s*$/)![1]];
      if (fn) chunk.prototype = `${code.slice(0, code.indexOf("{")).trim()};`;
    }
    if (chunk.always) this.always.push(chunk);
    for (const name of chunk.names) {
      if (this.chunks.has(name)) throw new Error(`${where}: ${name} is defined twice`);
      this.chunks.set(name, chunk);
    }
    for (const note of notes) this.#note(note, chunk.names[0], where);
  }

  #note(note: string, code: string, where: string) {
    const match = /^(?:(get|set|new)\s+)?([\w.]+?)(?:\[Symbol\.(\w+)\])?\((\d+)\)\s*(.*)$/.exec(note);
    if (!match) throw new Error(`${where}: cannot read "${note}"`);
    const [, kind = "method", full, symbol, length, rest] = match;
    const dot = full.lastIndexOf(".");
    const holder = symbol ? full : dot < 0 ? "" : full.slice(0, dot), name = symbol ? `@${symbol}` : full.slice(dot + 1);
    const [proto, returns] = kind === "new" ? rest.split(" ") : [undefined, rest];
    const kinds = [...returns ?? "*"], wrong = kinds.find(letter => letter !== "*" && !Object.hasOwn(letters, letter));
    if (wrong) throw new Error(`${where}: "${wrong}" is not a kind of value`);
    // Nothing here says what `new` makes other than that it is an object, and `new Object(list)` gives `list` itself.
    const t = kinds.includes("*") ? 0 : kinds.reduce((all, letter) => all | letters[letter], 0), made = proto === "ARRAY" ? T.array : T.object | T.array | T.function;
    const builtin: Builtin = { code, id: `B_${code}`, holder, name, kind: kind as Builtin["kind"], length: Number(length), proto, type: any => t || (kind === "new" ? made : any), made };
    if (holder === "Math" && arithmetic[name]) {
      const wanted = name === "random" ? 0 : ["min", "max", "pow", "atan2"].includes(name) ? 2 : 1;
      builtin.inline = (args, count) => count === wanted ? { c: arithmetic[name], t: T.double | T.int } : undefined;
    }
    this.builtins.push(builtin);
  }

  #find = (holder: string, name: string, kind: string) => this.builtins.find(each => each.holder === holder && each.name === name && each.kind === kind);
  function = (name: string) => this.#find("", name, "method") ?? this.#find("", name, "new");
  constructor_ = (name: string) => this.#find("", name, "new");
  global = (name: string) => this.function(name)?.id;
  /** The names of the globals, among them objects such as `Math`. */
  globals = () => [...this.builtins, ...this.constants].map(({ holder, name }) => holder === "" ? name : holder.split(".")[0]);
  member = (holder: string, name: string) => this.#find(holder, name, "method");
  prototypeOf = (name: string) => this.constructor_(name)?.proto;
  constant(holder: string, name: string): number | string | undefined {
    const found = this.constants.find(each => each.holder === holder && each.name === name);
    if (!found) return;
    return found.value.startsWith("@") ? `SYMBOL(SYM_${found.value.slice(1)})` : /^[-\d]/.test(found.value) ? Number(found.value) : undefined;
  }

  link(program: Program, roots: string[]): string {
    const used = new Set<Chunk>(), atoms = program.atoms, names = new Set<string>(), protos = new Set<string>(), installed = new Map<Builtin, true>();
    const needed = new Set<Builtin>(), symbols = new Set<string>(), shared = new Set<string>();
    const queue: { tokens: string[]; from: string }[] = [];
    const take = (tokens: string[], from: string) => queue.push({ tokens, from });
    /** What first brought in each definition, prototype and property name. */
    const reasons = new Map<string, string>();
    const because = (what: string, from: string) => { if (!reasons.has(what)) reasons.set(what, from); };
    // Properties of the global object are only those that the app itself names.
    const usesGlobal = program.code.includes("S->global"), written = new Set(atoms.names.keys());
    // Only these, and generators, give a program an iterator to call the methods of `Iterator` on.
    const iterates = ["Iterator", "iterator", "values", "keys", "entries", "matchAll"].some(name => atoms.names.has(name));
    // Any text of the program can name a property.
    for (const text of atoms.names.keys()) { names.add(text); because(`.${text}`, "the app"); }
    // So can the end of a path such as "%String.prototype.indexOf%", which a program takes apart itself.
    for (const text of [...atoms.names.keys()]) {
      const member = /^%?[A-Z]\w*(?:\.prototype)?\.(\w+)%?$/.exec(text)?.[1];
      if (member) { atoms.add(member); names.add(member); because(`.${member}`, "the app"); }
    }
    const takeBuiltin = (builtin: Builtin, from: string) => { if (!needed.has(builtin)) { needed.add(builtin); because(builtin.code, from); take([builtin.code], from); } };
    const code = `${program.tables}\n${program.code}`, ofProgram = new Set(words(code));
    const here = (name: string) => protos.has(name) || used.has(this.chunks.get(name)!) || (name.startsWith("SYM_") ? symbols.has(name.slice(4)) : /^[AF]_/.test(name) && ofProgram.has(name));
    const waiting: { needs: string[]; tokens: string[]; from: string }[] = [];
    const read = (token: string, from: string) => {
      if (token.startsWith("A_")) {
        const text = token.slice(2);
        if (/^\d+_/.test(text)) return;
        atoms.add(text);
        names.add(text);
        because(`.${text}`, from);
      } else if (/^PROTO_\w/.test(token)) {
        for (let proto: string | undefined = token.slice(6); proto; proto = this.parents.get(proto)) { protos.add(proto); because(`PROTO_${proto}`, from); }
      } else if (token.startsWith("SYM_")) {
        symbols.add(token.slice(4));
        names.add(`@${token.slice(4)}`);
        because(`.@${token.slice(4)}`, from);
      } else if (token.startsWith("FOR_")) {
        shared.add(token.slice(4));
        because(token, from);
      } else if (token.startsWith("INSTANCE_OF_")) {
        waiting.push({ needs: [token.slice(12)], tokens: ["js_inherits"], from });
      } else if (token.startsWith("B_")) {
        for (const builtin of this.builtins) if (builtin.id === token) takeBuiltin(builtin, from);
      } else {
        const chunk = this.chunks.get(token);
        if (!chunk || used.has(chunk)) return;
        used.add(chunk);
        because(token, from);
        take(chunk.tokens, token);
        waiting.push(...chunk.conditions.map(condition => ({ ...condition, from: token })));
      }
    };
    const drain = () => {
      while (queue.length || resume()) for (const { tokens, from } of queue.splice(0)) for (const token of tokens) read(token, from);
    };
    /** Takes the lines that were waiting for a kind of object. */
    const resume = () => {
      const ready = waiting.filter(each => each.needs.some(here));
      for (const each of ready) { waiting.splice(waiting.indexOf(each), 1); take(each.tokens, each.from); }
      return ready.length > 0;
    };
    take([...ofProgram], "the app"); take(roots, "the host");
    for (const chunk of this.always) take(chunk.tokens, "the runtime");
    drain();
    const constructors = new Map(this.builtins.filter(each => each.kind === "new").map(each => [each.name, each]));
    /** Whether an object with properties of its own can be reached at all. */
    const live = (holder: string): boolean => {
      if (holder === "Iterator.prototype" && !iterates && !protos.has("GENERATOR") && !needed.has(constructors.get("Iterator")!)) return false;
      if (holder === "") return usesGlobal;
      if (holder.endsWith(".prototype")) { const proto = constructors.get(holder.slice(0, -10))?.proto; if (!proto) throw new Error(`${holder} has no constructor`); return protos.has(proto); }
      if (/^[A-Z_]+$/.test(holder) && holder !== "JSON") return protos.has(holder);
      const constructor = constructors.get(holder);
      return constructor ? needed.has(constructor) : names.has(holder);
    };
    /** Methods of iterators with names that much else has, which wait for a program that names `Iterator`, or has generators. */
    const scarce = new Set(["constructor", "includes", "chunks", "windows"]);
    const asked = /\b(B_iterator_construct|start_generator)\b/.test(program.code);
    // A name that the program also sets is looked up, and until then it is what the language gives.
    const wanted = (each: { holder: string; name: string }) => each.holder === "" && this.replaced.has(each.name) || (each.holder === "" ? written : names).has(each.name) && live(each.holder) && !(each.holder === "Iterator.prototype" && scarce.has(each.name) && !asked);
    /** A constructor that programs only find through its prototype. */
    const hidden = (builtin: Builtin) => builtin.kind === "new" && builtin.holder !== "";
    const spelledOut = [...this.builtins, ...this.constants].filter(each => each.holder !== "" && !each.name.startsWith("@"));
    const joined = new Set(spelled(program.names.program.node, new Set(atoms.names.keys()), spelledOut.map(each => each.name)));
    const byPrototype = (builtin: Builtin) => builtin.kind === "new" && names.has("constructor") && protos.has(builtin.proto!) && ofProgram.has("A_constructor");
    const callsAny = ofProgram.has("A_constructor") && !onlyRecognises(program.names, written);
    // Other code changes with these, such as `Function.prototype`, which is a function only where `Function` is linked.
    const awaited = new Set([...this.chunks.values()].flatMap(chunk => chunk.conditions.flatMap(condition => condition.needs)));
    /** Constructors that the program can find but never calls. They have a name and a prototype, and no code. */
    let uncalled: Builtin[] = [];
    for (let again = true; again;) {
      again = false;
      for (const { holder, name } of spelledOut) if (joined.has(name) && !names.has(name) && live(holder)) { read(`A_${name}`, "a name put together as the app runs"); drain(); again = true; }
      for (const builtin of this.builtins) {
        // A constructor also comes in through its prototype's `constructor`.
        const reachable = !hidden(builtin) && wanted(builtin) || builtin.holder === "" && names.has(builtin.name) && !program.atoms.names.has(builtin.name) || (callsAny || awaited.has(builtin.code)) && byPrototype(builtin);
        if (installed.has(builtin) || !reachable) continue;
        installed.set(builtin, true); takeBuiltin(builtin, `.${builtin.name}`); drain(); again = true;
      }
      // A symbol that the program can read off `Symbol` needs a number.
      for (const constant of this.constants) {
        const symbol = constant.value.slice(1);
        if (!constant.value.startsWith("@") || symbols.has(symbol) || !wanted(constant)) continue;
        read(`SYM_${symbol}`, `.${constant.name}`); drain(); again = true;
      }
      if (!callsAny) uncalled = this.builtins.filter(builtin => byPrototype(builtin) && !needed.has(builtin));
      if (uncalled.length && !here("uncalled_construct")) { read("uncalled_construct", ".constructor"); drain(); again = true; }
    }
    if (process.env.INK_WHY) for (const wanted of process.env.INK_WHY.split(",")) {
      const path = [wanted];
      for (let from = reasons.get(wanted); from && !path.includes(from); from = reasons.get(from)) path.push(from);
      console.error(path.join(" < "));
    }

    // Numbers for strings, symbols and built-ins
    const descriptions = [...[...symbols].map(name => atoms.add(`Symbol.${name}`)), ...shared];
    const strings = [...atoms.names];
    const privates = [...new Set(code.match(/\bP_\d+_\w+/g) ?? [])];
    // The properties of elements come first, so that a short table gives their numbers.
    const props: string[] = here("host_commit") ? JSON.parse(fs.readFileSync(path.join(import.meta.dirname, "../../ink-protocol/src/props.json"), "utf8")) : [];
    const place = (text: string) => text === "" ? 0 : props.includes(text) ? 1 : 2;
    strings.sort(([a], [b]) => place(a) - place(b));
    const named = strings.filter(([text]) => place(text) === 1);
    const keys = ["NO_KEY", ...strings.map(([, name]) => name), ...[...symbols].map(name => `SYM_${name}`), ...[...shared].map(name => `FOR_${name}`), ...privates];
    const functions = new Map<string, Builtin>();
    for (const builtin of [...needed, ...uncalled]) if (!functions.has(builtin.code) || builtin.name.length < functions.get(builtin.code)!.name.length) functions.set(builtin.code, builtin);
    const keyOf = (name: string) => name.startsWith("@") ? `SYM_${name.slice(1)}` : atoms.names.get(name)!;
    const keyFor = (text: string) => {
      if (!atoms.names.has(text)) { strings.push([text, atoms.add(text)]); keys.splice(strings.length, 0, atoms.names.get(text)!); }
      return atoms.names.get(text)!;
    };
    const nameOf = (builtin: Builtin) => builtin.name.startsWith("@") ? `[Symbol.${builtin.name.slice(1)}]` : builtin.name;
    // Only a program that reads descriptors can come by an accessor and ask what it is called.
    const described = this.builtins.some(builtin => /^(getOwnPropertyDescriptors?|__lookup[GS]etter__)$/.test(builtin.name) && here(builtin.code));
    const calledBy = (builtin: Builtin) => described && (builtin.kind === "get" || builtin.kind === "set") ? `${builtin.kind} ${nameOf(builtin)}` : nameOf(builtin);
    for (const builtin of functions.values()) keyFor(calledBy(builtin));
    const prototypes = [...used].filter(chunk => chunk.prototype).map(chunk => chunk.prototype!);
    const holders = new Map<string, string[]>();
    const install = (holder: string, line: string) => { if (!holders.has(holder)) holders.set(holder, []); holders.get(holder)!.push(line); };
    const holderOf = (holder: string) => holder === "" ? "HOLDER_GLOBAL" : holder.endsWith(".prototype") ? `PROTO_${constructors.get(holder.slice(0, -10))!.proto}`
      : /^[A-Z_]+$/.test(holder) && holder !== "JSON" ? `PROTO_${holder}` : constructors.has(holder) ? `HOLDER_STATIC(PROTO_${constructors.get(holder)!.proto})` : `HOLDER_${holder.toUpperCase()}`;
    const kinds = { method: "INSTALL_VALUE", new: "INSTALL_VALUE", get: "INSTALL_GET", set: "INSTALL_SET" };
    for (const builtin of installed.keys()) if (!hidden(builtin)) install(holderOf(builtin.holder), `{ ${keyOf(builtin.name)}, ${kinds[builtin.kind]}, BUILTIN(B_${builtin.code}) }`);
    for (const builtin of [...needed, ...uncalled]) if (builtin.kind === "new" && names.has("constructor") && !this.#find(`${builtin.name}.prototype`, "constructor", "get")) install(`PROTO_${builtin.proto}`, `{ A_constructor, INSTALL_VALUE, BUILTIN(B_${builtin.code}) }`);
    for (const constant of this.constants) if (wanted(constant)) {
      const { value } = constant;
      const line = value === "undefined" ? "INSTALL_CONSTANT, UNDEFINED" : value.startsWith("PROTO_") ? `INSTALL_PROTO, ${value}` : value.startsWith("@") ? `INSTALL_CONSTANT, SYMBOL(SYM_${value.slice(1)})` : value.startsWith('"') ? `INSTALL_TEXT, ${keyFor(JSON.parse(value))}` : `INSTALL_CONSTANT, 0x${bitsOf(Number(value))}ull`;
      install(holderOf(constant.holder), `{ ${keyOf(constant.name)}, ${line} }`);
    }
    // An app can ask for a namespace, such as `console`, without naming a member of it.
    const namesGlobal = (name: string) => written.has(name) && (usesGlobal || ["js_global", "js_global_or_undefined"].some(read => program.code.includes(`${read}(A_${name})`)));
    for (const { holder } of [...this.builtins, ...this.constants]) {
      const space = holderOf(holder);
      if (space === `HOLDER_${holder.toUpperCase()}` && !holders.has(space) && namesGlobal(holder)) holders.set(space, []);
    }
    const spaces = [...new Set([...holders.keys()].map(holder => /^HOLDER_(?!STATIC|GLOBAL)(\w+)$/.exec(holder)?.[1]).filter(Boolean) as string[])];
    const chunks = [...used].sort((a, b) => a.order - b.order);
    // Asking whether something is a `Map` makes none, and without any the answer is known.
    const questions = [...new Set(code.match(/\bINSTANCE_OF_\w+/g) ?? [])].map(name => `#define ${name}(v) ${here(name.slice(12)) ? `js_inherits(v, PROTO_${name.slice(12)})` : "((void)(v), false)"}`);
    const isDefine = (chunk: Chunk) => chunk.text.startsWith("#define");
    const isFunction = (chunk: Chunk) => !!chunk.prototype;
    const present = (text: string) => text.replace(/^.*\/\/\?\s+(.+)\n/gm, (line, list) => list.trim().split(" ").some(here) ? line : "");
    // Says for the symbols of a release where a function is, with a blank line for each that is left out.
    const placed = ({ text, where }: Chunk) => {
      const [file, line] = where.split(":");
      return `#line ${line} "runtime/${file}"\n${text.replace(/^.*\/\/\?\s+(.+)$/gm, (line, list) => list.trim().split(" ").some(here) ? line : "")}`;
    };
    // Only a very large program has more names and sites, or a function with more parts, than its tables can hold.
    const wide = keys.length + program.sites >= 65535 || program.wide;
    return [
      ...wide ? ["#define Small u32", "#define Few u32"] : [],
      `#define GLOBAL_COUNT ${program.globals}`,
      `#define STRING_COUNT ${strings.length}`,
      `#define SITE_COUNT (RUNTIME_SITES + ${program.sites})`,
      present(this.header),
      ...chunks.filter(isDefine).map(chunk => chunk.text),
      ...this.always.map(chunk => chunk.text),
      `enum { ${keys.join(", ")}, ATOM_COUNT };`,
      `enum { ${[...functions.keys()].map(code => `B_${code}`).join(", ")}${functions.size ? ", " : ""}BUILTIN_COUNT };`,
      `enum { HOLDER_GLOBAL = PROTO_COUNT * 2, ${spaces.map(space => `HOLDER_${space}, `).join("")}HOLDER_COUNT };`,
      ...spaces.length ? [`#define NAMESPACES ${spaces.map(space => `{ ${atoms.names.get(this.constants.concat(this.builtins as never).find(each => each.holder.toUpperCase() === space)!.holder)}, HOLDER_${space} }`).join(", ")}`] : [],
      ...props.length ? [
        `#define FIRST_PROP ${named[0]?.[1] ?? "NO_KEY"}`,
        `static const u8 prop_numbers[] = { ${named.map(([text]) => props.indexOf(text) + 1).join(", ") || 0} };`,
      ] : [],
      ...questions, ...prototypes, "static void run_program(void);", program.tables,
      `static const Builtin builtins[] = {\n${[...functions.values()].map(each => `  { ${uncalled.includes(each) ? "uncalled_construct" : each.code}, ${keyFor(calledBy(each))}, ${each.length}, ${each.length}, ${each.kind === "new" ? `F_CONSTRUCTOR | F_BUILTIN | PROTO_${each.proto} << 8` : "F_BUILTIN"} },`).join("\n")}\n};`,
      `static const Install installs[] = {\n${[...holders].map(([holder, lines]) => `  { 0, INSTALL_HOLDER, ${holder} },\n${lines.map(line => `  ${line},`).join("\n")}`).join("\n")}\n  { 0, INSTALL_HOLDER, HOLDER_COUNT },\n};`,
      `static const u8 atom_text[] = {\n${strings.map(([text]) => bytesOf(text)).join("\n")}\n};`,
      `static const Small symbol_descriptions[] = { ${descriptions.map(name => `${name}, `).join("")}0 };`,
      `#define SYMBOL_COUNT ${descriptions.length}`,
      `#define NAMED_SYMBOLS ${shared.size}`,
      ...chunks.filter(chunk => !isDefine(chunk) && !isFunction(chunk)).map(chunk => present(chunk.text)),
      ...chunks.filter(isFunction).map(placed), '#line 1 "app.c"',
      program.code,
    ].join("\n");
  }
}

function bitsOf(value: number): string {
  const view = new DataView(new ArrayBuffer(8));
  view.setFloat64(0, value);
  return view.getBigUint64(0).toString(16);
}

/** A string's length and characters: Latin-1, or UTF-16 when the length's low bit is set. */
function bytesOf(text: string): string {
  const wide = /[^\0-\xff]/.test(text), bytes: number[] = [];
  let length = text.length * 2 + Number(wide);
  for (; length > 127; length >>>= 7) bytes.push(length & 127 | 128);
  bytes.push(length);
  for (let at = 0; at < text.length; at++) { const unit = text.charCodeAt(at); bytes.push(unit & 255); if (wide) bytes.push(unit >> 8); }
  return `${bytes.join(",")},`;
}
