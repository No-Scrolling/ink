// Writes the C of a program's functions.
//
// Every function is lowered over and over until the types found for variables, parameters and results
// stop growing, and the text of the last round is kept. A type is the set of kinds a value can have, and
// decides whether C holds it as a double, an int, a bool or a `Value`. No kind at all means that nothing has
// been found to set it yet. If that is still so when nothing grows any more, it can be of any kind.

import { compileRegExp } from "./regexp.ts";
import { asksForGlobal, direct, keyText, type Binding, type Func, type Node, type Resolution, type Scope } from "./scope.ts";
import type { Builtin, Library } from "./library.ts";

/** Has a program check, as it runs, that each value is of a kind which the compiler found. For tests: see README.md. */
const CHECKS_TYPES = !!process.env.INK_CHECK;

export const T = { undefined: 1, null: 2, bool: 4, int: 8, double: 16, string: 32, symbol: 64, bigint: 128, array: 256, function: 512, object: 1024 };
const NUMBER = T.int | T.double, NULLISH = T.undefined | T.null, OBJECT = T.array | T.function | T.object, EVERY = 2047;

/** Text that `choose` fills in once it knows how C holds the result. */
type Line = string | { text: string };
type Rep = "val" | "num" | "int" | "bool";
/** A C expression without side effects. `mutable` names a variable whose later writes would change it. */
interface Op { c: string; t: number; rep: Rep; constant?: unknown; mutable?: Binding; /** It may be the symbol of an empty memo slot instead. */ slot?: boolean }

const disposes = (node: Node) => node.kind === "using" || node.kind === "await using";
const within = (t: number, set: number) => t !== 0 && (t & ~set) === 0;
const repOf = (t: number): Rep => within(t, T.int) ? "int" : within(t, NUMBER) ? "num" : within(t, T.bool) ? "bool" : "val";
const cType = { val: "Value", num: "double", int: "i32", bool: "bool" };

/** What `c` of React Compiler's runtime wraps its array in: one of its given length, that only this component reads and writes. */
const MEMO_SLOTS = "__inkSlots";

export class Unsupported extends Error {
  constructor(what: string, node?: Node) { super(`${what}${node?.start === undefined ? "" : ` at ${node.start}`}`); }
}

interface Context {
  kind: "loop" | "block" | "try" | "finally" | "iterator";
  labels: string[];
  id: number;
  breaks?: boolean;
  continues?: boolean;
  exits?: { jump: () => void }[];
}

export interface Program {
  /** What the runtime needs to see before its functions: the program's prototypes, and what its functions and literals are. */
  tables: string;
  code: string;
  atoms: Atoms;
  sites: number;
  /** Whether a function has more parameters than 8 bits count, or captures more than 16 bits do. */
  wide: boolean;
  globals: number;
  names: Resolution;
  /** What the program calls each of its functions, by the number that C has for it. */
  functions: Map<number, string>;
}

/** The strings and symbols of a program, by the C name of their number. */
export class Atoms {
  names = new Map<string, string>([["", "EMPTY"]]);
  add(text: string): string {
    let name = this.names.get(text);
    if (!name) this.names.set(text, name = /^[A-Za-z_$][\w$]*$/.test(text) ? `A_${text}` : `A_${this.names.size}_${text.replace(/\W+/g, "_").slice(0, 20)}`);
    return name;
  }
}

export function lower(ast: Node, names: Resolution, library: Library, entries?: number[][]): Program {
  const atoms = new Atoms();
  const types = new Map<Binding, number>(), results = new Map<Func, number>(), parameters = new Map<Func, number[]>();
  let changed = false;
  const join = <K>(map: Map<K, number>, key: K, t: number) => {
    const old = map.get(key) ?? 0;
    if ((old | t) !== old) { map.set(key, old | t); changed = true; }
  };

  // Without a BigInt anywhere in the program, arithmetic can only give numbers.
  const bigints = hasBigInt(ast);
  const ANY = bigints ? EVERY : EVERY & ~T.bigint;
  /** What this round read or returned before anything was found to set it. */
  const unset = new Set<() => void>();
  /** The type of what a map holds, which has to be known by the end. */
  const settled = <K>(map: Map<K, number>, key: K): number => {
    const t = map.get(key) ?? 0;
    if (!t) unset.add(() => join(map, key, ANY));
    return t;
  };

  const ids = new Map<Binding, number>();
  names.bindings.forEach((binding, index) => ids.set(binding, index));
  const called = new Set<Func>();
  /** The functions that each function calls without going through a value. */
  const calls = new Map<Func, Set<Func>>();
  const needsClosure = (func: Func) => func.escapes || func.captures.length > 0 || !!func.binding?.checked;

  /** The variables that hold a component's memo slots, with how many there are. */
  const memos = findMemos(ast, names);
  /** What is written to each slot of a variable. */
  const slotTypes = new Map<string, number>();

  let sites = 0;
  let out: Line[] = [];
  let counter = 0;
  const data: string[] = [];
  const literals = new Map<string, { at: number; row: string }>(), infos = new Map<Func, number>();
  let literalsLength = 0, infosLength = 0;

  /** The place in the text of what is being lowered, which each line of C ends with for `compile.ts`. */
  let at = 0;
  const emit = (line: string) => { out.push(`${line}//@${at}`); };
  const capture = (body: () => void): Line[] => { const outer = out; out = []; body(); const lines = out; out = outer; return lines; };
  const fresh = (prefix = "t") => `${prefix}${++counter}`;

  // Operands

  const op = (c: string, t: number, rep: Rep = "val"): Op => ({ c, t, rep });
  const undefinedOp = op("UNDEFINED", T.undefined);
  /** The global object as `this` outside functions, which puts what the program names on it. */
  const globalObject = () => { atoms.add("globalThis"); return op("S->global", T.object); };
  const text = (value: string): Op => ({ c: `TEXT_OF(${atoms.add(value)})`, t: T.string, rep: "val", constant: value });
  const numeral = (value: number): Op => {
    if (Number.isInteger(value) && value >= -2147483648 && value <= 2147483647 && !Object.is(value, -0)) {
      return { c: value === -2147483648 ? "(-2147483647 - 1)" : String(value), t: T.int, rep: "int", constant: value };
    }
    const c = Object.is(value, -0) ? "-0.0" : Number.isNaN(value) ? "NAN" : value === Infinity ? "INFINITY" : value === -Infinity ? "(-INFINITY)" : /[.e]/.test(String(value)) ? String(value) : `${value}.0`;
    return { c, t: T.double, rep: "num", constant: value };
  };
  const truth = (value: boolean): Op => ({ c: value ? "true" : "false", t: T.bool, rep: "bool", constant: value });

  /** The same value held another way. Only for kinds that the way can hold. */
  function as(o: Op, rep: Rep): string {
    if (o.rep === rep) return o.c;
    if (rep === "val") {
      if (o.rep === "bool") return o.constant === undefined ? `boolean(${o.c})` : o.constant ? "JS_TRUE" : "JS_FALSE";
      return `${o.rep === "int" ? "integer" : "number"}(${o.c})`;
    }
    if (rep === "num") return o.rep === "int" ? (o.constant === undefined ? `(double)${o.c}` : `${o.constant}.0`) : o.rep === "val" ? `to_double(${o.c})` : `(double)${o.c}`;
    if (rep === "int") return o.rep === "val" ? `(i32)to_double(${o.c})` : `(i32)${o.c}`;
    return o.rep === "val" ? `(${o.c} & 1)` : `(${o.c} != 0)`;
  }
  const val = (o: Op) => as(o, "val");

  function temp(c: string, t: number, rep: Rep, checked = t): Op {
    const name = fresh();
    emit(`${cType[rep]} ${name} = ${c};`);
    // Keys and methods to call are not values yet.
    if (CHECKS_TYPES && rep === "val" && !/^js_(key|atom|method)\(/.test(c)) emit(`js_expect(${name}, ${checked});`);
    return op(name, t, rep);
  }
  const value = (c: string, t = ANY) => temp(c, t, "val");
  /** Any operand as a double, converting it as `Number` does if it is something else. */
  const num = (o: Op): string => within(o.t, NUMBER) ? as(o, "num") : temp(`js_number(${val(o)})`, T.double, "num").c;
  const int32 = (o: Op): string => within(o.t, T.int) ? as(o, "int") : temp(within(o.t, NUMBER) ? `to_int32(${as(o, "num")})` : `to_int32(js_number(${val(o)}))`, T.int, "int").c;

  function truthy(o: Op): string {
    if (o.constant !== undefined) return o.constant ? "true" : "false";
    if (o.rep === "bool") return o.c;
    if (o.rep === "int") return `(${o.c} != 0)`;
    if (o.rep === "num") return `js_true_number(${o.c})`;
    if (within(o.t, NULLISH)) return "false";
    if (within(o.t, OBJECT | T.symbol)) return "true";
    if (within(o.t, OBJECT | NULLISH)) return `is_object(${o.c})`;
    if (within(o.t, T.bool | NULLISH)) return `(${o.c} == JS_TRUE)`;
    return `js_truthy(${o.c})`;
  }

  // The function being lowered

  let func: Func;
  let contexts: Context[] = [];
  let returns: { rep: Rep; label?: string };
  let locals = new Map<Binding, string>();
  let volatiles = new Set<Binding>();

  const typeOf = (binding: Binding) => types.get(binding) ?? 0;
  const localName = (binding: Binding) => `v${ids.get(binding)}_${binding.name.replace(/\W/g, "_")}`;

  /** Where a binding's value is, as C that can be read or assigned. */
  function place(binding: Binding): { c: string; rep: Rep } {
    if (binding.storage === "global") return { c: `G(${binding.global})`, rep: "val" };
    let at: string;
    if (binding.func === func) {
      at = localName(binding);
      const rep = binding.storage === "cell" || binding.checked ? "val" : repOf(typeOf(binding));
      locals.set(binding, cType[rep]);
      if (binding.storage !== "cell") return { c: at, rep };
    } else {
      const index = func.captures.indexOf(binding);
      if (index < 0) throw new Error(`${binding.name} is not captured by ${func.name || "a function"}`);
      at = `CAPTURED(${index})`;
      if (binding.storage !== "cell") return { c: at, rep: "val" };
    }
    return { c: `CELL(${at})`, rep: "val" };
  }
  /** A function's own name stands for the closure that is running. */
  const isSelf = (binding: Binding) => binding.known === func && binding.storage === "local" && !func.captures.includes(binding);
  function selfValue(): Op {
    if (!func.selfUsed) { func.selfUsed = true; changed = true; }
    return op("object(self)", T.function);
  }

  function read(binding: Binding): Op {
    if (binding.constant) return expression(binding.constant);
    if (isSelf(binding)) return selfValue();
    const { c, rep } = place(binding);
    const t = settled(types, binding);
    if (binding.checked) return value(`js_checked(${c}, ${atoms.add(binding.name)})`, t);
    if (binding.func === func && binding.storage === "local") return { c, t, rep, mutable: binding.writes || binding.loop || binding.kind === "var" ? binding : undefined };
    if (binding.storage === "local") return op(c, t);
    return value(c, t);
  }

  function write(binding: Binding, o: Op) {
    join(types, binding, o.t);
    const { c, rep } = place(binding);
    emit(`${c} = ${as(o, rep)};`);
  }

  function assign(binding: Binding, o: Op) {
    if (binding.checked) read(binding);
    if (binding.kind === "const" || binding.kind === "name") { emit(`js_constant(${atoms.add(binding.name)});`); return; }
    write(binding, o);
  }

  // Expressions

  /** Lowers operands in order, copying any that lowering a later one could change. */
  function each(nodes: Node[]): Op[] {
    const ops: Op[] = [];
    nodes.forEach((node, index) => {
      let o = node ? expression(node) : undefinedOp;
      if (o.mutable && nodes.slice(index + 1).some(later => later && writes(later, o.mutable!))) o = temp(o.c, o.t, o.rep);
      ops.push(o);
    });
    return ops;
  }
  /** Keeps an operand from changing while `nodes` run. */
  const keep = (o: Op, ...nodes: Node[]): Op => o.mutable && nodes.some(node => writes(node, o.mutable!)) ? temp(o.c, o.t, o.rep) : o;

  function writes(node: Node, binding: Binding): boolean {
    if (!node || typeof node !== "object") return false;
    if (Array.isArray(node)) return node.some(item => writes(item, binding));
    if (node.type === "Identifier" || node.type === "Literal") return false;
    if (node.type === "FunctionExpression" || node.type === "ArrowFunctionExpression") return false;
    if (node.type === "AssignmentExpression" || node.type === "UpdateExpression") {
      const target = node.type === "AssignmentExpression" ? node.left : node.argument;
      if (target.type === "Identifier" ? names.bindingOf.get(target) === binding : target.type !== "MemberExpression") return true;
    }
    for (const key in node) if (key !== "type" && typeof node[key] === "object" && writes(node[key], binding)) return true;
    return false;
  }

  /** The value of an expression with branches: `body` hands each result to `give`. */
  function choose(body: (give: (o: Op) => void) => void): Op {
    const name = fresh();
    let t = 0;
    const gives: { line: { text: string }; o: Op; at: number }[] = [];
    const lines = capture(() => body(o => { t |= o.t; const line = { text: "" }; gives.push({ line, o, at }); out.push(line); }));
    const rep = repOf(t);
    for (const give of gives) give.line.text = `${name} = ${as(give.o, rep)};//@${give.at}`;
    emit(`${cType[rep]} ${name};`);
    out.push(...lines);
    return op(name, t, rep);
  }
  const not = (condition: string) => condition === "true" ? "false" : condition === "false" ? "true" : `!${condition}`;
  /** Leaves out a branch that the types found so far rule out. Should a later round find that it can run, it is back. */
  const branch = (condition: string, yes: () => void, no?: () => void) => {
    if (condition === "true") return yes();
    if (condition === "false") return no?.();
    emit(`if (${condition}) {`);
    yes();
    if (no) { emit("} else {"); no(); }
    emit("}");
  };

  function expression(node: Node): Op {
    const outer = at;
    // What a chain of calls does last is not where the chain starts.
    const member = node.type === "CallExpression" ? node.callee : node;
    at = (member.type === "MemberExpression" ? member.property : node).start ?? at;
    const o = lowerExpression(node);
    at = outer;
    return o;
  }
  function lowerExpression(node: Node): Op {
    switch (node.type) {
      case "Literal": return literal(node);
      case "Identifier": return identifier(node);
      case "ThisExpression": return thisValue(node);
      case "TemplateLiteral": return template(node);
      case "TaggedTemplateExpression": return tagged(node);
      case "ArrayExpression": return array(node);
      case "ObjectExpression": return objectLiteral(node);
      case "FunctionExpression": case "ArrowFunctionExpression": return closure(names.funcOf.get(node)!);
      case "ClassExpression": return classValue(node);
      case "UnaryExpression": return unary(node);
      case "UpdateExpression": return update(node);
      case "BinaryExpression": return binary(node);
      case "LogicalExpression": return logical(node);
      case "AssignmentExpression": return assignment(node);
      case "ConditionalExpression": {
        const condition = test(node.test);
        return choose(give => branch(condition, () => give(expression(node.consequent)), () => give(expression(node.alternate))));
      }
      case "CallExpression": return call(node);
      case "NewExpression": return construct(node);
      case "MemberExpression": return node.optional ? optional(node) : member(node);
      case "ChainExpression": return chain(node);
      case "SequenceExpression": return node.expressions.map(expression).at(-1)!;
      case "YieldExpression": {
        const o = node.argument ? expression(node.argument) : undefinedOp;
        return value(`js_yield${node.delegate ? "_all" : ""}${func.async ? "_async" : ""}(${val(o)})`);
      }
      case "AwaitExpression": return value(`js_await(${val(expression(node.argument))})`);
      case "ImportExpression": return value(`js_import(${val(expression(node.source))})`, T.object);
      case "MetaProperty":
        if (node.meta.name !== "new") throw new Unsupported("import.meta", node);
        return read(names.bindingOf.get(node)!);
      default: throw new Unsupported(node.type, node);
    }
  }

  function literal(node: Node): Op {
    if (node.regex) {
      const program = `regexp${data.length}`;
      data.push(`static const u32 ${program}[] = { ${compileRegExp(node.regex.pattern, node.regex.flags).join(",")} };`);
      return value(`js_regexp_literal(${program}, ${atoms.add(node.regex.pattern)}, ${atoms.add(node.regex.flags)})`, T.object);
    }
    if (node.bigint !== undefined) return value(`js_bigint(${atoms.add(BigInt(node.bigint).toString())})`, T.bigint);
    if (node.value === null) return op("JS_NULL", T.null);
    if (typeof node.value === "string") return text(node.value);
    if (typeof node.value === "number") return numeral(node.value);
    return truth(node.value);
  }

  /** The built-in an undeclared name stands for, if nothing in the program replaces it. */
  const globalNamed = (node: Node): string | undefined =>
    node.type === "Identifier" && !names.bindingOf.has(node) && !library.replaced.has(node.name) ? node.name : undefined;

  /** A name of the global object that only running the program can look for. */
  const mayBeMissing = (node: Node): boolean => node.type === "Identifier" && !names.bindingOf.has(node)
    && !["undefined", "NaN", "Infinity", "globalThis"].includes(node.name) && !(globalNamed(node) && library.global(node.name));

  function identifier(node: Node): Op {
    const binding = names.bindingOf.get(node);
    if (binding) return binding.kind === "special" ? special(binding) : read(binding);
    switch (node.name) {
      case "undefined": return undefinedOp;
      case "NaN": return numeral(NaN);
      case "Infinity": return numeral(Infinity);
      case "globalThis": return op("S->global", T.object);
    }
    const known = globalNamed(node) && library.global(node.name);
    if (known) return value(`builtin_value(${known})`, T.function | T.object);
    return value(`js_global(${atoms.add(node.name)})`);
  }

  const special = (binding: Binding): Op => {
    if (binding.func.kind === "program" && binding.storage === "local") return globalObject();
    if (!types.has(binding)) join(types, binding, binding.name === "arguments" ? T.object : ANY);
    if (binding.name === "this" && binding.checked) {
      const { c } = place(binding);
      return value(`js_this(${c})`, T.object | T.array | T.function);
    }
    return read(binding);
  };
  const thisValue = (node: Node): Op => special(names.bindingOf.get(node)!);

  function template(node: Node): Op {
    const parts: Op[] = [];
    const values = each(node.expressions);
    node.quasis.forEach((quasi: Node, index: number) => {
      if (quasi.value.cooked) parts.push(text(quasi.value.cooked));
      if (index < values.length) parts.push(values[index]);
    });
    if (parts.length === 0) return text("");
    if (parts.length === 1) return within(parts[0].t, T.string) ? parts[0] : value(`string(js_string(${val(parts[0])}))`, T.string);
    if (parts.length === 2 && parts.every(part => within(part.t, T.string))) return value(`js_join(${parts.map(val).join(", ")})`, T.string);
    return value(`js_concat(${parts.length}, ${list(parts)})`, T.string);
  }
  const list = (ops: Op[]) => ops.length ? `(Value[]){ ${ops.map(val).join(", ")} }` : "NULL";

  function tagged(node: Node): Op {
    const { fn, self } = callee(node.tag);
    const quasis = node.quasi.quasis;
    const strings = value(`js_template(RUNTIME_SITES + ${sites++}, ${quasis.length}, (const Key[]){ ${quasis.map((q: Node) => q.value.cooked === null || q.value.cooked === undefined ? "0" : atoms.add(q.value.cooked)).join(", ")} }, (const Key[]){ ${quasis.map((q: Node) => atoms.add(q.value.raw)).join(", ")} })`, T.array);
    const args = [strings, ...each(node.quasi.expressions)];
    return value(`js_call(${val(fn)}, ${val(self)}, ${args.length}, ${list(args)})`);
  }

  /** An array of the operands from the first spread one on. */
  function array(node: Node): Op {
    return spreadArray(node.elements);
  }
  function spreadArray(elements: Node[]): Op {
    const first = elements.findIndex(element => element?.type === "SpreadElement");
    const plain = each(first < 0 ? elements : elements.slice(0, first)).map((o, index) => elements[index] ? o : op("HOLE", T.undefined));
    const made = value(`js_array(${plain.length}, ${list(plain)})`, T.array);
    if (first >= 0) for (const element of elements.slice(first)) {
      if (element?.type === "SpreadElement") emit(`js_append_all(${made.c}, ${val(expression(element.argument))});`);
      else emit(`array_push(ARR(${made.c}), ${element ? val(expression(element)) : "HOLE"});`);
    }
    return made;
  }

  /** Where the table of literals has these keys: how many, the site that keeps their shape, and each one. */
  function literalOf(keys: string[]): number {
    const name = keys.join(", ");
    let literal = literals.get(name);
    if (!literal) {
      literals.set(name, literal = { at: literalsLength, row: `${keys.length}, RUNTIME_SITES + ${sites++}, ${name},` });
      literalsLength += keys.length + 2;
    }
    return literal.at;
  }
  const keyName = (node: Node): string => node.type === "PrivateIdentifier" ? node.key : atoms.add(keyText(node));
  function objectLiteral(node: Node): Op {
    const { properties } = node, scope = names.scopeOf.get(node), home = scope?.names.get("#home");
    const usesHome = !!home?.uses.length;
    const seen = new Set<string>();
    let plain = 0;
    if (!usesHome) for (const property of properties) {
      if (property.type === "SpreadElement" || property.computed || property.kind !== "init" || plain === 60) break;
      const name = keyText(property.key);
      if (seen.has(name) || name === "__proto__" || /^\d+$/.test(name)) break;
      seen.add(name);
      plain++;
    }
    const values = each(properties.slice(0, plain).map((property: Node) => property.value));
    let made: Op;
    if (plain) {
      made = value(`js_object(${literalOf(properties.slice(0, plain).map((property: Node) => keyName(property.key)))})`, T.object);
      values.forEach((o, index) => emit(`SLOT(${made.c}, ${index}) = ${val(o)};`));
    } else made = value("js_plain()", T.object);
    if (usesHome) { declareLocal(home!); write(home!, made); }
    for (const property of properties.slice(plain)) {
      if (property.type === "SpreadElement") { emit(`js_spread(${made.c}, ${val(expression(property.argument))});`); continue; }
      const name = property.computed ? "" : keyText(property.key);
      if (name === "__proto__" && property.kind === "init" && !property.shorthand && !property.method) { emit(`js_set_prototype(${made.c}, ${val(expression(property.value))});`); continue; }
      const key = property.computed ? temp(`js_key(${val(expression(property.key))})`, 0, "val").c : keyName(property.key);
      defineMember(made.c, key, property.kind, expression(property.value), "P_PLAIN", property.computed && isAnonymous(property.value));
    }
    return made;
  }
  function defineMember(target: string, key: string, kind: string, o: Op, flags: string, naming = false) {
    if (naming) emit(`js_name(${val(o)}, ${key}, ${kind === "get" ? 1 : kind === "set" ? 2 : 0});`);
    if (kind === "get") emit(`js_define_accessor(${target}, ${key}, ${val(o)}, HOLE, ${flags});`);
    else if (kind === "set") emit(`js_define_accessor(${target}, ${key}, HOLE, ${val(o)}, ${flags});`);
    else emit(`js_define(${target}, ${key}, ${val(o)}, ${flags});`);
  }
  const isAnonymous = (node: Node) => ["FunctionExpression", "ArrowFunctionExpression", "ClassExpression"].includes(node.type) && !node.id;

  // Functions and classes

  function allocate(target: Func): Op {
    return value(`js_closure(${infoOf(target)})`, T.function);
  }
  function fill(target: Func, made: Op) {
    target.captures.forEach((binding, index) => emit(`FUNCTION(${made.c})->captured[${index}] = ${captured(binding)};`));
  }
  /** What a closure keeps of a binding: its cell, or its value. */
  function captured(binding: Binding): string {
    if (binding.storage === "cell") {
      if (binding.func === func) { place(binding); return localName(binding); }
      return `CAPTURED(${func.captures.indexOf(binding)})`;
    }
    if (binding.kind === "special") return val(special(binding));
    if (isSelf(binding)) return val(selfValue());
    const { c, rep } = place(binding);
    return as(op(c, typeOf(binding), rep), "val");
  }
  function closure(target: Func): Op {
    reached.add(target);
    const made = allocate(target);
    fill(target, made);
    return made;
  }
  const reached = new Set<Func>();
  /** A function's place in the table of them. What starts its body in another way has the body in the next entry. */
  function infoOf(target: Func): number {
    let at = infos.get(target);
    if (at === undefined) {
      infos.set(target, at = infosLength);
      infosLength += isSplit(target) ? 2 : 1;
    }
    return at;
  }
  const isSplit = (target: Func) => target.async || target.generator || target.kind === "constructor" || target.kind === "derived";

  function classValue(node: Node): Op {
    const scope = names.scopeOf.get(node)!;
    const bindings = (name: string) => scope.names.get(name)!;
    for (const binding of scope.names.values()) declareLocal(binding);
    const parent = node.superClass ? expression(node.superClass) : undefined;
    const constructor = names.funcOf.get(node.constructorNode)!;
    reached.add(constructor);
    const made = allocate(constructor);
    const home = value(`js_class(${made.c}, ${parent ? val(parent) : "HOLE"})`, T.object);
    const bind = (name: string, o: Op) => { const binding = bindings(name); if (binding?.uses.length) write(binding, o); };
    bind("#home", home);
    bind("#static", made);
    if (node.id) bind(node.id.name, made);
    const fields = node.fieldsNode && names.funcOf.get(node.fieldsNode)!;
    let fieldsMade: Op | undefined;
    if (fields) {
      reached.add(fields);
      if (needsClosure(fields)) { fieldsMade = allocate(fields); write(fields.binding!, fieldsMade); }
    }
    fill(constructor, made);
    for (const field of node.fields ?? []) if (field.type === "MethodDefinition") write(bindings(field.methodName), closure(names.funcOf.get(field.value)!));
    const statics: Node[] = [];
    for (const element of node.body.body) {
      if (element.kind === "constructor") continue;
      if (element.type === "StaticBlock") { statics.push(element); continue; }
      const key = element.computed ? temp(`js_key(${val(expression(element.key))})`, 0, "val").c : keyName(element.key);
      if (element.type === "PropertyDefinition") {
        if (element.computed) {
          if (element.static) { emit(`js_check_static(${key});`); element.keyC = key; }
          else write(bindings(element.keyName), value(`key_value(${key})`, T.string | T.symbol));
        }
        if (element.static) statics.push(element);
      } else if (!node.fields?.includes(element)) {
        const method = closure(names.funcOf.get(element.value)!);
        if (element.static && element.computed) emit(`js_check_static(${key});`);
        defineMember(element.static ? made.c : home.c, key, element.kind, method, element.key.type === "PrivateIdentifier" ? "0" : "P_WRITABLE | P_CONFIGURABLE", element.computed);
      }
    }
    if (fields && fieldsMade) fill(fields, fieldsMade);
    for (const element of statics) {
      const thunk = element.thunk && names.funcOf.get(element.thunk)!;
      const o = thunk ? value(`js_call0(${closure(thunk).c}, ${made.c})`) : undefinedOp;
      if (element.type === "PropertyDefinition") emit(`js_define(${made.c}, ${element.keyC ?? keyName(element.key)}, ${val(o)}, P_PLAIN);`);
    }
    return made;
  }

  // Operators

  const known = (condition: string): Op => condition === "true" || condition === "false" ? truth(condition === "true") : temp(condition, T.bool, "bool");

  function unary(node: Node): Op {
    switch (node.operator) {
      case "typeof": {
        const { argument } = node;
        if (mayBeMissing(argument)) {
          return value(`js_typeof(js_global_or_undefined(${atoms.add(argument.name)}))`, T.string);
        }
        return value(`js_typeof(${val(expression(argument))})`, T.string);
      }
      case "void": expression(node.argument); return undefinedOp;
      case "!": return known(not(test(node.argument)));
      case "delete": {
        const target = node.argument.type === "ChainExpression" ? node.argument.expression : node.argument;
        if (target.type !== "MemberExpression") { expression(target); return truth(true); }
        if (target.object.type === "Super") {
          special(names.bindingOf.get(target.thisUse)!);
          if (target.computed) expression(target.property);
          emit(`js_error(PROTO_REFERENCE_ERROR, "Unsupported reference to 'super'");`);
          return truth(true);
        }
        const remove = (object: Op) => {
          if (!target.computed) return temp(`js_remove(${val(object)}, ${keyName(target.property)})`, T.bool, "bool");
          return temp(`js_remove(${val(object)}, js_key(${val(expression(target.property))}))`, T.bool, "bool");
        };
        if (node.argument.type !== "ChainExpression") return remove(expression(target.object));
        return choose(give => inChain(() => { const object = expression(target.object); if (target.optional) leaveChain(object); give(remove(object)); }, () => give(truth(true))));
      }
    }
    const o = expression(node.argument);
    if (node.operator === "+") return within(o.t, NUMBER) ? o : temp(num(o), T.double, "num");
    if (node.operator === "-") {
      if (typeof o.constant === "number") return numeral(-o.constant);
      if (bigints && o.t & (T.bigint | OBJECT)) return value(`js_negate(${val(o)})`, NUMBER | T.bigint);
      return temp(`-${num(o)}`, T.double, "num");
    }
    if (node.operator !== "~") throw new Unsupported(node.operator, node);
    if (bigints && o.t & (T.bigint | OBJECT)) return value(`js_not_bits(${val(o)})`, NUMBER | T.bigint);
    return temp(`~${int32(o)}`, T.int, "int");
  }

  const kinds: Record<string, (c: string) => string> = {
    undefined: c => `is_undefined(${c})`, number: c => `is_number(${c})`, string: c => `is_string(${c})`, boolean: c => `is_bool(${c})`,
    symbol: c => `is_symbol(${c})`, bigint: c => `is_bigint(${c})`, function: c => `is_callable(${c})`, object: c => `js_is_plain(${c})`,
  };

  /** The types that give each result of `typeof`, and those that may. */
  const kindOf: Record<string, [number, number]> = {
    undefined: [T.undefined, T.undefined], number: [NUMBER, NUMBER], string: [T.string, T.string], boolean: [T.bool, T.bool],
    symbol: [T.symbol, T.symbol], bigint: [T.bigint, T.bigint], function: [T.function, OBJECT], object: [T.null | T.array, T.null | OBJECT],
  };

  /** Whether only the same bits are strictly equal to this: a boolean, symbol or object, or a number other than zero and NaN. */
  const isExact = (o: Op): boolean => within(o.t, T.bool | T.symbol | OBJECT | NULLISH) || typeof o.constant === "number" && !!o.constant;

  function equality(node: Node): Op {
    const { operator } = node, negated = operator[0] === "!", strict = operator.length === 3;
    const give = (c: string) => known(negated ? not(c) : c);
    for (const [side, other] of [[node.left, node.right], [node.right, node.left]]) {
      if (side.type === "UnaryExpression" && side.operator === "typeof" && other.type === "Literal" && Object.hasOwn(kinds, other.value)) {
        const name = globalNamed(side.argument);
        if (name && (name === MEMO_SLOTS || library.global(name))) return give(String(other.value === "function"));
        const o = mayBeMissing(side.argument) ? value(`js_global_or_undefined(${atoms.add(side.argument.name)})`) : expression(side.argument);
        const [always, maybe] = kindOf[other.value];
        return give(within(o.t, always) ? "true" : o.t && !(o.t & maybe) ? "false" : kinds[other.value](val(o)));
      }
    }
    const [a, b] = each([node.left, node.right]).map(o => o.slot ? { ...o, t: o.t | T.symbol } : o);
    const shared = a.t & b.t || a.t & NUMBER && b.t & NUMBER;
    if (strict && a.t && b.t && !shared) return give("false");
    if (within(a.t, NUMBER) && within(b.t, NUMBER)) {
      const rep = a.rep === "int" && b.rep === "int" ? "int" : "num";
      return give(`(${as(a, rep)} == ${as(b, rep)})`);
    }
    for (const [x, y] of [[a, b], [b, a]]) {
      if (within(x.t, NULLISH) && (x.t === T.undefined || x.t === T.null)) return give(strict ? `(${val(y)} == ${val(x)})` : nullish(y));
      if (strict && isExact(x)) return give(`(${val(x)} == ${val(y)})`);
    }
    if (within(a.t, T.string) && within(b.t, T.string)) return give(`str_equal(STR(${a.c}), STR(${b.c}))`);
    // What a component remembers is most often the very same value, and a NaN that stays one has not changed either.
    if (strict && (a.slot || b.slot)) return give(`js_unchanged(${val(a)}, ${val(b)})`);
    return give(`${strict ? "js_strict_equal" : "js_equal"}(${val(a)}, ${val(b)})`);
  }

  const arithmetic: Record<string, string> = { "-": "SUB", "*": "MUL", "/": "DIV", "%": "MOD", "**": "POW", "&": "AND", "|": "OR", "^": "XOR", "<<": "SHL", ">>": "SHR", ">>>": "USHR" };

  function operate(operator: string, a: Op, b: Op): Op {
    if (operator === "+") {
      if (within(a.t, NUMBER) && within(b.t, NUMBER)) return temp(`${as(a, "num")} + ${as(b, "num")}`, NUMBER, "num");
      if (within(a.t, T.string) && within(b.t, T.string)) return value(`js_join(${a.c}, ${b.c})`, T.string);
      let t = 0;
      if (a.t | b.t) {
        // An object can turn into anything.
        if ((a.t | b.t) & (T.string | OBJECT)) t |= T.string;
        if (!within(a.t, T.string) && !within(b.t, T.string)) t |= NUMBER | (bigints ? T.bigint : 0);
      }
      return value(`js_add(${val(a)}, ${val(b)})`, a.t && b.t ? t : 0);
    }
    const name = arithmetic[operator];
    if (!name) throw new Unsupported(operator);
    if (bigints && !within(a.t, ANY & ~(T.bigint | OBJECT)) && !within(b.t, ANY & ~(T.bigint | OBJECT))) {
      return value(`js_arithmetic(${val(a)}, ${val(b)}, OP_${name})`, NUMBER | T.bigint);
    }
    if ("&|^<<>>>".includes(operator) && operator !== ">" && operator !== "<") {
      const shift = operator.length > 1;
      const x = int32(a), y = shift && typeof b.constant === "number" ? String(b.constant & 31) : shift ? `(${int32(b)} & 31)` : int32(b);
      if (operator === "<<") return temp(`(i32)((u32)${x} << ${y})`, T.int, "int");
      if (operator === ">>>") return temp(`(u32)${x} >> ${y}`, NUMBER, "num");
      return temp(`${x} ${operator} ${y}`, T.int, "int");
    }
    const x = num(a), y = num(b);
    if (operator === "%") return temp(`js_mod(${x}, ${y})`, NUMBER, "num");
    if (operator === "**") return temp(`js_power(${x}, ${y})`, NUMBER, "num");
    return temp(`${x} ${operator} ${y}`, NUMBER, "num");
  }

  function binary(node: Node): Op {
    const { operator } = node;
    if (["===", "!==", "==", "!="].includes(operator)) return equality(node);
    if (operator === "in" && node.left.type === "PrivateIdentifier") return temp(`js_has_private(${val(expression(node.right))}, ${node.left.key})`, T.bool, "bool");
    if (operator === "instanceof") {
      const name = globalNamed(node.right), proto = name && library.prototypeOf(name);
      if (proto) return temp(`INSTANCE_OF_${proto}(${val(expression(node.left))})`, T.bool, "bool");
    }
    const { right } = node;
    if (operator === "<" && right.type === "MemberExpression" && !right.computed && !right.optional && right.property.name === "length" && right.object.type !== "Super") {
      const [a, o] = each([node.left, right.object]);
      if (within(a.t, NUMBER)) return temp(`js_below_length(${as(a, "num")}, ${val(o)})`, T.bool, "bool");
      return temp(`js_lt(${val(a)}, js_length(${val(o)}))`, T.bool, "bool");
    }
    const [a, b] = each([node.left, node.right]);
    switch (operator) {
      case "<": case ">": case "<=": case ">=": {
        if (within(a.t, NUMBER) && within(b.t, NUMBER)) {
          const rep = a.rep === "int" && b.rep === "int" ? "int" : "num";
          return temp(`${as(a, rep)} ${operator} ${as(b, rep)}`, T.bool, "bool");
        }
        // Only one side can have code to run, so a number can go first.
        if (within(a.t, NUMBER)) return temp(`${{ "<": "js_below", ">": "js_above", "<=": "js_at_most", ">=": "js_at_least" }[operator as "<"]}(${as(a, "num")}, ${val(b)})`, T.bool, "bool");
        if (within(b.t, NUMBER)) return temp(`${{ "<": "js_above", ">": "js_below", "<=": "js_at_least", ">=": "js_at_most" }[operator as "<"]}(${as(b, "num")}, ${val(a)})`, T.bool, "bool");
        return temp(`${{ "<": "js_lt", ">": "js_gt", "<=": "js_le", ">=": "js_ge" }[operator as "<"]}(${val(a)}, ${val(b)})`, T.bool, "bool");
      }
      case "in": return temp(`js_has(${val(b)}, js_key(${val(a)}))`, T.bool, "bool");
      case "instanceof": return temp(`js_instanceof(${val(a)}, ${val(b)})`, T.bool, "bool");
    }
    return operate(operator, a, b);
  }

  /** A C condition for whether an expression is truthy. */
  function test(node: Node): string {
    if (node.type === "LogicalExpression" && node.operator !== "??") {
      const first = test(node.left);
      if (first === "true" || first === "false") return (first === "true") === (node.operator === "&&") ? test(node.right) : first;
      const name = fresh("c");
      const second = capture(() => emit(`${name} = ${test(node.right)};`));
      emit(`bool ${name} = ${first};`);
      emit(`if (${node.operator === "&&" ? name : `!${name}`}) {`);
      out.push(...second);
      emit("}");
      return name;
    }
    if (node.type === "UnaryExpression" && node.operator === "!") return not(test(node.argument));
    const o = expression(node);
    const c = truthy(o);
    return o.mutable ? temp(c, T.bool, "bool").c : c;
  }

  const nullish = (o: Op) => !(o.t & NULLISH) && o.t ? "false" : `is_nullish(${val(o)})`;

  function logical(node: Node): Op {
    return choose(give => {
      const a = keep(expression(node.left), node.right);
      const condition = node.operator === "??" ? not(nullish(a)) : node.operator === "||" ? truthy(a) : not(truthy(a));
      // What is kept has passed the test.
      const kept = node.operator === "??" ? a.t & ~NULLISH : node.operator === "||" ? a.t & ~NULLISH : a.t & ~(OBJECT | T.symbol);
      branch(condition, () => { if (kept || !a.t) give({ ...a, t: kept }); }, () => give(expression(node.right)));
    });
  }

  // Assignment

  interface Target { read(): Op; write(o: Op): void }

  /** Where an assignment goes. `later` runs between here and the write. `twice` is for what is read first. */
  function target(node: Node, later?: Node, twice = false): Target {
    const keptFor = (o: Op) => later ? keep(o, later) : o;
    if (node.type === "Identifier") {
      const binding = names.bindingOf.get(node);
      if (binding) return { read: () => read(binding), write: o => assign(binding, o) };
      const key = atoms.add(node.name);
      return { read: () => value(`js_global(${key})`), write: o => emit(`js_set_global(${key}, ${val(o)});`) };
    }
    if (node.type !== "MemberExpression") throw new Unsupported(node.type, node);
    const memo = names.bindingOf.get(node.object);
    if (memo && memos.has(memo)) {
      const slot = `${localName(memo)}[${node.property.value}]`;
      return {
        read: () => { const t = settled(slotTypes, slot); return { ...temp(slot, t, "val", t | T.symbol), slot: true }; },
        write: o => { join(slotTypes, slot, o.t); emit(`${slot} = ${val(o)};`); },
      };
    }
    if (node.object.type === "Super") {
      const self = special(names.bindingOf.get(node.thisUse)!), home = read(names.bindingOf.get(node.homeUse)!);
      const name = node.computed ? val(keptFor(expression(node.property))) : "";
      // The key turns into a name only after this, which can change what `super` is.
      const base = value(`js_get_prototype(${val(home)})`).c;
      const key = !node.computed ? keyName(node.property) : twice ? temp(`js_key(${name})`, 0, "val").c : `js_key(${name})`;
      return { read: () => value(`js_get_with(${base}, ${key}, ${val(self)})`), write: o => emit(`js_set_super(${base}, ${key}, ${val(o)}, ${val(self)});`) };
    }
    if (node.property.type === "PrivateIdentifier") {
      const object = keptFor(expression(node.object)), key = node.property.key;
      return { read: () => value(`js_get_private(${val(object)}, ${key})`), write: o => emit(`js_set_private(${val(object)}, ${key}, ${val(o)});`) };
    }
    if (!node.computed || typeof node.property.value === "string") {
      const object = keptFor(expression(node.object));
      const key = node.computed ? atoms.add(node.property.value) : keyName(node.property);
      return { read: () => property(object, key), write: o => emit(`js_set(${val(object)}, ${key}, ${val(o)});`) };
    }
    let [object, key] = each([node.object, node.property]).map(keptFor);
    if (twice && !(key.t && within(key.t, ANY & ~OBJECT))) key = value(`js_name_once(${val(object)}, ${val(key)})`, key.t && (key.t & ~OBJECT | T.string | T.symbol | NUMBER));
    return { read: () => element(object, key), write: o => emit(`js_set_elem(${val(object)}, ${val(key)}, ${val(o)});`) };
  }

  function assignment(node: Node): Op {
    const { operator, left, right } = node;
    if (operator === "=") {
      if (left.type === "ObjectPattern" || left.type === "ArrayPattern") { const o = expression(right); destructure(left, o, (each, o) => target(each).write(o)); return o; }
      const to = target(left, right);
      const o = expression(right);
      to.write(o);
      // The variable may be read again before this result is used.
      return o;
    }
    const to = target(left, right, true);
    if (operator === "??=" || operator === "||=" || operator === "&&=") {
      return choose(give => {
        const old = keep(to.read(), right);
        const settled = operator === "??=" ? not(nullish(old)) : operator === "||=" ? truthy(old) : not(truthy(old));
        branch(settled, () => give(old), () => { const o = expression(right); to.write(o); give(o); });
      });
    }
    const old = keep(to.read(), right);
    const o = operate(operator.slice(0, -1), old, expression(right));
    to.write(o);
    return o;
  }

  function update(node: Node): Op {
    const to = target(node.argument, undefined, true);
    let old = to.read();
    if (old.mutable) old = temp(old.c, old.t, old.rep);
    const by = node.operator === "++" ? 1 : -1;
    if (bigints && old.t & (T.bigint | OBJECT)) {
      const before = value(`js_numeric(${val(old)})`, NUMBER | T.bigint);
      const after = value(`js_increment(${before.c}, ${by})`, NUMBER | T.bigint);
      to.write(after);
      return node.prefix ? after : before;
    }
    const before = within(old.t, NUMBER) ? old : old.t ? op(num(old), T.double, "num") : old;
    const after = node.bounded && within(old.t, T.int) ? temp(`${as(before, "int")} + ${by}`, T.int, "int") : temp(`${as(before, "num")} ${by > 0 ? "+" : "-"} 1.0`, old.t ? NUMBER : 0, "num");
    to.write(after);
    return node.prefix ? after : before;
  }

  /** A property that part of a pattern goes to is found before that part is read. */
  function placeFirst(part: Node, bind: (target: Node, o: Op) => void): typeof bind {
    const node = part?.type === "RestElement" ? part.argument : part?.type === "AssignmentPattern" ? part.left : part;
    if (node?.type !== "MemberExpression") return bind;
    const to = target(node);
    return (_, o) => to.write(o);
  }

  /** Takes a value apart. `bind` gets each target and its value. */
  function destructure(pattern: Node, o: Op, bind: (target: Node, o: Op) => void): void {
    switch (pattern.type) {
      case "AssignmentPattern": {
        if (!(o.t & T.undefined) && o.t) return destructure(pattern.left, o, bind);
        const settled = choose(give => branch(`is_undefined(${val(o)})`, () => give(expression(pattern.right)), () => give({ ...o, t: o.t & ~T.undefined })));
        return destructure(pattern.left, settled, bind);
      }
      case "ObjectPattern": {
        if (!pattern.properties.length) emit(`js_check_object(${val(o)});`);
        const rest = pattern.properties.at(-1)?.type === "RestElement";
        const taken: string[] = [];
        if (o.mutable) o = temp(o.c, o.t, o.rep);
        for (const each of pattern.properties) {
          if (each.type === "RestElement") {
            placeFirst(each.argument, bind)(each.argument, value(`js_rest_of(${val(o)}, ${taken.length}, ${taken.length ? `(const Key[]){ ${taken.join(", ")} }` : "NULL"})`, T.object));
            continue;
          }
          let got: Op, to: typeof bind;
          if (each.computed) {
            const key = expression(each.key);
            to = placeFirst(each.value, bind);
            if (rest) { const atom = temp(`js_key(${val(key)})`, 0, "val").c; taken.push(atom); got = value(`js_read(${val(o)}, ${atom})`); }
            else got = element(o, key);
          } else { const key = keyName(each.key); taken.push(key); to = placeFirst(each.value, bind); got = property(o, key); }
          destructure(each.value, got, to);
        }
        return;
      }
      case "ArrayPattern": {
        const it = fresh("it");
        emit(`Iterator ${it}; js_iterate(&${it}, ${val(o)});`);
        contexts.push({ kind: "iterator", labels: [], id: counter });
        let ended = false;
        for (const each of pattern.elements) {
          const to = placeFirst(each, bind);
          if (each?.type === "RestElement") { ended = true; destructure(each.argument, value(`js_rest_items(&${it})`, T.array), to); continue; }
          const got = value(`js_next(&${it})`);
          if (each) destructure(each, got, to);
        }
        contexts.pop();
        if (!ended) emit(`js_close(&${it});`);
        return;
      }
      default: bind(pattern, o);
    }
  }

  // Members and calls

  function property(o: Op, key: string): Op {
    if (key === "A_length") {
      if (within(o.t, T.array)) return temp(`(i32)ARR(${o.c})->obj.cell.length`, T.int, "int");
      if (within(o.t, T.string)) return temp(`(i32)STR(${o.c})->cell.length`, T.int, "int");
      return value(`js_length(${val(o)})`);
    }
    return value(`js_read(${val(o)}, ${key})`);
  }
  function element(o: Op, key: Op): Op {
    if (typeof key.constant === "string" && !/^\d+$/.test(key.constant)) return property(o, atoms.add(key.constant));
    return value(`js_elem(${val(o)}, ${val(key)})`);
  }

  function member(node: Node): Op {
    const name = globalNamed(node.object);
    if (name && !node.computed) {
      const constant = library.constant(name, node.property.name);
      if (constant !== undefined) return typeof constant === "number" ? numeral(constant) : op(constant, T.symbol);
      const known = library.member(name, node.property.name);
      if (known) return value(`builtin_value(${known.id})`, T.function);
    }
    return target(node).read();
  }

  /** What a call calls, and its `this`. */
  function callee(node: Node, ...args: Node[]): { fn: Op; self: Op } {
    if (node.type === "ChainExpression") {
      const self = fresh();
      emit(`Value ${self} = UNDEFINED;`);
      const fn = choose(give => inChain(() => { const found = callee(node.expression); emit(`${self} = ${val(found.self)};`); give(found.fn); }, () => give(undefinedOp)));
      return { fn, self: op(self, ANY) };
    }
    if (node.type === "MemberExpression" && !(globalNamed(node.object) && !node.computed && library.member(node.object.name, node.property.name))) {
      if (node.object.type === "Super") return { fn: target(node).read(), self: special(names.bindingOf.get(node.thisUse)!) };
      const [object, key] = node.computed ? each([node.object, node.property]) : [expression(node.object)];
      const self = keep(object, ...args);
      if (node.optional) leaveChain(self);
      if (node.property.type === "PrivateIdentifier") return { fn: value(`js_get_private(${val(self)}, ${node.property.key})`), self };
      return { fn: node.computed ? element(self, key) : property(self, keyName(node.property)), self };
    }
    return { fn: keep(expression(node), ...args), self: undefinedOp };
  }

  const spreads = (args: Node[]) => args.some(arg => arg.type === "SpreadElement");

  function call(node: Node): Op {
    const { callee: fn, arguments: args } = node;
    if (fn.type === "Super") return superCall(node);
    if (node.immediate && direct(node.immediate)) return callDirect(node.immediate, args);
    if (asksForGlobal(node) && globalNamed(fn.callee)) return op("S->global", T.object);
    if (fn.type === "Identifier" && !spreads(args) && !node.optional) {
      const binding = names.bindingOf.get(fn);
      if (binding?.known && direct(binding.known)) return callDirect(binding.known, args, binding);
    }
    if (fn.type === "MemberExpression" && !fn.computed && !fn.optional && !node.optional) {
      const name = globalNamed(fn.object), known = name && library.member(name, fn.property.name);
      if (known) return builtinCall(known, args);
      if (fn.object.type !== "Super" && fn.property.type !== "PrivateIdentifier" && !spreads(args)) {
        const key = keyName(fn.property);
        if (args.some(acts)) {
          const object = keep(expression(fn.object), ...args);
          const method = value(`js_method(${val(object)}, ${key})`), ops = each(args);
          if (ops.length <= 3) return value(`js_apply${ops.length}(${[method, object, ...ops].map(val).join(", ")})`);
          return value(`js_call(${val(method)}, ${val(object)}, ${ops.length}, ${list(ops)})`);
        }
        const [object, ...ops] = each([fn.object, ...args]);
        if (ops.length <= 3) return value(`js_invoke${ops.length}(${[val(object), key, ...ops.map(val)].join(", ")})`);
        return value(`js_invoke(${val(object)}, ${key}, ${ops.length}, ${list(ops)})`);
      }
    }
    if (globalNamed(fn) === MEMO_SLOTS) return expression(args[0]);
    if (fn.type === "Identifier" && globalNamed(fn) && !node.optional) {
      const known = library.function(fn.name);
      if (known) return builtinCall(known, args);
    }
    const { fn: called, self } = callee(fn, ...args);
    if (node.optional) leaveChain(called);
    if (spreads(args)) return value(`js_call_list(${val(called)}, ${val(self)}, ${spreadArray(args).c})`);
    const ops = each(args);
    if (self === undefinedOp && ops.length <= 3) return value(`js_run${ops.length}(${[val(called), ...ops.map(val)].join(", ")})`);
    return value(`js_call(${val(called)}, ${val(self)}, ${ops.length}, ${list(ops)})`);
  }

  function callDirect(target: Func, args: Node[], binding?: Binding): Op {
    reached.add(target);
    called.add(target);
    calls.get(func)!.add(target);
    if (binding?.checked) read(binding);
    const ops = each(args);
    const known = parameters.get(target) ?? [];
    const { params } = target.node;
    params.forEach((_: Node, index: number) => {
      const t = ops[index]?.t ?? T.undefined;
      if (((known[index] ?? 0) | t) !== (known[index] ?? 0)) { known[index] = (known[index] ?? 0) | t; changed = true; }
    });
    parameters.set(target, known);
    const given = params.map((_: Node, index: number) => as(ops[index] ?? undefinedOp, target.escapes ? "val" : repOf(known[index])));
    let self = "NULL";
    if (target.captures.length || target.selfUsed) self = target === func ? "self" : binding ? `FUNCTION(${val(read(binding))})` : `FUNCTION(${closure(target).c})`;
    const t = results.get(target) ?? 0, rep = repOf(t);
    const c = `known_${target.id}(${[self, "UNDEFINED", ...given].join(", ")})`;
    if (t === 0 || within(t, T.undefined)) {
      if (!CHECKS_TYPES || !t) emit(`${c};`);
      if (CHECKS_TYPES) emit(t ? `js_expect(${c}, ${t});` : "js_expect(UNDEFINED, 0);");
      return t ? undefinedOp : op("UNDEFINED", 0);
    }
    return temp(c, t, rep);
  }
  function builtinCall(known: Builtin, args: Node[]): Op {
    if (known.code === "symbol_for" && typeof args[0]?.value === "string") return op(`SYMBOL(FOR_${atoms.add(args[0].value)})`, T.symbol);
    if (spreads(args)) return value(`js_call_list(BUILTIN(${known.id}), UNDEFINED, ${spreadArray(args).c})`, known.type(ANY));
    const ops = each(args);
    const inline = known.inline?.(ops.map(o => ({ number: within(o.t, NUMBER), int: within(o.t, T.int) })), ops.length);
    if (inline) return temp(inline.c(ops.map(num)), inline.t, inline.t === T.int ? "int" : "num");
    if (ops.length <= 3) return value(`js_builtin${ops.length}(${[known.code, ...ops.map(val)].join(", ")})`, known.type(ANY));
    return value(`${known.code}(NULL, UNDEFINED, ${ops.length}, ${list(ops)})`, known.type(ANY));
  }

  function superCall(node: Node): Op {
    const args = node.forwards ? "argc, argv" : spreadOrList(node.arguments);
    const made = value(`js_super(${val(read(names.bindingOf.get(node.classUse)!))}, ${val(special(names.bindingOf.get(node.callee)!))}, ${args})`, T.object | T.array | T.function);
    const binding = names.bindingOf.get(node)!;
    join(types, binding, T.object | T.array | T.function);
    const { c } = place(binding);
    emit(`js_super_once(${c});`);
    emit(`${c} = ${made.c};`);
    if (node.fieldsUse) runFields(names.bindingOf.get(node.fieldsUse)!, made);
    return made;
  }
  function runFields(binding: Binding, self: Op) {
    const target = binding.known!;
    called.add(target);
    calls.get(func)!.add(target);
    const closure = target.captures.length || target.selfUsed ? `FUNCTION(${val(read(binding))})` : "NULL";
    emit(`known_${target.id}(${closure}, ${val(self)});`);
  }
  /** `argc, argv` for a list of arguments. */
  function spreadOrList(args: Node[]): string {
    if (spreads(args)) { const all = spreadArray(args); return `ARR(${all.c})->obj.cell.length, ARR(${all.c})->items->items`; }
    const ops = each(args);
    return `${ops.length}, ${list(ops)}`;
  }

  function construct(node: Node): Op {
    const name = globalNamed(node.callee), known = name && library.constructor_(name);
    const t = known ? known.made : T.object | T.array | T.function;
    if (spreads(node.arguments)) {
      const made = known ? op(`BUILTIN(${known.id})`, T.function) : keep(expression(node.callee), ...node.arguments);
      return value(`js_new(${val(made)}, ${spreadOrList(node.arguments)})`, t);
    }
    if (known) {
      const ops = each(node.arguments);
      return value(ops.length <= 2 ? `js_new${ops.length}(${[`BUILTIN(${known.id})`, ...ops.map(val)].join(", ")})` : `js_new(BUILTIN(${known.id}), ${ops.length}, ${list(ops)})`, t);
    }
    const [made, ...ops] = each([node.callee, ...node.arguments]);
    if (ops.length <= 2) return value(`js_new${ops.length}(${[val(made), ...ops.map(val)].join(", ")})`, t);
    return value(`js_new(${val(made)}, ${ops.length}, ${list(ops)})`, t);
  }

  // Optional chains leave through a label when something on the way is nullish.

  let chains: { label: string; used: boolean }[] = [];
  function leaveChain(o: Op) {
    const chain = chains.at(-1)!, condition = nullish(o);
    if (condition === "false") return;
    chain.used = true;
    emit(`if (${condition}) goto ${chain.label};`);
  }
  function inChain(body: () => void, otherwise: () => void) {
    const label = fresh("chain"), chain = { label, used: false };
    chains.push(chain);
    emit("{");
    body();
    chains.pop();
    if (chain.used) {
      emit(`goto ${label}_end;`);
      emit(`${label}:;`);
      otherwise();
      emit(`${label}_end:;`);
    }
    emit("}");
  }
  function chain(node: Node): Op {
    return choose(give => inChain(() => give(expression(node.expression)), () => give(undefinedOp)));
  }
  function optional(node: Node): Op {
    const object = expression(node.object);
    leaveChain(object);
    const present = { ...object, t: object.t & ~NULLISH };
    if (node.property.type === "PrivateIdentifier") return value(`js_get_private(${val(present)}, ${node.property.key})`);
    return node.computed ? element(keep(present, node.property), expression(node.property)) : property(present, keyName(node.property));
  }
  // Statements

  function declareLocal(binding: Binding) {
    if (binding.storage === "cell" && binding.func === func) { place(binding); emit(`${localName(binding)} = js_cell(${binding.checked ? "HOLE" : "UNDEFINED"});`); }
    else if (binding.checked) emit(`${place(binding).c} = HOLE;`);
  }

  function enter(scope: Scope | undefined, body: () => void) {
    if (scope) {
      for (const binding of scope.names.values()) if (binding.kind !== "param" && binding.kind !== "var" && binding.uses.length) declareLocal(binding);
      hoisted(scope);
    }
    body();
  }

  /** Function declarations have their values from the start of their block. */
  function hoisted(scope: Scope) {
    const made: [Func, Op][] = [];
    for (const node of scope.functions) {
      const target = names.funcOf.get(node)!, binding = names.bindingOf.get(node.id)!;
      if (scope.functions.some(other => other !== node && other.id.name === node.id.name && other.start > node.start)) continue;
      if (binding.known ? !needsClosure(target) || !binding.uses.length : false) continue;
      if (!binding.uses.length) continue;
      reached.add(target);
      const o = allocate(target);
      write(binding, o);
      made.push([target, o]);
    }
    for (const [target, o] of made) fill(target, o);
  }

  function statements(nodes: Node[]) {
    if (nodes.some(disposes)) using(nodes, () => { for (const node of nodes) statement(node); });
    else for (const node of nodes) statement(node);
  }
  /** Runs what declares with `using`, then disposes of the resources however it ends. */
  function using(declarations: Node[], body: () => void) {
    const outer = resources, wait = declarations.some(node => node.kind === "await using") ? "js_await" : "NULL";
    emit("{");
    const stack = resources = value("js_array(0, NULL)", T.array).c;
    protect(body, id => emit(`js_dispose(${stack}, exit${id} == 1u << 31 ? thrown${id} : HOLE, ${wait});`));
    emit("}");
    resources = outer;
  }
  let resources = "";

  /** Calls the parts of the program, which are functions of their own if there are several. */
  function programStatements() {
    const { parts } = names;
    if (parts.length < 2 && !entries) return statements(names.program.node.body);
    const outer = locals;
    pieces = parts.map(({ nodes }, index) => {
      locals = new Map();
      const body = capture(() => statements(nodes));
      return { head: `ONCE static void run_part_${index}(void)`, body: written(body) };
    });
    locals = outer;
    const run = (place: number) => parts.forEach((part, index) => {
      if (part.place !== place) return;
      // A part that ends with a call may leave the stack to it.
      at = part.nodes.at(-1)?.start ?? at;
      emit(`run_part_${index}();`);
    });
    run(-1);
    if (!entries) return;
    emit("switch (S->entry) {");
    entries.forEach((places, entry) => { emit(`case ${entry}:`); places.forEach(run); emit("break;"); });
    emit("}");
  }
  let pieces: { head: string; body: string }[] = [];

  function statement(node: Node, labels: string[] = []): void {
    at = node.start ?? at;
    switch (node.type) {
      case "EmptyStatement": case "FunctionDeclaration": case "DebuggerStatement": return;
      case "ExpressionStatement": {
        if (node.directive !== undefined) return;
        expression(node.expression);
        return;
      }
      case "VariableDeclaration": return declaration(node);
      case "ClassDeclaration": { const o = classValue(node); const binding = names.bindingOf.get(node.id)!; if (binding.uses.length) write(binding, o); return; }
      case "BlockStatement":
        if (labels.length) return labelled(labels, () => statement(node));
        emit("{");
        enter(names.scopeOf.get(node), () => statements(node.body));
        emit("}");
        return;
      case "IfStatement": {
        if (labels.length) return labelled(labels, () => statement(node));
        const condition = test(node.test);
        branch(condition, () => statement(node.consequent), node.alternate ? () => statement(node.alternate) : undefined);
        return;
      }
      case "ReturnStatement": {
        const o = node.argument ? expression(node.argument) : undefinedOp;
        return leave(node.argument && func.async && func.generator ? value(`js_await(${val(o)})`) : o);
      }
      case "ThrowStatement": emit(`${node.argument.type === "NewExpression" ? "js_throw" : "js_throw_new"}(${val(expression(node.argument))});`); return;
      case "LabeledStatement": return statement(node.body, [...labels, node.label.name]);
      case "BreakStatement": case "ContinueStatement": return jump(node);
      case "ForStatement": return loopFor(node, labels);
      case "WhileStatement": return loop(labels, () => { emit(`if (!(${test(node.test)})) break;`); }, () => statement(node.body));
      case "DoWhileStatement": return loop(labels, () => {}, () => statement(node.body), () => { emit(`if (!(${test(node.test)})) break;`); });
      case "ForOfStatement": return loopOf(node, labels);
      case "ForInStatement": return loopIn(node, labels);
      case "SwitchStatement": return switchStatement(node, labels);
      case "TryStatement": if (labels.length) return labelled(labels, () => statement(node)); return tryStatement(node);
      default:
        if (labels.length) return labelled(labels, () => statement(node));
        throw new Unsupported(node.type, node);
    }
  }

  function declaration(node: Node) {
    for (const { id, init } of node.declarations) {
      if (disposes(node)) {
        const o = value(val(expression(init)));
        use(node, o);
        bindName(id, o);
        continue;
      }
      if (id.type === "Identifier") {
        const binding = names.bindingOf.get(id)!;
        if (binding.constant) continue;
        if (!init) { if (node.kind !== "var" && binding.uses.length) write(binding, undefinedOp); continue; }
        const target = binding.known;
        if (target && names.funcOf.get(init) === target && !needsClosure(target)) { reached.add(target); continue; }
        if (memos.has(binding)) {
          locals.set(binding, "Value*");
          emit(`${localName(binding)} = js_slots(${val(expression(init))}, ${memos.get(binding)});`);
          continue;
        }
        const o = expression(init);
        if (binding.uses.length) write(binding, o);
      } else destructure(id, expression(init), (each, o) => bindName(each, o));
    }
  }
  const use = (node: Node, o: Op) => emit(`js_use${node.kind === "using" ? "" : "_async"}(${resources}, ${val(o)});`);
  /** Gives a declared name its first value. */
  const bindName = (node: Node, o: Op) => { const binding = names.bindingOf.get(node)!; write(binding, o); };

  // Leaving: each context between here and the target has something to put away.

  function unwind(to: number, jump: () => void) {
    for (let at = contexts.length - 1; at > to; at--) {
      const context = contexts[at];
      if (context.kind === "try") emit(`js_leave(&try${context.id});`);
      else if (context.kind === "iterator") emit(`js_close(&it${context.id});`);
      else if (context.kind === "finally") {
        // The rest of the way is taken after the `finally` block.
        emit(`js_leave(&try${context.id});`);
        const outer = contexts.slice(0, at);
        context.exits!.push({ jump: () => { const now = contexts; contexts = outer; unwind(to, jump); contexts = now; } });
        emit(`exit${context.id} = ${context.exits!.length}; goto finally${context.id};`);
        return;
      }
    }
    jump();
  }

  function leave(o: Op) {
    if (func.kind === "program") return emit("return;");
    const { kind } = func, nothing = within(o.t, T.undefined);
    /** A derived constructor that returns nothing returns its `this`, once everything else is done. */
    const done = (c: string) => {
      if (kind !== "derived") return c;
      const made = place(func.special.get("this")!).c;
      return nothing ? `js_this(${made})` : `js_constructed(${c}, ${made})`;
    };
    join(results, func, kind === "derived" ? OBJECT : o.t);
    settled(results, func);
    const c = as(o, returns.rep);
    if (!contexts.some(context => context.kind !== "loop" && context.kind !== "block")) { emit(`return ${done(c)};`); return; }
    returns.label = "result";
    emit(`result = ${c};`);
    unwind(-1, () => emit(`return ${done("result")};`));
  }

  function jump(node: Node) {
    const isBreak = node.type === "BreakStatement";
    for (let at = contexts.length - 1; at >= 0; at--) {
      const context = contexts[at];
      if (node.label ? !context.labels.includes(node.label.name) : context.kind !== "loop") continue;
      if (!isBreak && context.continues === undefined) continue;
      if (isBreak) context.breaks = true; else context.continues = true;
      return unwind(at, () => emit(`goto ${isBreak ? "break" : "continue"}${context.id};`));
    }
    throw new Error("a jump without a target");
  }

  function labelled(labels: string[], body: () => void) {
    const context: Context = { kind: "block", labels, id: ++counter };
    contexts.push(context);
    body();
    contexts.pop();
    if (context.breaks) emit(`break${context.id}:;`);
  }

  function loop(labels: string[], before: () => void, body: () => void, after?: () => void) {
    const context: Context = { kind: "loop", labels, id: ++counter, continues: false };
    emit("for (;;) {");
    emit("js_poll();");
    before();
    contexts.push(context);
    body();
    contexts.pop();
    if (context.continues) emit(`continue${context.id}:;`);
    after?.();
    emit("}");
    if (context.breaks) emit(`break${context.id}:;`);
  }

  function loopFor(node: Node, labels: string[], disposing = false) {
    if (!disposing && node.init && disposes(node.init)) return using([node.init], () => loopFor(node, labels, true));
    const scope = names.scopeOf.get(node)!;
    emit("{");
    enter(scope, () => {
      if (node.init) node.init.type === "VariableDeclaration" ? declaration(node.init) : expression(node.init);
      const cells = [...scope.names.values()].filter(binding => binding.storage === "cell" && binding.kind === "let");
      markBounded(node);
      // The first turn has its own variables too, apart from those that closures made above keep.
      if (cells.length && node.init.end) for (const binding of cells) if (binding.uses.some(use => use.func !== func && use.node.start < node.init.end)) emit(`${localName(binding)} = js_cell(CELL(${localName(binding)}));`);
      loop(labels, () => { if (node.test) { const condition = test(node.test); if (condition !== "true") emit(`if (!(${condition})) break;`); } }, () => statement(node.body), () => {
        // Closures made in this turn keep its variables.
        for (const binding of cells) emit(`${localName(binding)} = js_cell(CELL(${localName(binding)}));`);
        if (node.update) expression(node.update);
      });
    });
    emit("}");
  }
  /** `i++` cannot pass the largest int while the loop only goes on for an `i` below an int. */
  function markBounded(node: Node) {
    const { test, update } = node;
    if (update?.type !== "UpdateExpression" || update.operator !== "++" || update.argument.type !== "Identifier" || test?.type !== "BinaryExpression" || test.operator !== "<") return;
    const binding = names.bindingOf.get(update.argument);
    if (!binding || test.left.type !== "Identifier" || names.bindingOf.get(test.left) !== binding || binding.writes !== 1) return;
    const limit = test.right;
    // A limit that is itself an int, judged the same way in every round.
    update.bounded = limit.type === "Literal" && Number.isInteger(limit.value) && limit.value <= 2147483647
      || limit.type === "MemberExpression" && !limit.computed && limit.property.name === "length" && limit.object.type === "Identifier" && within(names.bindingOf.has(limit.object) ? typeOf(names.bindingOf.get(limit.object)!) : 0, T.array | T.string)
      || limit.type === "Identifier" && names.bindingOf.has(limit) && within(typeOf(names.bindingOf.get(limit)!), T.int);
  }

  function loopedOver(node: Node): Op {
    for (const binding of node.head.names.values()) if (binding.uses.length) declareLocal(binding);
    return expression(node.right);
  }
  function loopOf(node: Node, labels: string[]) {
    const iterable = loopedOver(node);
    const context: Context = { kind: "iterator", labels: [], id: ++counter };
    const it = `it${context.id}`, item = fresh();
    emit("{");
    emit(`Iterator ${it}; ${node.await ? "js_iterate_async" : "js_iterate"}(&${it}, ${val(iterable)});`);
    contexts.push(context);
    loop(labels, () => {
      emit(`const Value ${item} = ${node.await ? "js_step_async" : "js_step"}(&${it});`);
      emit(`if (${item} == HOLE) break;`);
    }, () => enter(names.scopeOf.get(node), () => {
      const turn = () => { bindLoop(node.left, op(item, ANY)); statement(node.body); };
      if (disposes(node.left)) using([node.left], turn); else turn();
    }));
    contexts.pop();
    emit(`js_close(&${it});`);
    emit("}");
  }
  function bindLoop(left: Node, o: Op) {
    if (disposes(left)) use(left, o);
    if (left.type === "VariableDeclaration") destructure(left.declarations[0].id, o, bindName);
    else if (left.type === "ObjectPattern" || left.type === "ArrayPattern") destructure(left, o, (each, o) => target(each).write(o));
    else target(left).write(o);
  }

  function loopIn(node: Node, labels: string[]) {
    const object = loopedOver(node);
    const keys = fresh("keys"), at = fresh("at"), item = fresh();
    emit("{");
    emit(`Value ${keys} = js_enumerate(${val(object)}); u32 ${at} = 0;`);
    const from = keep(object, node.body);
    loop(labels, () => {
      emit(`const Value ${item} = js_next_key(${keys}, &${at}, ${val(from)});`);
      emit(`if (${item} == HOLE) break;`);
    }, () => enter(names.scopeOf.get(node), () => {
      bindLoop(node.left, op(item, T.string));
      statement(node.body);
    }));
    emit("}");
  }

  function switchStatement(node: Node, labels: string[]) {
    let on = expression(node.discriminant);
    if (on.mutable) on = temp(on.c, on.t, on.rep);
    const context: Context = { kind: "loop", labels, id: ++counter };
    const { cases } = node, id = context.id;
    emit("{");
    enter(names.scopeOf.get(node), () => {
      const otherwise = cases.findIndex((each: Node) => !each.test);
      const tests = cases.filter((each: Node) => each.test);
      const end = otherwise >= 0 ? `goto case${id}_${otherwise};` : `goto break${id};`;
      if (otherwise < 0) context.breaks = true;
      if (tests.length > 2 && tests.every((each: Node) => typeof each.test.value === "string") && new Set(tests.map((each: Node) => each.test.value)).size === tests.length) {
        emit(`switch (js_known_key(${val(on)})) {`);
        cases.forEach((each: Node, index: number) => { if (each.test) emit(`case ${atoms.add(each.test.value)}: goto case${id}_${index};`); });
        emit(`default: ${end}`);
        emit("}");
      } else {
        cases.forEach((each: Node, index: number) => {
          if (!each.test) return;
          const o = expression(each.test);
          let condition: string;
          if (within(on.t, NUMBER) && within(o.t, NUMBER)) condition = `${as(on, "num")} == ${as(o, "num")}`;
          else if (isExact(o)) condition = `${val(on)} == ${val(o)}`;
          else condition = `js_strict_equal(${val(on)}, ${val(o)})`;
          emit(`if (${condition}) goto case${id}_${index};`);
        });
        emit(end);
      }
      contexts.push(context);
      cases.forEach((each: Node, index: number) => { emit(`case${id}_${index}:;`); statements(each.consequent); });
      contexts.pop();
    });
    emit("}");
    if (context.breaks) emit(`break${id}:;`);
  }

  function tryStatement(node: Node) {
    if (!node.finalizer) return tryCatch(node);
    emit("{");
    protect(() => { if (node.handler) tryCatch(node); else statement(node.block); }, id => {
      statement(node.finalizer);
      emit(`if (exit${id} == 1u << 31) js_throw(thrown${id});`);
    });
    emit("}");
  }

  /** Runs `after` however `body` is left, then goes on the way it was going. */
  function protect(body: () => void, after: (id: number) => void) {
    const context: Context = { kind: "finally", labels: [], id: ++counter, exits: [] };
    const { id } = context;
    emit(`Try try${id}; u32 exit${id}; Value thrown${id} = UNDEFINED;`);
    emit(`if (js_try(&try${id}) == 0) {`);
    contexts.push(context);
    body();
    contexts.pop();
    emit(`js_leave(&try${id}); exit${id} = 0;`);
    emit(`} else { exit${id} = 1u << 31; thrown${id} = S->exception; }`);
    emit(`finally${id}:;`);
    after(id);
    context.exits!.forEach(({ jump }, index) => { emit(`if (exit${id} == ${index + 1}) {`); jump(); emit("}"); });
  }

  function tryCatch(node: Node) {
    const context: Context = { kind: "try", labels: [], id: ++counter };
    const { id } = context, { handler } = node;
    emit("{");
    emit(`Try try${id};`);
    emit(`if (js_try(&try${id}) == 0) {`);
    contexts.push(context);
    statement(node.block);
    contexts.pop();
    emit(`js_leave(&try${id});`);
    emit("} else {");
    if (func.generator) emit("js_pass_return();");
    if (handler.param) {
      const caught = value("S->exception");
      enter(names.scopeOf.get(handler), () => { destructure(handler.param, caught, bindName); statement(handler.body); });
    } else statement(handler.body);
    emit("}");
    emit("}");
  }

  /** Variables written inside a `try` that code after it can see must be in memory, not in a register. */
  function findVolatile(node: Node) {
    if (!node || typeof node !== "object") return;
    if (Array.isArray(node)) { for (const item of node) findVolatile(item); return; }
    if (names.funcOf.has(node) || node.type === "ClassBody") return;
    if (node.type === "TryStatement") {
      const written = new Set<Binding>();
      collectWrites(node.block, written);
      if (node.finalizer && node.handler) collectWrites(node.handler, written);
      const start = node.start, end = node.end;
      for (const binding of written) if (binding.func === func && !(binding.kind !== "var" && binding.scope.start > start && binding.scope.start < end)) volatiles.add(binding);
    }
    for (const key in node) if (key !== "type" && typeof node[key] === "object") findVolatile(node[key]);
  }
  function collectWrites(node: Node, into: Set<Binding>) {
    if (!node || typeof node !== "object") return;
    if (Array.isArray(node)) { for (const item of node) collectWrites(item, into); return; }
    if (names.funcOf.has(node)) return;
    const targets = (pattern: Node) => {
      if (!pattern) return;
      if (pattern.type === "Identifier") { const binding = names.bindingOf.get(pattern); if (binding) into.add(binding); }
      else if (pattern.type === "ObjectPattern") pattern.properties.forEach((p: Node) => targets(p.type === "RestElement" ? p.argument : p.value));
      else if (pattern.type === "ArrayPattern") pattern.elements.forEach(targets);
      else if (pattern.type === "AssignmentPattern") targets(pattern.left);
      else if (pattern.type === "RestElement") targets(pattern.argument);
    };
    if (node.type === "AssignmentExpression") targets(node.left);
    if (node.type === "UpdateExpression") targets(node.argument);
    if (node.type === "VariableDeclarator") targets(node.id);
    if (node.type === "ClassDeclaration") targets(node.id);
    if (node.type === "CallExpression" && node.callee.type === "Super") into.add(names.bindingOf.get(node)!);
    for (const key in node) if (key !== "type" && typeof node[key] === "object") collectWrites(node[key], into);
  }

  // Whole functions

  const texts = new Map<Func, { head: string; body: string; info: string; prototype: string; start: number }>();

  /** Whether giving a generator's parameters their values can run code. */
  const prepares = (target: Func) => target.generator && target.node.params.some((param: Node) => param.type !== "Identifier" && !(param.type === "RestElement" && param.argument.type === "Identifier"));

  /** Lines of C, after the declarations of the variables they use. */
  const written = (body: Line[]) => [
    ...[...locals].map(([binding, type]) => `${volatiles.has(binding) ? "volatile " : ""}${type} ${localName(binding)};`),
    ...body.map(line => typeof line === "string" ? line : line.text),
  ].join("\n");

  function lowerFunction(target: Func) {
    func = target;
    at = target.node.start ?? 0;
    calls.set(target, new Set());
    contexts = [];
    locals = new Map();
    volatiles = new Set();
    out = [];
    const { node } = target;
    const isDirect = direct(target) && called.has(target) || target.kind === "fields";
    const generic = target.escapes || !isDirect;
    returns = { rep: isDirect ? repOf(results.get(target) ?? 0) : "val" };
    findVolatile(node.body);
    const given: string[] = [];

    const body = capture(() => {
      for (const name of ["this", "new.target", "arguments"]) {
        const binding = target.special.get(name);
        if (!binding) continue;
        if (name === "this" && target.kind === "derived") { join(types, binding, OBJECT); declareLocal(binding); if (binding.storage !== "cell") emit(`${place(binding).c} = HOLE;`); continue; }
        if (target.kind === "program" && binding.storage === "local") continue;
        const o = name === "this" ? (target.kind === "program" ? globalObject() : op("this_value", ANY)) : name === "new.target" ? value("js_take_new_target()") : value("js_arguments(argc, argv)", T.object);
        join(types, binding, o.t);
        if (binding.storage === "cell") emit(`${(place(binding), localName(binding))} = js_cell(UNDEFINED);`);
        emit(`${place(binding).c} = ${val(o)};`);
      }
      for (const binding of target.scope.names.values()) if (binding.kind === "param") declareLocal(binding);
      const known = parameters.get(target) ?? [];
      const incoming: Op[] = (node.params ?? []).map((param: Node, index: number) => {
        if (param.type === "RestElement") return value(`js_rest(argc, argv, ${index})`, T.array);
        if (!isDirect) return op(`argv[${index}]`, ANY);
        const t = target.escapes ? ANY : known[index] ?? 0, rep = repOf(t);
        given.push(`${cType[rep]} p${index}`);
        return op(`p${index}`, t, rep);
      });
      (node.params ?? []).forEach((param: Node, index: number) => destructure(param.type === "RestElement" ? param.argument : param, incoming[index], bindName));
      if (prepares(target)) emit(`js_ready${target.async ? "_async" : ""}();`);
      for (const binding of target.scope.names.values()) {
        if (binding.kind !== "var" || !binding.uses.length) continue;
        if (binding.storage === "cell") declareLocal(binding);
        if (!binding.certain) write(binding, undefinedOp);
      }
      if (target.kind === "fields") lowerFields(target);
      enter({ ...target.scope, names: new Map([...target.scope.names].filter(([, binding]) => binding.kind !== "var")) }, () => {
        if (target.kind === "constructor" && node.fieldsUse) runFields(names.bindingOf.get(node.fieldsUse)!, special(target.special.get("this")!));
        if (node.body.type === "BlockStatement") statements(node.body.body);
        else if (target.kind === "program") programStatements();
        else leave(expression(node.body));
      });
      if (node.body.type === "BlockStatement" || target.kind === "program") {
        if (ends(node.body.type === "BlockStatement" ? node.body.body : node.body)) leave(undefinedOp);
      }
    });

    const cold = target.once ? "ONCE " : "";
    const heads: string[] = [];
    let info = "";
    const length = node.params?.findIndex((param: Node) => param.type === "RestElement" || param.type === "AssignmentPattern");
    const flags = [
      target.kind === "function" && !target.async && !target.generator ? "F_CONSTRUCTOR" : "",
      target.kind === "constructor" ? "F_CONSTRUCTOR | F_CLASS" : target.kind === "derived" ? "F_CONSTRUCTOR | F_CLASS | F_DERIVED" : "",
      target.special.has("new.target") || target.kind === "derived" ? "F_READS_TARGET" : "", target.async ? "F_ASYNC" : "", target.generator ? "F_GENERATOR" : "", prepares(target) ? "F_PREPARES" : "", target.arrow ? "F_ARROW" : "",
    ].filter(Boolean).join(" | ") || "0";
    const needsArgv = node.params?.length ?? 0;
    const split = isSplit(target);
    const generated = `${needsArgv}, ${length === undefined ? 0 : length < 0 ? needsArgv : length}, ${flags}, ${target.captures.length}`;
    const entry = split ? (target.async ? (target.generator ? "start_async_generator" : "start_async") : target.generator ? "start_generator" : "class_called") : `fn_${target.id}`;
    const nameKey = target.name && !target.name.startsWith("#fields") ? atoms.add(target.name) : "0";
    if (generic && target.kind !== "program") info = split
      ? `{ ${entry}, ${nameKey}, ${generated} }, { fn_${target.id} },`
      : `{ ${entry}, ${nameKey}, ${generated} },`;
    else if (needsClosure(target) && target.kind !== "program") info = `{ .captured = ${target.captures.length} },`;
    let head: string, text = `${returns.label ? `${cType[returns.rep]} result;\n` : ""}${written(body)}`;
    if (target.kind === "program") head = "ONCE static void run_program(void)";
    else if (isDirect) {
      head = `${cold}static ${cType[returns.rep]} known_${target.id}(${["Function* self", "Value this_value", ...given].join(", ")})`;
      if (generic) {
        const passed = node.params.map((_: Node, index: number) => `argv[${index}]`);
        const result = `known_${target.id}(${["self", "this_value", ...passed].join(", ")})`;
        heads.push(`static Value fn_${target.id}(Function* self, Value this_value, u32 argc, const Value* argv)`);
        text += `\n}\n${heads[0]} {\nreturn ${as(op(result, results.get(target) ?? 0, returns.rep), "val")};`;
      }
    } else head = `${cold}static Value fn_${target.id}(Function* self, Value this_value, u32 argc, const Value* argv)`;
    texts.set(target, { head, body: text, info, start: node.start ?? 0, prototype: [head, ...heads].map(each => `${each};`).join("\n") });
  }

  function lowerFields(target: Func) {
    const self = special(target.special.get("this")!);
    const fields: Node[] = target.node.fields ?? [];
    const method = (field?: Node) => field ? val(read(names.bindingOf.get(field.methodUse)!)) : "HOLE";
    for (const field of fields) if (field.type === "MethodDefinition") {
      const { kind, key } = field, pair = fields.find(other => other !== field && other.type === "MethodDefinition" && other.key.name === key.name);
      if (kind === "method") emit(`js_add_method(${val(self)}, ${keyName(key)}, ${method(field)});`);
      else if (!pair || field.start < pair.start) emit(`js_add_accessor(${val(self)}, ${keyName(key)}, ${(kind === "get" ? [field, pair] : [pair, field]).map(method).join(", ")});`);
    }
    for (const field of fields) {
      if (field.type === "MethodDefinition") continue;
      const key = field.computed ? `js_atom(${val(read(names.bindingOf.get(field.keyUse)!))})` : keyName(field.key);
      const o = field.value ? expression(field.value) : undefinedOp;
      emit(`js_add_field(${val(self)}, ${key}, ${val(o)});`);
    }
  }

  for (let round = 0; ; round++) {
    changed = false;
    unset.clear();
    sites = 0; counter = 0; data.length = 0;
    literals.clear(); literalsLength = 0; infos.clear(); infosLength = 0;
    const seen = called.size;
    // Which functions can run, found from the program down.
    reached.clear();
    calls.clear();
    const order: Func[] = [];
    const visit = (target: Func) => { order.push(target); lowerFunction(target); };
    visit(names.program);
    const done = new Set<Func>([names.program]);
    for (let again = true; again;) {
      again = false;
      for (const target of [...reached]) if (!done.has(target)) { done.add(target); visit(target); again = true; }
    }
    if (!changed && seen === called.size) for (const give of unset) give();
    if (!changed && seen === called.size) {
      // Calls through a value check the stack. Functions that call each other directly must do so themselves.
      for (const target of cycles(calls)) { const text = texts.get(target)!; text.body = `js_enter();\n${text.body}`; }
      const kept = order.map(target => texts.get(target)!);
      return {
        tables: [
          ...pieces.map(piece => `${piece.head};`), ...kept.map(text => text.prototype),
          "static const FunctionInfo infos[] = {", ...[...infos.keys()].map(target => texts.get(target)!.info), "{ 0 } };",
          "static const Small literals[] = {", ...[...literals.values()].map(literal => literal.row), "0 };",
        ].join("\n"),
        code: [...data, ...pieces.map(text => `${text.head} {\n${text.body}\n}`), ...kept.map(text => `${text.head} {//@${text.start}\n${text.body}\n}`)].join("\n"),
        atoms, sites, globals: names.globals, names, functions: new Map(order.map(target => [target.id, target.name || target.binding?.name || ""])),
        wide: [...infos.keys()].some(({ node, captures }) => node.params?.length > 255 || captures.length > 65535),
      };
    }
    if (round > 100) throw new Error("types did not settle");
  }
}

/**
 * Finds `const $ = c(8)`, where `c` gives a component its memo slots and `$` is only ever used as `$[3]`.
 * Such slots can be read and written where they are, like variables.
 */
function findMemos(ast: Node, names: Resolution): Map<Binding, number> {
  const makers = new Set<Func>(), indexes = new Map<Node, number>(), made = new Map<Binding, { maker: Func; count: number }>();
  const visit = (node: Node, func: Func, parent?: Node) => {
    if (!node || typeof node !== "object") return;
    if (Array.isArray(node)) { for (const item of node) visit(item, func, parent); return; }
    func = names.funcOf.get(node) ?? func;
    const isIndex = (key: Node) => key.type === "Literal" && Number.isInteger(key.value) && key.value >= 0;
    if (node.type === "CallExpression" && node.callee.name === MEMO_SLOTS && !names.bindingOf.has(node.callee)) makers.add(func);
    else if (node.type === "VariableDeclarator" && node.id.type === "Identifier" && node.init?.type === "CallExpression") {
      const { callee, arguments: args } = node.init, binding = names.bindingOf.get(node.id)!, maker = names.bindingOf.get(callee)?.known;
      if (maker && args.length === 1 && isIndex(args[0])) made.set(binding, { maker, count: args[0].value });
    } else if (node.type === "MemberExpression" && node.computed && !node.optional && node.object.type === "Identifier" && isIndex(node.property)) {
      // What calls or deletes a property needs the object it is on.
      const plain = !(["ChainExpression", "UnaryExpression"].includes(parent.type) || parent.callee === node || parent.tag === node);
      if (plain) indexes.set(node.object, node.property.value);
    }
    for (const key in node) if (key !== "type" && typeof node[key] === "object") visit(node[key], func, node);
  };
  visit(ast, names.program);
  return new Map([...made].filter(([binding, { maker, count }]) => makers.has(maker) && binding.storage === "local" && !binding.writes && !binding.checked
    && binding.uses.every(use => use.func === binding.func && (use.declares || indexes.has(use.node) && indexes.get(use.node)! < count))).map(([binding, { count }]) => [binding, count]));
}

/** The functions that can reach themselves. */
function cycles(calls: Map<Func, Set<Func>>): Func[] {
  const depths = new Map<Func, number>(), path: Func[] = [], found: Func[] = [];
  const visit = (func: Func): number => {
    const depth = path.push(func);
    depths.set(func, depth);
    let lowest = depth;
    for (const target of calls.get(func)!) lowest = Math.min(lowest, depths.get(target) ?? visit(target));
    if (lowest === depth) {
      const members = path.splice(depth - 1);
      if (members.length > 1 || calls.get(func)!.has(func)) found.push(...members);
      for (const member of members) depths.set(member, Infinity);
    }
    return lowest;
  };
  for (const func of calls.keys()) if (!depths.has(func)) visit(func);
  return found;
}

/** What gives a BigInt, whether it is a global or a property. */
const bigintNames = new Set(["BigInt", "BigInt64Array", "BigUint64Array", "getBigInt64", "getBigUint64"]);
function hasBigInt(node: Node): boolean {
  if (!node || typeof node !== "object") return false;
  if (Array.isArray(node)) return node.some(hasBigInt);
  if (node.type === "Literal") return node.bigint != null || bigintNames.has(node.value);
  if (node.type === "Identifier") return bigintNames.has(node.name);
  for (const key in node) if (key !== "type" && typeof node[key] === "object" && hasBigInt(node[key])) return true;
  return false;
}

/** Whether evaluating an expression can run code of the program that changes something. */
function acts(node: Node): boolean {
  if (!node || typeof node !== "object") return false;
  if (Array.isArray(node)) return node.some(acts);
  if (node.type === "FunctionExpression" || node.type === "ArrowFunctionExpression") return false;
  if (node.type === "UnaryExpression" && node.operator === "delete") return true;
  if (["CallExpression", "NewExpression", "AssignmentExpression", "UpdateExpression", "TaggedTemplateExpression", "YieldExpression", "AwaitExpression", "ClassExpression"].includes(node.type)) return true;
  for (const key in node) if (key !== "type" && typeof node[key] === "object" && acts(node[key])) return true;
  return false;
}

/** Whether running can reach the end of these statements. */
function ends(statements: Node[]): boolean {
  const last = statements.at(-1);
  if (!last) return true;
  if (last.type === "ReturnStatement" || last.type === "ThrowStatement") return false;
  if (last.type === "BlockStatement") return ends(last.body);
  if (last.type === "IfStatement") return !last.alternate || ends([last.consequent]) || ends([last.alternate]);
  return true;
}
