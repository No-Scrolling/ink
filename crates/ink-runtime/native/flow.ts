// Follows every value through a whole program, to find what each expression can be and which functions run.
//
// It starts from nothing: a function runs once something that runs calls it, a branch is taken once its test
// can go that way, and a name or property holds what those have put there. It ends when nothing changes. What
// the program never gets to is then never followed, so what only that could cause does not count.
//
// So an empty value has to mean that nothing gets there, and never that there is no rule. What has no rule here
// can be anything, and gives away what it is given. A function of the language that gives nothing although it was
// called with something can give anything too, unless it is in `passing`. When nothing changes any more, each
// expression that was followed and has no value must have a reason for that, or it can be anything after all.
//
// An object stands for all that one place in the program makes. One that code out of sight is given is
// `escaped`: anything can be read from it, and its functions can be called with anything.

import { memberNames } from "./members.ts";
import { keyText, type Binding, type Func, type Node, type Resolution } from "./scope.ts";

export type Primitive = string | number | boolean | null | undefined;

const STRING = 1, NUMBER = 2, BIGINT = 4;
/** A name can be this many different texts or numbers before only their type is known. */
const TEXTS = 24, NUMBERS = 12;
/** Programs that take more steps than this for their size are left as they are. */
const STEPS = 60;

/** What a value can be. */
export class Value {
  /** Anything that code out of sight has or makes. */
  any = false;
  kinds = 0;
  consts?: Set<Primitive>;
  objects?: Set<Thing>;

  get isEmpty() { return !this.any && !this.kinds && !this.consts?.size && !this.objects?.size; }
  /** Its only possible value, in an object because that can be `undefined`. */
  get only(): { is: Primitive } | undefined {
    return !this.any && !this.kinds && !this.objects?.size && this.consts?.size === 1 ? { is: this.consts.values().next().value } : undefined;
  }
  get canBeTrue(): boolean {
    if (this.any || this.kinds || this.objects?.size) return true;
    if (this.consts) for (const each of this.consts) if (each) return true;
    return false;
  }
  get canBeFalse(): boolean {
    if (this.any || this.kinds) return true;
    if (this.consts) for (const each of this.consts) if (!each) return true;
    return false;
  }
  get hasOnlyKnownPrimitives(): boolean { return !this.any && !this.kinds; }
  get canBeNullish(): boolean { return this.any || !!this.consts && (this.consts.has(undefined) || this.consts.has(null)); }

  /** Adds everything that another value can be, and tells if that changed it. */
  take(from: Value): boolean {
    let changed = false;
    if (from.any && !this.any) { this.any = changed = true; this.kinds = 0; this.consts = undefined; }
    if (!this.any) {
      if (from.kinds & ~this.kinds) { this.kinds |= from.kinds; changed = true; this.#settle(); }
      if (from.consts) for (const each of from.consts) if (this.#takeConst(each)) changed = true;
    }
    if (from.objects) for (const each of from.objects) if (!this.objects?.has(each)) { (this.objects ??= new Set()).add(each); changed = true; }
    return changed;
  }
  #takeConst(value: Primitive): boolean {
    const kind = typeof value === "string" ? STRING : typeof value === "number" ? NUMBER : 0;
    if (kind & this.kinds || this.consts?.has(value) && !Object.is(value, -0)) return false;
    // A set does not tell the two zeros apart.
    if (Object.is(value, -0)) { this.kinds |= NUMBER; this.#settle(); return true; }
    (this.consts ??= new Set()).add(value);
    if (kind) {
      let count = 0;
      for (const each of this.consts) if (typeof each === typeof value) count++;
      if (count > (kind === STRING ? TEXTS : NUMBERS)) { this.kinds |= kind; this.#settle(); }
    }
    return true;
  }
  #settle() {
    if (this.consts) for (const each of this.consts) if (typeof each === "string" && this.kinds & STRING || typeof each === "number" && this.kinds & NUMBER) this.consts.delete(each);
  }
}

const constant = (...values: Primitive[]): Value => { const value = new Value(); for (const each of values) value.take(Object.assign(new Value(), Object.is(each, -0) ? { kinds: NUMBER } : { consts: new Set([each]) })); return value; };
const kind = (kinds: number): Value => Object.assign(new Value(), { kinds });
const thing = (of: Thing): Value => Object.assign(new Value(), { objects: new Set([of]) });
const all = (...values: Value[]): Value => { const value = new Value(); for (const each of values) value.take(each); return value; };
const ANY = Object.assign(new Value(), { any: true }), NOTHING = new Value(), UNDEFINED = constant(undefined), BOOLEAN = constant(true, false);
const TEXT = kind(STRING), COUNT = kind(NUMBER), PRIMITIVE = kind(STRING | NUMBER | BIGINT);
/** What is in JSON, other than its objects. */
const PLAIN = all(kind(STRING | NUMBER), BOOLEAN, constant(null));

/** What a name, a property or a result can hold, and who has to look again when that grows. */
class Cell extends Value {
  readonly readers = new Set<Unit>();
  /** Code out of sight can read it, or only go through it to a property. */
  shown: boolean | "through" = false;
  /** Something that runs sets it, even if that never has a value to set it to. */
  given = false;
}

type Accessor = { get?: Cell; set?: Cell };

/** An object, a function or a symbol: every one that a place in the program makes. */
export class Thing {
  readonly properties = new Map<string, Cell>();
  /** What it has from the start, and keeps unless it can be `lost`, where `*` is any of them. */
  readonly sure = new Set<string>();
  readonly lost = new Set<string>();
  accessors?: Map<string, Accessor>;
  /** What was set by a name that is not known, or as an element of an array. */
  others?: Cell;
  /** The objects whose properties it was given, other than those named `without`. */
  copies?: { from: Cell; without: Set<string>; /** Only some of them. */ partly: boolean }[];
  prototype?: Cell;
  func?: Func;
  /** The function or object of the language that it is. */
  builtin?: string;
  /** Its class is known to the language: `Object`, `Array`, `Map`. `Data` is an object or array of nothing but data, which came from outside. */
  base = "Object";
  escaped = false;
  /** Its elements can have moved. */
  mixed = false;
  /** An array which can have been given more than elements. */
  wild = false;
  /** Those who asked about more than the value of a property. */
  readonly form = new Cell();
  /** Those who went through all its properties. */
  readonly names = new Cell();
  /** Keys and values of a `Map`, what a promise or an iterator gives, and so on. */
  readonly inside = new Map<string, Cell>();
  /** Set for a symbol that is the same each time. */
  symbol?: string;
  constructor(readonly node?: Node) {}
}

/** The code that is followed in one go. */
interface Unit { func?: Func; node: Node; again: boolean }

interface Arguments { list: Value[]; /** What every argument after those can be. */ rest?: Value }
/** What a function of Ink does for each place that calls it. */
type Model = (this: Flow, of: Thing, args: Arguments, node: Node, make: string) => Value;
type Handler = (self: Value, args: Arguments, node: Node, make: string) => Value;

const errors = ["Error", "TypeError", "RangeError", "SyntaxError", "ReferenceError", "EvalError", "URIError"];
const builtinRoots = new Set(["Object", "Array", "Map", "Set", "WeakMap", "WeakSet", "Symbol", "Math", "Number", "String", "Boolean", "JSON", "Promise", "Function", "Reflect", ...errors]);
const wellKnown = ["iterator", "asyncIterator", "hasInstance", "toPrimitive", "toStringTag", "species", "isConcatSpreadable", "unscopables", "match", "matchAll", "replace", "search", "split"];

/** What calls of the language's own functions do. A method is `Array.map`, and what is on an object itself `Array:from`. */
const handlers: Record<string, Handler> = Object.create(null);
/** What a component keeps from one render to the next is kept for each hook, which the functions themselves do not show. */
const models: Record<string, Model> = Object.create(null);
/** The first argument of a method that is made a number, and the next is too. */
const numbers = new Map<string, number>();
/** Those that give nothing when a function of the program which they call never returns. */
const passing = new Set(["Function.call", "Function.apply", "Array.reduce", "Array.reduceRight"]);
/** Properties of the language's own objects which are not functions. */
const properties: Record<string, Value> = Object.assign(Object.create(null), { "Map.size": COUNT, "Set.size": COUNT, ...Object.fromEntries(errors.map(name => [`${name}.name`, TEXT])) });

/** What the runtime has on its own objects, some of which the engine that runs this may lack. */
const ofRuntime = memberNames();
/** Whether the constructor or prototype of an object, to which names lead that it was not given, has a member. */
const isReached = (base: string, name: string): boolean => [Object, (globalThis as never as Record<string, typeof Object>)[base]].some(root => typeof root === "function" && (name in root || name in (root.prototype ?? {})));

/** Whether something here says what a function of the language gives. What has no rule can give anything. */
export const hasRule = (name: string): boolean => name in handlers || name in properties;

const prototypeOf = (base: string): object | undefined => (globalThis as unknown as Record<string, { prototype?: object }>)[base]?.prototype;

export class Flow {
  readonly #facts = new Map<Node, Value>();
  readonly #cells = new Map<Binding, Cell>();
  readonly #units = new Map<Func, Unit>();
  readonly #parameters = new Map<Func, Cell[]>();
  readonly #results = new Map<Func, Cell>();
  readonly #selves = new Map<Func, Cell>();
  readonly #homes = new Map<Func, Thing>();
  readonly #onlyKeys = new Map<Node, string>();
  readonly #newTargets = new Map<Func, Cell>();
  readonly #things = new Map<Node, Map<string, Thing>>();
  readonly #builtins = new Map<string, Thing>();
  readonly #symbols = new Map<string, Thing>();
  readonly #queue: Unit[] = [];
  /** What the program sets on objects of the language: `name` on a prototype, and `Error:name` on anything else. `*` is a name that is not known. */
  readonly #patched = new Set<string>();
  readonly #patches = new Cell();
  /** Whether what is out of sight can be one of the language's own objects which the program has got hold of. */
  readonly #loose = new Cell();
  /** Arrays have elements which are not their own. */
  #patchedItems = false;
  #unit!: Unit;
  #chainStops = false;
  #grew = false;
  /** Whether everything was followed to the end. */
  readonly complete: boolean;
  steps = 0;

  constructor(readonly text: string, readonly names: Resolution, body: Node[], /** Whether code is Ink's own. */ readonly isOwn: (node: Node) => boolean = () => false) {
    const program = names.program;
    for (const node of body) this.#queue.push({ func: program, node, again: true });
    this.#hoist(body);
    const limit = Math.max(200000, text.length * STEPS), seen = new Set(this.#queue);
    // Facts only hold once going through all the code again finds nothing new. One which was not
    // looked at again after something it depends on changed would otherwise go unnoticed.
    do {
      if (!this.#queue.length) for (const unit of seen) { unit.again = true; this.#queue.push(unit); }
      this.#grew = false;
      while (this.#queue.length && this.steps < limit) {
        const unit = this.#queue.shift()!;
        seen.add(unit);
        unit.again = false;
        this.#unit = unit;
        if (unit.func === program) this.#statement(unit.node); else this.#body(unit.func!);
      }
      // This goes through everything again too, now with what those can be.
      if (!this.#grew) this.#grew = this.#findUnexplained();
    } while (this.#grew && this.steps < limit);
    this.complete = !this.#queue.length && !this.#grew;
  }

  /** Expressions that have no value and no reason for that, which can be anything. */
  readonly #unexplained = new Set<Node>();
  #findUnexplained(): boolean {
    const before = this.#unexplained.size;
    for (const [node, value] of this.#facts) if (value.isEmpty && !this.#isExplained(node)) this.#unexplained.add(node);
    return this.#unexplained.size > before;
  }

  /** Whether it is known why an expression, or a property that a pattern takes, never has a value. */
  #isExplained(node: Node): boolean {
    for (const key in node) for (const child of Array.isArray(node[key]) ? node[key] : [node[key]]) if (child?.type && this.#facts.get(child)?.isEmpty) return true;
    switch (node.type) {
      case "Identifier": return this.#cell(this.names.bindingOf.get(node)!).given;
      case "MemberExpression": return onlyNullish(this.#facts.get(node.object) ?? NOTHING);
      case "CallExpression": case "NewExpression": case "TaggedTemplateExpression": {
        const callee = this.#facts.get(node.callee ?? node.tag);
        return !!callee && !callee.any && [...callee.objects ?? []].every(each => !each.builtin || passing.has(each.builtin));
      }
      default: return false;
    }
  }

  /** What an expression can be, or `undefined` for one that nothing gets to. */
  valueOf(node: Node): Value | undefined { return this.#facts.get(node); }
  runs(func: Func): boolean { return this.#units.has(func); }
  /** What a property of an expression's value can be. */
  propertyOf(node: Node, name: string): Value | undefined { const value = this.#facts.get(node); return value && this.#member(value, name); }
  /** What the elements of the arrays that a property can hold can be, if it holds nothing else. */
  itemsOf(node: Node, name: string): Value | undefined {
    const lists = this.propertyOf(node, name), into = new Value();
    if (!lists?.objects?.size || !lists.hasOnlyKnownPrimitives || lists.consts?.size) return undefined;
    for (const each of lists.objects) {
      if (each.base !== "Array" || each.escaped || each.copies) return undefined;
      for (const [key, cell] of each.properties) if (/^\d+$/.test(key)) into.take(cell);
      if (each.others) into.take(each.others);
      if (each.inside.has("holes")) into.take(UNDEFINED);
    }
    return into;
  }

  // Cells

  #read(cell: Cell): Cell { cell.readers.add(this.#unit); return cell; }

  #give(cell: Cell, value: Value) {
    cell.given = true;
    if (value === cell || !cell.take(value)) return;
    if (cell.shown) this.#escape(cell, cell.shown === "through");
    this.#wake(cell);
  }

  #wake(cell: Cell) { this.#grew = true; for (const reader of cell.readers) if (!reader.again) { reader.again = true; this.#queue.push(reader); } }

  #cell(binding: Binding): Cell {
    let cell = this.#cells.get(binding);
    if (!cell) {
      this.#cells.set(binding, cell = new Cell());
      // It can be read before it is set.
      if (binding.kind === "var" && !binding.certain) this.#give(cell, UNDEFINED);
    }
    return cell;
  }

  #at<K>(map: Map<K, Cell>, key: K): Cell {
    let cell = map.get(key);
    if (!cell) map.set(key, cell = new Cell());
    return cell;
  }

  #thing(node: Node, make = "", start?: (made: Thing) => void): Thing {
    let made = this.#things.get(node);
    if (!made) this.#things.set(node, made = new Map());
    let found = made.get(make);
    if (!found) { made.set(make, found = new Thing(node)); start?.(found); }
    return found;
  }

  #inside(of: Thing, name: string): Cell {
    let cell = of.inside.get(name);
    if (!cell) {
      of.inside.set(name, cell = new Cell());
      if (of.escaped) { cell.shown = true; cell.take(ANY); }
    }
    return cell;
  }

  #property(of: Thing, name: string): Cell {
    let cell = of.properties.get(name);
    if (!cell) {
      of.properties.set(name, cell = new Cell());
      if (of.escaped) { cell.shown = true; cell.take(ANY); }
      this.#wake(of.names);
    }
    return cell;
  }

  /** All the properties it has by name. */
  #named(of: Thing): Map<string, Cell> { this.#read(of.names); return of.properties; }

  #others(of: Thing): Cell {
    if (!of.others) {
      of.others = new Cell();
      if (of.escaped) { of.others.shown = true; of.others.take(ANY); }
      this.#wake(of.form);
    }
    return of.others;
  }

  /** Code out of sight gets hold of a value. */
  #escape(value: Value, through = false) { if (value.objects) for (const each of value.objects) if (!through || !each.builtin) this.#escapeThing(each); }

  #escapeThing(each: Thing) {
    if (each.builtin === "globalThis" || each.builtin?.endsWith(".prototype")) this.#give(this.#loose, ANY);
    if (each.escaped || each.symbol !== undefined || each.builtin) return;
    each.escaped = true;
    const show = (cell: Cell) => { cell.shown = true; this.#escape(cell); this.#give(cell, ANY); };
    for (const cell of each.properties.values()) show(cell);
    for (const cell of each.inside.values()) show(cell);
    if (each.others) show(each.others);
    if (each.prototype) { each.prototype.shown = "through"; this.#escape(each.prototype, true); }
    for (const { from } of each.copies ?? []) this.#showAll(from);
    for (const { get, set } of each.accessors?.values() ?? []) for (const cell of [get, set]) if (cell) { cell.shown = true; this.#escape(cell); }
    this.#wake(each.form);
    if (each.func) {
      const before = this.#unit;
      const args = { list: [], rest: ANY };
      if (!this.#isClass(each)) this.#invokeFunc(each, ANY, args, true);
      if (this.#isClass(each) || each.func.kind === "function") this.#construct(each, args, true);
      this.#unit = before;
    }
  }

  /** What objects hold escapes, though they themselves do not. */
  #showAll(from: Cell) {
    from.shown = true;
    this.#escape(from);
  }

  // Properties

  /** Adds what a property can be, and tells if the object has it for sure. */
  #get(of: Thing, name: string, into: Value, self: Value, seen = new Map<Thing, boolean>()): boolean {
    if (of.escaped) { into.take(ANY); return true; }
    this.#read(of.form);
    if (of.func?.generator && name === "prototype") { into.take(ANY); return true; }
    if (of.func && name === "prototype" && !of.func.arrow && of.func.kind !== "method") { into.take(this.#read(this.#prototypeOf(of))); return true; }
    if (of.symbol !== undefined) return name === "description" ? (into.take(all(TEXT, UNDEFINED)), true) : this.#ofBase("Symbol", name, into);
    if (seen.has(of)) return seen.get(of)!;
    if (this.#own(of, name, into, self, seen)) return true;
    if (of.builtin) { this.#ofBuiltin(of, name, into); return true; }
    if (of.func && this.#ofFunction(of, name, into)) return true;
    if (of.prototype) {
      this.#read(of.prototype);
      if (of.prototype.any) into.take(ANY);
      let found = !!of.prototype.objects?.size && !of.prototype.any;
      if (of.prototype.objects) for (const each of of.prototype.objects) if (!this.#get(each, name, into, self, seen)) found = false;
      if (of.prototype.canBeNullish) { into.take(UNDEFINED); return false; }
      return found;
    }
    return this.#ofBase(of.base, name, into);
  }

  #own(of: Thing, name: string, into: Value, self: Value, seen = new Map<Thing, boolean>()): boolean {
    if (of.escaped) { into.take(ANY); return true; }
    const before = seen.get(of);
    if (before !== undefined) return before;
    seen.set(of, false);
    const found = this.#ownOnce(of, name, into, self, seen);
    seen.set(of, found);
    return found;
  }

  #ownOnce(of: Thing, name: string, into: Value, self: Value, seen: Map<Thing, boolean>): boolean {
    this.#read(of.form);
    const hasLength = isList(of), isIndex = hasLength && /^\d+$/.test(name);
    if (hasLength && name === "length") { into.take(COUNT); if (of.base === "Array") return true; }
    into.take(this.#read(this.#property(of, name)));
    if (of.others && (!hasLength || isIndex || of.wild)) into.take(this.#read(of.others));
    if (isIndex && of.mixed) { for (const [other, cell] of this.#named(of)) if (/^\d+$/.test(other)) into.take(this.#read(cell)); return false; }
    const accessor = of.accessors?.get(name);
    if (accessor) { if (accessor.get) into.take(this.#call(this.#read(accessor.get), self, { list: [] }, of.node)); else into.take(UNDEFINED); }
    let found = !!accessor || of.sure.has(name) && !of.lost.has(name) && !of.lost.has("*");
    for (const { from, without, partly } of of.copies ?? []) if (!without.has(name)) {
      this.#read(from);
      if (from.any) { into.take(ANY); continue; }
      let every = !!from.objects?.size && !from.kinds && !from.consts?.size;
      if (from.objects) for (const each of from.objects) if (!this.#own(each, name, into, thing(each), seen)) every = false;
      if (every && !partly) found = true;
    }
    return found;
  }

  #ofBase(base: string, name: string, into: Value): boolean {
    if (base === "Data" || base === "Arguments" && name === "@iterator") base = "Array";
    if (base === "Arguments") base = "Object";
    this.#read(this.#patches);
    if (this.#isPatched(name)) { into.take(ANY); return false; }
    const key = name[0] !== "@" ? name : wellKnown.includes(name.slice(1)) ? (Symbol as never as Record<string, symbol>)[name.slice(1)] : undefined;
    for (const at of base === "Object" ? [base] : [base, "Object"]) {
      if (`${at}.${name}` in properties) { into.take(properties[`${at}.${name}`]); return true; }
      if (`${at}.${name}` in handlers) { into.take(thing(this.#builtin(`${at}.${name}`))); return true; }
      const prototype = prototypeOf(at);
      // One that is not known here can still be there.
      if (!prototype || key !== undefined && key in prototype || ofRuntime.has(`${at}.prototype.${name}`)) { into.take(ANY); return true; }
    }
    into.take(UNDEFINED);
    return false;
  }

  #ofFunction(of: Thing, name: string, into: Value): boolean {
    if (name === "length") { into.take(COUNT); return true; }
    if (name === "name" || name === "@toStringTag" && (of.func!.async || of.func!.generator)) { into.take(TEXT); return true; }
    if (of.prototype) return false;
    this.#ofBase("Function", name, into);
    return true;
  }

  #ofBuiltin(of: Thing, name: string, into: Value) {
    this.#read(this.#patches);
    const path = of.builtin!, key = `${path}:${name}`;
    if (this.#isPatched(name) || this.#isPatched(name, `${path}:`)) into.take(ANY);
    else if (key in handlers) into.take(thing(this.#builtin(key)));
    else if (path === "globalThis") into.take(this.#global(name));
    else if (name === "prototype" && builtinRoots.has(path)) into.take(thing(this.#builtin(`${path}.prototype`)));
    else if (path === "Math" || path === "Number") {
      const value = (globalThis as unknown as Record<string, Record<string, unknown>>)[path][name];
      into.take(typeof value === "number" ? constant(value) : ANY);
    } else if (path === "Symbol" && wellKnown.includes(name)) into.take(thing(this.#symbol(name)));
    else if (path.endsWith(".prototype") && `${path.slice(0, -10)}.${name}` in handlers) into.take(thing(this.#builtin(`${path.slice(0, -10)}.${name}`)));
    else if (path.endsWith(".prototype")) this.#ofBase(path.slice(0, -10), name, into);
    else if (path === "anything" && isReached(of.base, name)) into.take(ANY);
    else if (path.includes(".") || path.includes(":") || path === "anything") this.#ofBase("Function", name, into);
    else into.take(ANY);
  }

  #builtin(name: string): Thing {
    let found = this.#builtins.get(name);
    if (!found) { this.#builtins.set(name, found = new Thing()); found.builtin = name; }
    return found;
  }

  /** What a name that is not known can find on objects of a class besides their own properties. */
  #inherited(base: string): Value {
    const key = `anything ${base}`;
    let found = this.#builtins.get(key);
    if (!found) { this.#builtins.set(key, found = new Thing()); found.builtin = "anything"; found.base = base; }
    return thing(found);
  }

  #symbol(name: string): Thing {
    let found = this.#symbols.get(name);
    if (!found) { this.#symbols.set(name, found = new Thing()); found.symbol = `@${name}`; }
    return found;
  }

  /** Reads a property of whatever a value can be. */
  #member(object: Value, name: string): Value {
    const into = new Value();
    if (object.any) into.take(ANY);
    if (object.objects) for (const each of object.objects) this.#get(each, name, into, thing(each));
    if (object.kinds & STRING || object.consts && [...object.consts].some(each => typeof each === "string")) {
      if (name === "length") into.take(COUNT); else if (/^\d+$/.test(name)) into.take(all(TEXT, UNDEFINED)); else this.#ofBase("String", name, into);
    }
    if (object.kinds & NUMBER || object.consts && [...object.consts].some(each => typeof each === "number")) this.#ofBase("Number", name, into);
    if (object.kinds & BIGINT) into.take(ANY);
    if (object.consts && [...object.consts].some(each => typeof each === "boolean")) this.#ofBase("Boolean", name, into);
    return into;
  }

  /** The names that a computed key can be, or `undefined` if there is no telling. */
  #keys(key: Value): string[] | undefined {
    if (key.any || key.kinds) return undefined;
    const found = key.consts ? [...key.consts].map(String) : [];
    if (key.objects) for (const each of key.objects) { if (each.symbol === undefined) return undefined; found.push(each.symbol); }
    return found;
  }

  /** Ink's own modules only look up what was set. */
  #memberBy(object: Value, key: Value, wasSet = false): Value {
    const names = this.#keys(key), into = new Value();
    if (names) { for (const name of names) into.take(this.#member(object, name)); return into; }
    this.#convert(key);
    if (object.any || object.kinds & BIGINT) into.take(ANY);
    const isIndex = isNumber(key);
    if (object.kinds & STRING || object.consts && [...object.consts].some(each => typeof each === "string")) { into.take(all(TEXT, UNDEFINED)); if (!isIndex) into.take(all(COUNT, this.#inherited("String"))); }
    if (object.kinds & NUMBER || object.consts && [...object.consts].some(each => typeof each === "number" || typeof each === "boolean")) into.take(all(UNDEFINED, this.#inherited("Number"), this.#inherited("Boolean")));
    if (object.objects) for (const each of object.objects) this.#everything(each, into, isIndex, wasSet);
    return into;
  }

  /** Adds all that an object can hold. */
  #everything(of: Thing, into: Value, isIndex = false, wasSet = false, self = of, seen = new Set<Thing>()) {
    if (of.builtin === "globalThis") this.#give(this.#loose, ANY);
    if (of.escaped || of.builtin || of.symbol !== undefined) { into.take(ANY); return; }
    if (seen.has(of)) return;
    seen.add(of);
    this.#read(of.form);
    into.take(UNDEFINED);
    for (const [name, cell] of this.#named(of)) if (!isIndex || !isList(of) || /^\d+$/.test(name)) into.take(this.#read(cell));
    if (of.others) into.take(this.#read(of.others));
    for (const { get } of of.accessors?.values() ?? []) if (get) into.take(this.#call(this.#read(get), thing(self), { list: [] }, of.node));
    for (const { from } of of.copies ?? []) {
      this.#read(from);
      if (from.any) into.take(ANY);
      if (from.objects) for (const each of from.objects) this.#everything(each, into, false, wasSet, each, seen);
    }
    if (isIndex) return;
    // A name can also be one that every object has.
    if (!wasSet) into.take(this.#inherited(of.base));
    if (of.func) into.take(PRIMITIVE);
    if (of.prototype) {
      this.#read(of.prototype);
      if (of.prototype.any) into.take(ANY);
      if (of.prototype.objects) for (const each of of.prototype.objects) this.#everything(each, into, false, wasSet, self, seen);
    }
    if (isList(of)) into.take(COUNT);
  }

  #set(object: Value, name: string, value: Value, sure = false) {
    if (object.any) { this.#escape(value); this.#patchAny([name]); }
    if (object.objects) for (const each of object.objects) this.#setOn(each, name, value, sure);
  }

  #setOn(of: Thing, name: string, value: Value, sure = false) {
    if (of.builtin) {
      // What the host calls is only given data.
      if (/^__ink(Receive|ResolveNativeResult)$/.test(name) && of.builtin === "globalThis") { const given = this.#data(this.names.program.node, name); this.#call(value, UNDEFINED, { list: [], rest: given }, undefined); return; }
      this.#patch(of, [name]);
      this.#escape(value);
      return;
    }
    if (of.symbol !== undefined) return;
    if (name === "__proto__") { this.#escape(value); this.#escapeThing(of); return; }
    if (!sure && !of.escaped) {
      const setter = this.#setter(of, name);
      if (setter) { this.#call(this.#read(setter), thing(of), { list: [value] }, of.node); return; }
    }
    if (of.base === "Array" && name === "length") { this.#convert(value); this.#mix(of); if (value.only?.is !== 0) this.#skip(of); return; }
    if (isList(of) && /^\d+$/.test(name) && !of.sure.has(name)) this.#skip(of);
    if (hasPower(of, name)) { this.#escape(value); this.#escapeThing(of); return; }
    if (of.func && name === "prototype" && !of.func.arrow) { this.#give(this.#prototypeOf(of), value); return; }
    this.#give(this.#property(of, name), value);
  }

  #setter(of: Thing, name: string, seen = new Set<Thing>()): Cell | undefined {
    this.#read(of.form);
    const accessor = of.accessors?.get(name);
    if (accessor) return accessor.set ?? new Cell();
    if (of.properties.get(name)?.isEmpty === false || !of.prototype || seen.has(of)) return undefined;
    seen.add(of);
    this.#read(of.prototype);
    if (of.prototype.objects) for (const each of of.prototype.objects) { const found = this.#setter(each, name, seen); if (found) return found; }
  }

  #hasSetters(of: Thing, seen = new Set<Thing>()): boolean {
    this.#read(of.form);
    if ([...of.accessors?.values() ?? []].some(each => each.set)) return true;
    if (seen.has(of)) return false;
    seen.add(of);
    return !!of.prototype && (this.#read(of.prototype).any || [...of.prototype.objects ?? []].some(each => this.#hasSetters(each, seen)));
  }

  #setBy(object: Value, key: Value, value: Value) {
    const names = this.#keys(key);
    if (names) { for (const name of names) this.#set(object, name, value); return; }
    this.#convert(key);
    if (object.any) { this.#escape(value); this.#patchAny(isNumber(key) ? ["0"] : undefined); }
    if (object.objects) for (const each of object.objects) {
      if (each.builtin) { this.#patch(each, undefined); this.#escape(value); continue; }
      if (each.symbol !== undefined) continue;
      this.#read(each.form);
      for (const { set } of each.accessors?.values() ?? []) if (set) this.#call(this.#read(set), thing(each), { list: [value] }, each.node);
      if (isList(each)) this.#skip(each);
      if (isList(each) && !each.wild && !isNumber(key)) { each.wild = true; this.#wake(each.form); }
      this.#give(this.#others(each), value);
    }
  }

  #isPatched(name: string, on = ""): boolean { return this.#patched.has(on + name) || this.#patched.has(`${on}*`) || !on && this.#patchedItems && /^\d+$/.test(name); }
  /** Something is set on an object of the language. */
  #patch(of: Thing, names: string[] | undefined) {
    const on = of.builtin!.endsWith(".prototype") ? "" : `${of.builtin}:`;
    for (const name of names ?? ["*"]) if (!this.#isPatched(name, on)) {
      this.#patched.add(on + name);
      if (!on && /^(\d+|\*)$/.test(name)) this.#patchedItems = true;
      this.#wake(this.#patches);
    }
  }
  /** Something is set on whatever an object out of sight is. */
  #patchAny(names: string[] | undefined) {
    if (this.#read(this.#loose).isEmpty) return;
    for (const name of ["Object.prototype", "globalThis"]) this.#patch(this.#builtin(name), names);
  }

  #lose(of: Thing, name: string) { if (!of.lost.has(name)) { of.lost.add(name); this.#wake(of.form); } }

  /** What is in an array can be anywhere in it. */
  #mix(of: Thing) { if (!of.mixed) { of.mixed = true; this.#wake(of.form); } }

  /** An array can have places that nothing was put in, which a loop gives as `undefined`. */
  #skip(of: Thing) { if (!of.inside.has("holes")) { this.#inside(of, "holes"); this.#wake(of.form); } }

  #copy(into: Thing, id: string, value: Value, without: Set<string>, partly = false) {
    let from = into.inside.get(id);
    if (!from) {
      into.inside.set(id, from = new Cell());
      (into.copies ??= []).push({ from, without, partly });
      if (into.escaped) this.#showAll(from);
      this.#wake(into.form);
    }
    this.#give(from, value);
    if (value.any) this.#others(into);
    // Text has a property for each of its characters.
    else if (value.kinds & STRING || [...value.consts ?? []].some(each => typeof each === "string")) this.#give(this.#others(into), TEXT);
    for (const each of value.objects ?? []) {
      this.#read(each.form);
      for (const { get } of each.accessors?.values() ?? []) if (get) this.#call(this.#read(get), thing(each), { list: [] }, each.node);
    }
  }

  /** The program can define how an object becomes a primitive. */
  #convert(value: Value): void {
    if (value.objects) for (const each of value.objects) {
      if (each.escaped || each.symbol !== undefined || each.builtin) continue;
      for (const name of ["toString", "valueOf", "@toPrimitive"]) {
        const found = new Value();
        this.#get(each, name, found, thing(each));
        if (found.objects && [...found.objects].some(method => method.func)) this.#call(found, thing(each), { list: [TEXT] }, each.node);
      }
    }
  }

  // Functions

  #functionOf(node: Node): Thing {
    return this.#thing(node, "", made => { made.func = this.names.funcOf.get(node)!; made.base = "Function"; });
  }

  #isClass(of: Thing): boolean { return of.func!.kind === "constructor" || of.func!.kind === "derived"; }

  #prototypeOf(of: Thing): Cell {
    let cell = of.inside.get("prototype");
    if (!cell) {
      cell = this.#inside(of, "prototype");
      const made = this.#thing(of.node!, "prototype");
      made.sure.add("constructor");
      this.#give(this.#property(made, "constructor"), thing(of));
      this.#give(cell, thing(made));
    }
    return cell;
  }

  #ownerOf(func: Func): Func { let at = func; while (at.arrow && at.parent) at = at.parent; return at; }

  #self(func: Func): Value {
    const owner = this.#ownerOf(func);
    return owner.kind === "program" ? ANY : this.#read(this.#at(this.#selves, owner));
  }

  /** Bound functions that are being called, and what with. */
  readonly #bound = new Map<Thing, Arguments>();
  /** Calls whatever a value can be. */
  #call(callee: Value, self: Value, args: Arguments, node: Node | undefined, make = "call"): Value {
    const into = new Value();
    // What is out of sight has `globalThis` already.
    if (callee.any) { this.#escape(onlyThings(self, each => each.builtin !== "globalThis", false)); this.#escapeAll(args); into.take(ANY); }
    if (callee.objects) for (const each of callee.objects) {
      if (each.builtin) into.take(this.#callBuiltin(each.builtin, self, args, node, make));
      else if (each.func) {
        if (this.#isClass(each)) continue;
        const model = node && this.#modelOf(each.func);
        into.take(model ? model.call(this, each, args, node, make) : this.#invokeFunc(each, self, args));
      } else if (each.inside.has("setter")) {
        this.#call(this.#read(this.#inside(each, "setter")), UNDEFINED, { list: [ANY] }, node);
        this.#changeState(each, args, node);
        into.take(UNDEFINED);
      }
      else if (each.inside.has("bound")) {
        const target = this.#read(this.#inside(each, "bound")), before = this.#bound.get(each);
        // A function that is bound again and again is its own target.
        if (before === args) continue;
        if (before) { this.#escape(target); this.#escape(this.#read(this.#inside(each, "self"))); this.#escapeAll(args); into.take(ANY); continue; }
        this.#bound.set(each, args);
        into.take(this.#call(target, this.#read(this.#inside(each, "self")), args, node, make));
        this.#bound.delete(each);
      } else if (each.escaped) { this.#escape(self); this.#escapeAll(args); into.take(ANY); }
    }
    return into;
  }

  /** Gives a state what a call of its setter makes of it. */
  #changeState(setter: Thing, args: Arguments, node: Node | undefined) {
    const state = this.#inside(setter, "state"), reducer = setter.inside.get("reducer"), action = args.list[0] ?? args.rest ?? UNDEFINED;
    if (reducer) { this.#give(state, this.#call(this.#read(reducer), UNDEFINED, { list: [this.#read(state), action] }, node, "reduce")); return; }
    this.#give(state, onlyThings(action, isObject, false));
    const functions = onlyThings(action, isFunction, true);
    if (functions.objects?.size) this.#give(state, this.#call(functions, UNDEFINED, { list: [this.#read(state)] }, node, "update"));
  }

  /** What elements of each type were given, by the object that holds it. */
  readonly #types = new Map<Thing, Cell>();
  #meantFor(props: Value, fits: ((type: Thing) => boolean) | undefined): Value {
    return onlyThings(props, each => {
      const types = this.#types.get(each);
      if (!types || each.escaped) return true;
      this.#read(types);
      return types.any || (fits ? [...types.objects ?? []].some(fits) : !!types.kinds || [...types.consts ?? []].some(type => typeof type === "string"));
    }, false);
  }

  /** What a function of Ink's own is called in its module. */
  #nameOf(node: Node): string | undefined { return node.type === "FunctionDeclaration" && this.isOwn(node) ? node.id.name.replace(/\d+$/, "") : undefined; }

  #modelOf(func: Func): Model | undefined {
    let found = this.#models.get(func);
    if (found === undefined) this.#models.set(func, found = models[this.#nameOf(func.node) ?? ""] ?? null);
    return found ?? undefined;
  }
  readonly #models = new Map<Func, Model | null>();

  #callBuiltin(name: string, self: Value, args: Arguments, node: Node | undefined, make: string): Value {
    const handler = handlers[name];
    if (handler && node) {
      const first = numbers.get(name);
      if (first !== undefined) for (const each of [...args.list.slice(first, first + 2), args.rest]) if (each) this.#convert(each);
      const [, of, kind] = /^(\w+)([.:])/.exec(name) ?? [];
      // The methods of an array work on whatever has a length, and those of a class make what they are called on.
      const isOther = kind === "." ? (each: Thing) => !isList(each) : (each: Thing) => each.builtin !== of;
      if (!(of === "Array" || of === "Promise" && kind === ":") || !self.any && !self.kinds && ![...self.consts ?? []].some(each => each != null) && ![...self.objects ?? []].some(isOther)) {
        const value = handler.call(this, self, args, node, make);
        if (!value.isEmpty || passing.has(name) || self.isEmpty || args.list.some(each => each.isEmpty)) return value;
        this.#escape(self);
        this.#escapeAll(args);
        return ANY;
      }
      this.#escape(onlyThings(self, isOther, true));
      this.#escapeAll(args);
      handler.call(this, onlyThings(self, each => !isOther(each), true), args, node, make);
      return ANY;
    }
    if (name === "anything") {
      // What every object has changes nothing in data.
      const isData = (each: Thing) => each.base !== "Data";
      args = { list: args.list.map(each => onlyThings(each, isData, false)), rest: args.rest && onlyThings(args.rest, isData, false) };
    }
    this.#escape(self);
    this.#escapeAll(args);
    return ANY;
  }

  #escapeAll({ list, rest }: Arguments) { for (const each of list) this.#escape(each); if (rest) this.#escape(rest); }

  #invokeFunc(of: Thing, self: Value, args: Arguments, shown = false): Value {
    const func = of.func!, { params } = func.node;
    let cells = this.#parameters.get(func)!;
    if (!cells) this.#parameters.set(func, cells = params.map(() => new Cell()));
    if (args.list.length) {
      // A component is only given properties which were meant for it, and so is the host.
      const name = this.#nameOf(func.node), caller = this.#unit.func !== this.names.program && this.#nameOf(this.#unit.func!.node);
      if (caller === "renderComponent") args = { list: [this.#meantFor(args.list[0], each => each === of || !each.func), ...args.list.slice(1)], rest: args.rest };
      else if (name === "update" && caller === "workHost") args = { list: args.list.map((each, index) => index === 2 ? this.#meantFor(each, undefined) : each) };
    }
    params.forEach((parameter: Node, index: number) => {
      if (parameter.type === "RestElement") {
        const rest = this.#thing(parameter, "rest", made => { made.base = "Array"; }), others = this.#others(rest);
        for (const each of args.list.slice(index)) this.#give(others, each);
        if (args.rest) this.#give(others, args.rest);
        this.#give(cells[index], thing(rest));
      } else this.#give(cells[index], args.list[index] ?? (args.rest ? all(args.rest, UNDEFINED) : UNDEFINED));
    });
    if (func.special.has("arguments")) {
      const others = this.#others(this.#argumentsOf(func));
      for (const each of args.list) this.#give(others, each);
      if (args.rest) this.#give(others, args.rest);
    }
    if (func.kind === "derived" && func.node.body.body[0]?.expression?.forwards) {
      const passed = this.#passed(func);
      if (passed.list.length < args.list.length) { while (passed.list.length < args.list.length) passed.list.push(new Cell()); this.#wake(passed.rest); }
      args.list.forEach((each, index) => this.#give(passed.list[index], each));
      passed.list.slice(args.list.length).forEach(each => this.#give(each, all(args.rest ?? NOTHING, UNDEFINED)));
      if (args.rest) this.#give(passed.rest, args.rest);
    }
    if (!func.arrow) this.#give(this.#at(this.#selves, func), self);
    this.#start(func);
    const result = this.#at(this.#results, func);
    if (shown && !result.shown) { result.shown = true; this.#escape(result); }
    return shown ? ANY : this.#read(result);
  }

  readonly #passedOn = new Map<Func, { list: Cell[]; rest: Cell }>();
  /** What a class without a constructor was given for the one that it extends. */
  #passed(func: Func): { list: Cell[]; rest: Cell } {
    let found = this.#passedOn.get(func);
    if (!found) this.#passedOn.set(func, found = { list: [], rest: new Cell() });
    return found;
  }

  #argumentsOf(func: Func): Thing { return this.#thing(func.node, "arguments", made => { made.base = "Arguments"; }); }

  #start(func: Func) {
    if (this.#units.has(func)) return;
    const unit = { func, node: func.node, again: true };
    this.#units.set(func, unit);
    this.#queue.push(unit);
  }

  /** What `new` gives for a function or class of the program. */
  #construct(of: Thing, args: Arguments, shown = false): Value {
    const func = of.func!;
    if (func.arrow || func.kind === "method" || func.async || func.generator) return NOTHING;
    const made = this.#thing(of.node!, "instance", made => {
      made.prototype = this.#prototypeOf(of);
      const fields: Node[] = of.node!.fields ?? [];
      // Nothing sees the object before it has its fields, unless one of them does or a class that it extends.
      if (this.#isClass(of) && !of.node!.superClass && !fields.some(field => field.type === "PropertyDefinition" && field.value && seesSelf(field.value))) {
        for (const field of fields) if (!field.computed) made.sure.add(this.#keyOf(field.key));
      }
    });
    if (shown) this.#escapeThing(made);
    const returned = this.#initialise(of, thing(made), args, thing(of));
    const into = new Value();
    into.take(thing(made));
    if (returned.any) into.take(ANY);
    if (returned.objects) into.take(Object.assign(new Value(), { objects: returned.objects }));
    return into;
  }

  /** Runs a constructor on an object that exists. */
  #initialise(of: Thing, self: Value, args: Arguments, target: Value): Value {
    const { node } = of, func = of.func!;
    this.#give(this.#at(this.#newTargets, func), target);
    if (func.kind === "constructor") this.#fields(node, self);
    return this.#invokeFunc(of, self, args);
  }

  #fields(node: Node, self: Value) {
    const fields = node.fieldsNode && this.names.funcOf.get(node.fieldsNode);
    if (!fields) return;
    this.#give(this.#at(this.#selves, fields), self);
    this.#start(fields);
  }

  /** Runs the constructor of what a class extends. */
  #superCall(func: Func, args: Arguments): Value {
    const owner = this.#ownerOf(func), self = this.#self(func), type = this.#classOf.get(owner);
    if (!type) return ANY;
    const base = this.#read(this.#inside(type, "extends")), target = this.#read(this.#at(this.#newTargets, owner));
    if (base.any) { this.#escape(self); this.#escapeAll(args); }
    if (base.objects) for (const each of base.objects) {
      if (each.func && !each.escaped) {
        const returned = this.#initialise(each, self, args, target);
        // What it returns is then the object that is made.
        const instead = without(returned, () => true);
        instead.kinds = 0;
        if (!instead.isEmpty) this.#give(this.#at(this.#selves, owner), instead);
      } else if (each.builtin && errors.includes(each.builtin)) {
        this.#convert(args.list[0] ?? NOTHING);
        if (self.objects) for (const made of self.objects) for (const name of ["message", "stack"]) this.#setOn(made, name, TEXT, true);
        if (args.list[1] ?? args.rest) this.#set(self, "cause", ANY);
        this.#escapeAll({ list: args.list.slice(1), rest: args.rest });
      } else { this.#escape(self); this.#escapeAll(args); }
    }
    this.#fields(type.node, self);
    return self;
  }
  readonly #classOf = new Map<Func, Thing>();

  #class(node: Node): Value {
    const made = this.#thing(node, "class", made => {
      made.func = this.names.funcOf.get(node.constructorNode)!;
      made.base = "Function";
      this.#classOf.set(made.func, made);
    });
    this.#prototypeOf(made);
    const prototype = this.#thing(node, "prototype");
    // Inside, its name is one that nothing else can set.
    const inner = node.id && this.names.scopeOf.get(node)?.names.get(node.id.name);
    if (inner) this.#give(this.#cell(inner), thing(made));
    if (node.superClass) {
      const base = this.#expression(node.superClass);
      this.#give(this.#inside(made, "extends"), base);
      if (!made.prototype) made.prototype = new Cell();
      this.#give(made.prototype, base);
      if (!prototype.prototype) prototype.prototype = new Cell();
      this.#give(prototype.prototype, base.objects?.size ? this.#member(base, "prototype") : base);
      if (base.any) { this.#escapeThing(made); }
    }
    for (const element of node.body.body) {
      if (element.type === "StaticBlock") { this.#immediate(element.thunk, thing(made), made); continue; }
      const holder = element.static ? made : prototype;
      const key = element.computed ? this.#expression(element.key) : undefined;
      if (key) this.#convert(key);
      if (element.type === "MethodDefinition") {
        if (element.kind === "constructor") continue;
        const method = this.#functionOf(element.value);
        this.#homes.set(method.func!, holder);
        // An object of the class has its private methods itself.
        if (element.key.type === "PrivateIdentifier" && !element.static) continue;
        this.#define(holder, element, key, thing(method));
      } else if (element.static) {
        const value = element.value ? this.#immediate(element.thunk, thing(made), made) : UNDEFINED;
        this.#define(made, element, key, value);
      }
    }
    this.#homes.set(made.func!, prototype);
    return thing(made);
  }

  #immediate(thunk: Node, self: Value, home: Thing): Value {
    const func = this.names.funcOf.get(thunk)!;
    this.#homes.set(func, home);
    this.#give(this.#at(this.#selves, func), self);
    this.#start(func);
    return this.#read(this.#at(this.#results, func));
  }

  /** The name of a property that is not computed. */
  #keyOf(node: Node): string { return node.type === "PrivateIdentifier" ? `#${node.key}` : keyText(node); }

  /** Gives an object a property as a literal or class does. */
  #define(holder: Thing, element: Node, key: Value | undefined, value: Value) {
    const names = key ? this.#keys(key) : [this.#keyOf(element.key)];
    // The one name that a computed key seemed to be, until it could also be another.
    const only = this.#onlyKeys.get(element);
    if (only !== undefined && names?.length !== 1) this.#lose(holder, only);
    if (!names) {
      if (element.kind === "get" || element.kind === "set") { this.#escape(value); this.#escapeThing(holder); } else this.#give(this.#others(holder), value);
      if (key) this.#convert(key);
      return;
    }
    for (const name of names) {
      if (element.kind === "get" || element.kind === "set") {
        this.#access(holder, name, element.kind, value);
      } else {
        if (names.length === 1) { holder.sure.add(name); if (key) this.#onlyKeys.set(element, name); }
        this.#give(this.#property(holder, name), value);
      }
    }
  }

  #access(holder: Thing, name: string, which: "get" | "set", value: Value) {
    const accessors = holder.accessors ??= new Map(), accessor = accessors.get(name) ?? {};
    if (!accessor[which]) { accessors.set(name, accessor); accessor[which] = new Cell(); if (holder.escaped) accessor[which]!.shown = true; this.#wake(holder.form); }
    this.#give(accessor[which]!, value);
  }

  #body(func: Func) {
    const { node } = func;
    if (node.fields) { this.#initialiseFields(func, node.fields); return; }
    const cells = this.#parameters.get(func);
    const result = this.#at(this.#results, func);
    if (func.async && func.generator) {
      // Little is known of what goes on in one.
      this.#give(result, ANY);
      this.#at(this.#results, func).shown = true;
    } else if (func.generator) this.#give(result, thing(this.#thing(node, "generator", made => { made.base = "Generator"; })));
    else if (func.async) this.#give(result, thing(this.#promise(node, "async")));
    if (cells) node.params.forEach((parameter: Node, index: number) => this.#bind(parameter.type === "RestElement" ? parameter.argument : parameter, this.#read(cells[index]), true));
    if (func.special.has("arguments")) this.#give(this.#cell(func.special.get("arguments")!), thing(this.#argumentsOf(func)));
    if (node.body.type !== "BlockStatement") { this.#return(func, this.#expression(node.body)); return; }
    this.#hoist(node.body.body);
    if (this.#statements(node.body.body)) this.#return(func, UNDEFINED);
  }

  #return(func: Func, value: Value) {
    if (func.async && func.generator) { this.#escape(value); return; }
    if (func.generator) this.#give(this.#inside(this.#thing(func.node, "generator"), "returned"), value);
    else if (func.async) this.#give(this.#inside(this.#promise(func.node, "async"), "value"), this.#awaited(value));
    else this.#give(this.#at(this.#results, func), value);
  }

  #initialiseFields(func: Func, fields: Node[]) {
    const self = this.#self(func);
    for (const field of fields) {
      const isMethod = field.type === "MethodDefinition";
      const value = isMethod ? thing(this.#functionOf(field.value)) : field.value ? this.#expression(field.value) : UNDEFINED;
      const names = field.computed ? undefined : [this.#keyOf(field.key)];
      if (!self.objects) continue;
      for (const each of self.objects) {
        if (!names) { this.#give(this.#others(each), value); continue; }
        if (isMethod && field.kind !== "method") { this.#define(each, field, undefined, value); continue; }
        this.#give(this.#property(each, names[0]), value);
      }
    }
  }

  // Statements

  /** Functions have their values before the block they are in starts. */
  #hoist(body: Node[]) {
    for (const node of body) if (node?.type === "FunctionDeclaration") {
      const binding = this.names.bindingOf.get(node.id);
      if (binding) this.#give(this.#cell(binding), thing(this.#functionOf(node)));
    }
  }

  /** Follows statements until one that nothing gets past, and tells if there is none. */
  #statements(body: Node[]): boolean {
    for (const [index, node] of body.entries()) {
      if (!this.#statement(node)) return false;
      // What follows a statement that ends in one case is only for the other.
      if (node.type !== "IfStatement" || index === body.length - 1) continue;
      const test = this.#facts.get(node.test)!, rest = { start: node.end, end: body.at(-1)!.end };
      const ends = test.canBeTrue && !this.#completes.has(node.consequent) ? false : node.alternate && test.canBeFalse && !this.#completes.has(node.alternate) ? true : undefined;
      if (ends !== undefined) return this.#given(node.test, ends, rest, () => this.#statements(body.slice(index + 1)));
    }
    return true;
  }
  /** Statements that something got past. */
  readonly #completes = new Set<Node>();

  // What a test tells of a name

  readonly #known = new Map<Binding, ((value: Value) => Value)[]>();

  /** Follows code that only runs when a test goes one way. */
  #given<R>(test: Node, way: boolean, region: { start: number; end: number }, follow: () => R): R {
    const learnt: [Binding, (value: Value) => Value][] = [];
    this.#learn(test, way, (binding, narrow) => { if (this.#keepsIn(binding, region)) learnt.push([binding, narrow]); });
    for (const [binding, narrow] of learnt) this.#known.set(binding, [...this.#known.get(binding) ?? [], narrow]);
    const result = follow();
    for (const [binding] of learnt) this.#known.get(binding)!.pop();
    return result;
  }

  /** Whether nothing sets a name in a region, or in another function at any time. */
  #keepsIn(binding: Binding, { start, end }: { start: number; end: number }): boolean {
    if (binding.kind === "special" || binding.func !== this.#unit.func || binding.scope === this.names.program.scope && binding.writes) return false;
    return binding.uses.every(({ node, func, write, declares }) => !write || (declares || func === binding.func) && !(node.start >= start && node.end <= end));
  }

  #learn(test: Node, way: boolean, take: (binding: Binding, narrow: (value: Value) => Value) => void): void {
    const nameOf = (node: Node): Binding | undefined => node.type === "Identifier" ? this.names.bindingOf.get(node) : undefined;
    switch (test.type) {
      case "UnaryExpression": if (test.operator === "!") this.#learn(test.argument, !way, take); return;
      case "SequenceExpression": this.#learn(test.expressions.at(-1), way, take); return;
      case "LogicalExpression": if (test.operator === (way ? "&&" : "||")) { this.#learn(test.left, way, take); this.#learn(test.right, way, take); } return;
      case "Identifier": {
        const binding = nameOf(test);
        if (binding) take(binding, value => without(value, each => !each === way, !way));
        return;
      }
      case "CallExpression": {
        const { callee } = test, binding = test.arguments.length === 1 && test.arguments[0].type !== "SpreadElement" ? nameOf(test.arguments[0]) : undefined;
        if (!binding || callee.type !== "MemberExpression" || callee.computed || callee.object.type !== "Identifier" || callee.object.name !== "Array" || this.names.bindingOf.has(callee.object) || keyText(callee.property) !== "isArray") return;
        take(binding, value => onlyThings(value, each => each.escaped && !each.func || each.base === "Data" || isArray(each) === way, way));
        return;
      }
      case "MemberExpression": {
        // An object without the property, or one that it is never true for.
        const binding = nameOf(test.object);
        if (binding && !test.computed && !test.optional && test.property.type !== "PrivateIdentifier") take(binding, value => this.#withProperty(value, keyText(test.property), found => way ? found.canBeTrue : found.canBeFalse));
        else if (binding && way && test.optional) take(binding, value => without(value, each => each == null));
        return;
      }
      case "BinaryExpression": {
        if (!/^[!=]==?$/.test(test.operator)) return;
        const same = (test.operator[0] === "=") === way, strict = test.operator.length === 3;
        for (const [side, other] of [[test.left, test.right], [test.right, test.left]]) {
          const against = this.#facts.get(other);
          if (!against || against.isEmpty) continue;
          const binding = nameOf(side);
          if (binding) {
            const { only } = against;
            if (only && (strict || only.is == null)) {
              const isNullish = !strict;
              if (same) take(binding, value => value.any || value.kinds && !isNullish ? (isNullish ? constant(null, undefined) : only.is === 0 ? COUNT : constant(only.is)) : keep(value, each => isNullish ? each == null : each === only.is));
              else take(binding, value => without(value, each => isNullish ? each == null : each === only.is));
            } else if (strict && same) take(binding, value => value.any || value.kinds ? value : onlyThings(value, each => against.any || !!against.objects?.has(each) || !!each.builtin && [...against.objects ?? []].some(one => one.builtin), false));
            continue;
          }
          if (side.type === "UnaryExpression" && side.operator === "typeof" && against.only) {
            const named = nameOf(side.argument), type = against.only.is;
            if (named && typeof type === "string") take(named, value => this.#ofType(value, type, same));
            continue;
          }
          const inner = side.type === "MemberExpression" && !side.computed && side.property.type !== "PrivateIdentifier" ? nameOf(side.object) : undefined;
          if (inner && strict && !side.optional) take(inner, value => this.#withProperty(value, keyText(side.property), found => { const result = this.#compare(found, against, true); return same ? result.canBeTrue : result.canBeFalse; }));
        }
      }
    }
  }

  /** The objects for which a property can be as a test needs it. Anything without one cannot be there. */
  #withProperty(value: Value, name: string, fits: (found: Value) => boolean): Value {
    if (!value.objects) return without(value, each => each == null);
    const into = without(value, each => each == null, true);
    for (const each of value.objects) {
      const found = new Value();
      if (each.accessors || each.prototype) { (into.objects ??= new Set()).add(each); continue; }
      this.#get(each, name, found, thing(each));
      if (fits(found)) (into.objects ??= new Set()).add(each);
    }
    return into;
  }

  #ofType(value: Value, type: string, same: boolean): Value {
    if (value.any && same) {
      const primitive = type === "string" ? TEXT : type === "number" ? COUNT : type === "boolean" ? BOOLEAN : type === "undefined" ? UNDEFINED : type === "bigint" ? kind(BIGINT) : undefined;
      if (primitive) return primitive;
    }
    const into = new Value();
    into.any = value.any;
    const has = (name: string) => (name === type) === same;
    if (has("string")) into.kinds |= value.kinds & STRING;
    if (has("number")) into.kinds |= value.kinds & NUMBER;
    if (has("bigint")) into.kinds |= value.kinds & BIGINT;
    for (const each of value.consts ?? []) if (has(each === null ? "object" : typeof each)) (into.consts ??= new Set()).add(each);
    for (const each of value.objects ?? []) if (typeOf(each).some(has)) (into.objects ??= new Set()).add(each);
    return into;
  }

  #block(node: Node): boolean {
    if (node.type !== "BlockStatement") return this.#statement(node);
    this.#hoist(node.body);
    return this.#statements(node.body);
  }

  #statement(node: Node): boolean {
    if (!node) return true;
    const completes = this.#follow(node);
    if (completes) this.#completes.add(node);
    return completes;
  }

  #follow(node: Node): boolean {
    this.steps++;
    switch (node.type) {
      case "ExpressionStatement": this.#expression(node.expression); return true;
      case "BlockStatement": return this.#block(node);
      case "VariableDeclaration":
        for (const declarator of node.declarations) {
          if (declarator.init) {
            const value = this.#expression(declarator.init);
            if (node.kind.includes("using")) this.#escape(value);
            this.#bind(declarator.id, value, true);
          } else if (node.kind !== "var") this.#bind(declarator.id, UNDEFINED, true);
        }
        return true;
      case "FunctionDeclaration": case "EmptyStatement": case "DebuggerStatement": return true;
      case "ClassDeclaration": this.#give(this.#cell(this.names.bindingOf.get(node.id)!), this.#class(node)); return true;
      case "ReturnStatement": this.#return(this.#unit.func!, node.argument ? this.#expression(node.argument) : UNDEFINED); return false;
      case "ThrowStatement": this.#escape(this.#expression(node.argument)); return false;
      case "BreakStatement": case "ContinueStatement": return false;
      case "IfStatement": {
        const test = this.#expression(node.test);
        const consequent = test.canBeTrue && this.#given(node.test, true, node.consequent, () => this.#statement(node.consequent));
        const alternate = test.canBeFalse && (!node.alternate || this.#given(node.test, false, node.alternate, () => this.#statement(node.alternate)));
        return consequent || alternate;
      }
      case "ForStatement":
        if (node.init) { if (node.init.type === "VariableDeclaration") this.#statement(node.init); else this.#expression(node.init); }
        if (!node.test || this.#expression(node.test).canBeTrue) { if (node.test) this.#given(node.test, true, node.body, () => this.#statement(node.body)); else this.#statement(node.body); if (node.update) this.#expression(node.update); }
        return true;
      case "WhileStatement": if (this.#expression(node.test).canBeTrue) this.#given(node.test, true, node.body, () => this.#statement(node.body)); return true;
      case "DoWhileStatement": this.#statement(node.body); this.#expression(node.test); return true;
      case "ForInStatement": {
        const over = this.#expression(node.right);
        if (over.isEmpty) return true;
        this.#loopName(node.left, TEXT);
        this.#statement(node.body);
        return true;
      }
      case "ForOfStatement": {
        const over = this.#expression(node.right);
        if (node.await) this.#escape(over);
        const items = node.await ? ANY : this.#iterate(over);
        if (items.isEmpty) return true;
        this.#loopName(node.left, items);
        this.#statement(node.body);
        return true;
      }
      case "SwitchStatement": {
        const over = this.#expression(node.discriminant);
        this.#hoist(node.cases.flatMap((each: Node) => each.consequent));
        let runs = false;
        for (const each of node.cases) {
          if (!each.test) runs = true; else if (this.#compare(over, this.#expression(each.test), true).canBeTrue) runs = true;
          if (runs) runs = this.#statements(each.consequent);
        }
        return true;
      }
      case "TryStatement": {
        let ends = this.#statement(node.block);
        if (node.handler) {
          if (node.handler.param) this.#bind(node.handler.param, ANY, true);
          if (this.#statement(node.handler.body)) ends = true;
        }
        return node.finalizer && !this.#statement(node.finalizer) ? false : ends;
      }
      case "LabeledStatement": this.#statement(node.body); return true;
      case "ExportNamedDeclaration":
        if (node.declaration) this.#statement(node.declaration);
        for (const each of node.specifiers) this.#escape(this.#expression(each.local));
        return true;
      case "ExportDefaultDeclaration": this.#escape(/Declaration$/.test(node.declaration.type) ? (this.#statement(node.declaration), node.declaration.id ? this.#read(this.#cell(this.names.bindingOf.get(node.declaration.id)!)) : NOTHING) : this.#expression(node.declaration)); return true;
      default: throw new Error(`Cannot follow ${node.type}`);
    }
  }

  #loopName(left: Node, value: Value) {
    if (left.type === "VariableDeclaration") this.#bind(left.declarations[0].id, value, true); else this.#bind(left, value, false);
  }

  /** Gives names or properties a value. */
  #bind(pattern: Node, value: Value, declares: boolean) {
    switch (pattern?.type) {
      case undefined: return;
      case "Identifier": {
        const binding = this.names.bindingOf.get(pattern);
        if (binding) this.#give(this.#cell(binding), value);
        else { this.#patch(this.#builtin("globalThis"), [pattern.name]); this.#escape(value); }
        return;
      }
      case "MemberExpression": this.#assignTo(pattern, value); return;
      case "AssignmentPattern": {
        let given = value;
        if (value.any || value.consts?.has(undefined)) {
          given = value.any ? value : without(value, each => each === undefined);
          given = all(given, this.#expression(pattern.right));
        }
        this.#bind(pattern.left, given, declares);
        return;
      }
      case "ObjectPattern": {
        const names = new Set<string>();
        for (const each of pattern.properties) {
          if (each.type === "RestElement") {
            const rest = this.#thing(each, "rest");
            this.#copy(rest, "from", value, pattern.properties.some((other: Node) => other.computed) ? new Set() : names);
            this.#bind(each.argument, thing(rest), declares);
          } else if (each.computed) this.#bind(each.value, this.#memberBy(value, this.#expression(each.key)), declares);
          else {
            const name = keyText(each.key);
            names.add(name);
            const taken = this.#unexplained.has(each) ? ANY : this.#member(value, name);
            if (!value.isEmpty && !onlyNullish(value)) this.#facts.set(each, taken);
            this.#bind(each.value, taken, declares);
          }
        }
        return;
      }
      case "ArrayPattern": {
        const plain = !value.any && !value.kinds && !value.consts?.size && [...value.objects ?? []].every(each => isList(each) && !each.escaped) && !this.#read(this.#patches).any && !this.#isPatched("@iterator");
        const items = plain ? undefined : this.#iterate(value);
        pattern.elements.forEach((each: Node, index: number) => {
          if (!each) return;
          if (each.type === "RestElement") {
            const rest = this.#thing(each, "rest", made => { made.base = "Array"; });
            this.#give(this.#others(rest), items ?? this.#iterate(value));
            this.#bind(each.argument, thing(rest), declares);
          } else this.#bind(each, items ? all(items, UNDEFINED) : this.#member(value, String(index)), declares);
        });
        return;
      }
      case "RestElement": this.#bind(pattern.argument, value, declares); return;
      default: throw new Error(`Cannot follow a name in ${pattern.type}`);
    }
  }

  #assignTo(target: Node, value: Value) {
    if (target.object.type === "Super") { if (target.computed) this.#convert(this.#expression(target.property)); this.#escape(value); this.#escape(this.#self(this.#unit.func!)); return; }
    const object = this.#expression(target.object);
    if (target.computed) this.#setBy(object, this.#expression(target.property), value);
    else this.#set(object, this.#keyOf(target.property), value);
  }

  // Expressions

  #expression(node: Node): Value {
    this.steps++;
    let value = this.#evaluate(node);
    if (this.#unexplained.has(node)) {
      for (const key in node) for (const child of Array.isArray(node[key]) ? node[key] : [node[key]]) { const part = child?.type && this.#facts.get(child); if (part) this.#escape(part); }
      value = ANY;
    }
    this.#facts.set(node, value);
    return value;
  }

  #evaluate(node: Node): Value {
    switch (node.type) {
      case "Literal":
        if (node.regex) return thing(this.#thing(node, "", made => { made.base = "RegExp"; made.escaped = true; }));
        return node.bigint !== undefined && node.bigint !== null ? kind(BIGINT) : constant(node.value);
      case "Identifier": {
        const binding = this.names.bindingOf.get(node);
        if (!binding) return this.#global(node.name);
        let value: Value = this.#read(this.#cell(binding));
        for (const narrow of this.#known.get(binding) ?? []) value = narrow(value);
        return value;
      }
      case "ThisExpression": return this.#self(this.#unit.func!);
      case "FunctionExpression": case "ArrowFunctionExpression": {
        const made = this.#functionOf(node), { binding } = made.func!;
        if (binding?.kind === "name") this.#give(this.#cell(binding), thing(made));
        return thing(made);
      }
      case "ClassExpression": return this.#class(node);
      case "TemplateLiteral": {
        const parts = node.expressions.map((each: Node) => this.#expression(each));
        for (const each of parts) this.#convert(each);
        if (parts.some((each: Value) => each.isEmpty)) return NOTHING;
        let texts: string[] = [node.quasis[0].value.cooked];
        for (const [index, { any, kinds, consts, objects }] of parts.entries()) {
          if (any || kinds || objects?.size || texts.length * consts!.size > TEXTS) return TEXT;
          texts = texts.flatMap(before => [...consts!].map(each => before + each + node.quasis[index + 1].value.cooked));
        }
        return constant(...texts);
      }
      case "TaggedTemplateExpression": {
        const { callee, self } = this.#callee(node.tag);
        const args = { list: [ANY, ...node.quasi.expressions.map((each: Node) => this.#expression(each))] };
        return this.#call(callee, self, args, node);
      }
      case "SequenceExpression": { let last = NOTHING; for (const each of node.expressions) last = this.#expression(each); return last; }
      case "ArrayExpression": {
        const made = this.#thing(node, "", made => { made.base = "Array"; });
        let known = true;
        node.elements.forEach((each: Node, index: number) => {
          if (!each) { this.#skip(made); return; }
          if (each.type === "SpreadElement") { known = false; this.#give(this.#others(made), this.#iterate(this.#expression(each.argument))); return; }
          const value = this.#expression(each);
          if (!known) this.#give(this.#others(made), value);
          else { made.sure.add(String(index)); this.#give(this.#property(made, String(index)), value); }
        });
        return thing(made);
      }
      case "ObjectExpression": return this.#object(node);
      case "UnaryExpression": return this.#unary(node);
      case "UpdateExpression": {
        const before = this.#expression(node.argument);
        this.#convert(before);
        const value = kind(NUMBER | (before.any || before.kinds & BIGINT ? BIGINT : 0));
        this.#bind(node.argument, value, false);
        return value;
      }
      case "BinaryExpression": return this.#binary(node);
      case "LogicalExpression": return this.#logical(node.operator, this.#expression(node.left), () => node.operator === "??" ? this.#expression(node.right) : this.#given(node.left, node.operator === "&&", node.right, () => this.#expression(node.right)));
      case "ConditionalExpression": {
        const test = this.#expression(node.test), into = new Value();
        if (test.canBeTrue) into.take(this.#given(node.test, true, node.consequent, () => this.#expression(node.consequent)));
        if (test.canBeFalse) into.take(this.#given(node.test, false, node.alternate, () => this.#expression(node.alternate)));
        return into;
      }
      case "AssignmentExpression": return this.#assign(node);
      case "ChainExpression": {
        const before = this.#chainStops;
        this.#chainStops = false;
        const value = this.#expression(node.expression), stops = this.#chainStops;
        this.#chainStops = before;
        return stops ? all(value, UNDEFINED) : value;
      }
      case "MemberExpression": return this.#memberOf(node).value;
      case "CallExpression": {
        if (node.callee.type === "Super") return this.#superCall(this.#unit.func!, this.#argumentsFrom(node));
        const { callee, self, name } = this.#callee(node.callee);
        if (node.optional && callee.canBeNullish) this.#chainStops = true;
        // What nothing gets to does not work out its arguments either.
        if (callee.isEmpty || node.optional && !callee.any && !callee.kinds && !callee.objects?.size && [...callee.consts!].every(each => each == null)) return NOTHING;
        const args = this.#argumentsFrom(node);
        if (name === undefined || (self.objects?.size ?? 0) + (self.any ? 1 : 0) < 2) return this.#call(callee, self, args, node);
        // Each object has its own method called on it.
        const into = new Value(), rest = without(self, () => false, true);
        if (!rest.isEmpty) into.take(this.#call(this.#member(rest, name), rest, args, node));
        for (const each of self.objects!) { const own = thing(each); into.take(this.#call(this.#member(own, name), own, args, node)); }
        return into;
      }
      case "NewExpression": {
        const callee = this.#expression(node.callee), args = this.#argumentsFrom(node), into = new Value();
        if (callee.any) { this.#escapeAll(args); into.take(ANY); }
        if (callee.objects) for (const each of callee.objects) {
          if (each.builtin) into.take(this.#callBuiltin(`new ${each.builtin}`, UNDEFINED, args, node, "new"));
          else if (each.func) into.take(this.#construct(each, args));
          else { this.#escapeAll(args); this.#escapeThing(each); into.take(ANY); }
        }
        return into;
      }
      case "AwaitExpression": return this.#awaited(this.#expression(node.argument));
      case "YieldExpression": {
        const value = node.argument ? this.#expression(node.argument) : UNDEFINED, func = this.#unit.func!;
        if (func.async) { this.#escape(value); return ANY; }
        const generator = this.#thing(func.node, "generator", made => { made.base = "Generator"; });
        if (!node.delegate) { this.#give(this.#inside(generator, "items"), value); return all(this.#read(this.#inside(generator, "sent")), UNDEFINED); }
        this.#give(this.#inside(generator, "items"), this.#iterate(value));
        const into = new Value();
        for (const each of value.objects ?? []) if (each.base === "Generator") into.take(this.#read(this.#inside(each, "returned"))); else { if (each.base !== "Array" || each.prototype) this.#escapeThing(each); into.take(ANY); }
        if (value.any) into.take(ANY);
        return all(into, UNDEFINED);
      }
      case "MetaProperty": return node.meta.name === "new" ? all(this.#read(this.#at(this.#newTargets, this.#ownerOf(this.#unit.func!))), UNDEFINED) : ANY;
      case "ImportExpression": this.#escape(this.#expression(node.source)); return ANY;
      case "PrivateIdentifier": return NOTHING;
      default: throw new Error(`Cannot follow ${node.type}`);
    }
  }

  #global(name: string): Value {
    if (name === "undefined") return UNDEFINED;
    if (name === "NaN" || name === "Infinity") return constant(name === "NaN" ? NaN : Infinity);
    this.#read(this.#patches);
    if (this.#isPatched(name, "globalThis:")) return ANY;
    if (name.startsWith("__ink") && `:${name}` in handlers) return all(UNDEFINED, thing(this.#builtin(`:${name}`)));
    if (builtinRoots.has(name) || name === "globalThis") return thing(this.#builtin(name));
    return `:${name}` in handlers ? thing(this.#builtin(`:${name}`)) : ANY;
  }

  #object(node: Node): Value {
    const made = this.#thing(node);
    // A later property replaces what a spread gives.
    const later = new Map<Node, Set<string>>();
    const names = new Set<string>();
    for (const each of [...node.properties].reverse()) {
      if (each.type === "SpreadElement") later.set(each, new Set(names)); else if (!each.computed) names.add(keyText(each.key));
    }
    let spread = 0;
    for (const each of node.properties) {
      if (each.type === "SpreadElement") {
        const value = this.#expression(each.argument);
        const text = value.any || value.kinds & STRING || [...value.consts ?? []].some(one => typeof one === "string");
        this.#copy(made, `spread${spread++}`, value, later.get(each)!);
        if (text) this.#give(this.#others(made), value.any ? ANY : TEXT);
        continue;
      }
      const key = each.computed ? this.#expression(each.key) : undefined;
      if (each.kind !== "init" || each.method) this.#homes.set(this.names.funcOf.get(each.value)!, made);
      const value = this.#expression(each.value);
      if (!key && each.kind === "init" && keyText(each.key) === "__proto__" && !each.shorthand && !each.method) {
        if (!made.prototype) { made.prototype = new Cell(); if (made.escaped) made.prototype.shown = "through"; }
        this.#give(made.prototype, value);
        continue;
      }
      this.#define(made, each, key, value);
    }
    return thing(made);
  }

  #unary(node: Node): Value {
    if (node.operator === "delete") {
      if (node.argument.object?.type === "Super") { if (node.argument.computed) this.#convert(this.#expression(node.argument.property)); return NOTHING; }
      const target = node.argument.type === "ChainExpression" ? node.argument.expression : node.argument;
      if (target.type === "MemberExpression") {
        const object = this.#expression(target.object), names = target.computed ? this.#keys(this.#expression(target.property)) : [this.#keyOf(target.property)];
        if (object.any) this.#patchAny(names);
        if (object.objects) for (const each of object.objects) {
          if (each.builtin) { this.#patch(each, names); continue; }
          for (const name of names ?? ["*"]) this.#lose(each, name);
          if (names) for (const name of names) this.#give(this.#property(each, name), UNDEFINED); else this.#give(this.#others(each), UNDEFINED);
          if (isList(each)) this.#mix(each);
        }
      } else this.#expression(target);
      return BOOLEAN;
    }
    const value = this.#expression(node.argument);
    switch (node.operator) {
      case "void": return UNDEFINED;
      case "!": return truths(value.canBeFalse, value.canBeTrue);
      case "typeof": {
        const into = new Value();
        if (value.any) return TEXT;
        if (value.kinds & STRING) into.take(constant("string"));
        if (value.kinds & NUMBER) into.take(constant("number"));
        if (value.kinds & BIGINT) into.take(constant("bigint"));
        for (const each of value.consts ?? []) into.take(constant(each === null ? "object" : typeof each));
        for (const each of value.objects ?? []) into.take(constant(...typeOf(each)));
        return into;
      }
    }
    this.#convert(value);
    if (value.isEmpty) return NOTHING;
    const only = value.only;
    if (only && typeof only.is === "number") return constant(node.operator === "-" ? -only.is : node.operator === "~" ? ~only.is : only.is);
    return kind(NUMBER | (value.any || value.kinds & BIGINT ? BIGINT : 0));
  }

  #binary(node: Node): Value {
    const { operator } = node;
    if (node.left.type === "PrivateIdentifier") { this.#expression(node.right); return BOOLEAN; }
    const left = this.#expression(node.left), right = this.#expression(node.right);
    if (left.isEmpty || right.isEmpty) return NOTHING;
    switch (operator) {
      case "===": case "==": return this.#compare(left, right, operator === "===");
      case "!==": case "!=": { const same = this.#compare(left, right, operator === "!=="); return truths(same.canBeFalse, same.canBeTrue); }
      case "in": {
        const names = this.#keys(left);
        if (!names) { this.#convert(left); return BOOLEAN; }
        return this.#has(right, names);
      }
      case "instanceof": {
        let plain = !right.any && !right.kinds && !right.consts?.size && [...right.objects ?? []].every(isFunction);
        if (right.objects) for (const each of right.objects) {
          const method = new Value();
          if (!each.escaped && !each.builtin && each.symbol === undefined) this.#get(each, "@hasInstance", method, right);
          if (method.objects?.size) { plain = false; this.#call(method, right, { list: [left] }, node); }
        }
        return plain && !left.any && !left.objects?.size ? constant(false) : BOOLEAN;
      }
    }
    return this.#arithmetic(operator, left, right);
  }

  #arithmetic(operator: string, left: Value, right: Value): Value {
    this.#convert(left);
    this.#convert(right);
    if (left.isEmpty || right.isEmpty) return NOTHING;
    const isPlain = (value: Value) => !value.any && !value.kinds && !value.objects?.size;
    const isOrder = /^[<>]=?$/.test(operator);
    if (isPlain(left) && isPlain(right) && left.consts!.size * right.consts!.size <= TEXTS) {
      const into = new Value();
      for (const a of left.consts!) for (const b of right.consts!) into.take(constant(compute(operator, a, b)));
      return into;
    }
    if (isOrder) return BOOLEAN;
    const big = (value: Value) => value.any || !!(value.kinds & BIGINT) || !!value.objects?.size;
    if (operator !== "+") return kind(NUMBER | (big(left) && big(right) ? BIGINT : 0));
    const text = (value: Value) => value.any || !!(value.kinds & STRING) || !!value.objects?.size || [...value.consts ?? []].some(each => typeof each === "string");
    const number = (value: Value) => value.any || !!(value.kinds & NUMBER) || !!value.objects?.size || [...value.consts ?? []].some(each => typeof each !== "string");
    return kind((text(left) || text(right) ? STRING : 0) | (number(left) && number(right) ? NUMBER : 0) | (big(left) && big(right) ? BIGINT : 0));
  }

  #has(object: Value, names: string[]): Value {
    let yes = object.any, no = object.any;
    if (object.objects) for (const each of object.objects) for (const name of names) {
      if (each.escaped || each.builtin || each.symbol !== undefined || each.func) { yes = no = true; continue; }
      const found = new Value(), sure = this.#get(each, name, found, thing(each));
      if (sure) yes = true;
      else { no = true; if (found.any || found.kinds || found.objects?.size || [...found.consts ?? []].some(value => value !== undefined) || this.#mentions(each, name)) yes = true; }
    }
    return truths(yes, no);
  }

  /** Whether something set the property, even to `undefined`. */
  #mentions(of: Thing, name: string, seen = new Set<Thing>()): boolean {
    if (seen.has(of)) return false;
    seen.add(of);
    if (of.escaped || of.properties.get(name)?.isEmpty === false || of.accessors?.has(name) || of.others && !of.others.isEmpty) return true;
    for (const { from, without: hidden } of of.copies ?? []) if (!hidden.has(name) && (from.any || [...from.objects ?? []].some(each => this.#mentions(each, name, seen)))) return true;
    return !!of.prototype && [...of.prototype.objects ?? []].some(each => this.#mentions(each, name, seen));
  }

  #compare(left: Value, right: Value, strict: boolean): Value {
    if (left.isEmpty || right.isEmpty) return NOTHING;
    if (!strict) for (const [object, other] of [[left, right], [right, left]]) {
      if (object.objects?.size && (other.any || other.kinds || [...other.consts ?? []].some(each => each != null))) this.#convert(object);
    }
    const isOne = (value: Value) => !value.any && !value.kinds && (value.consts?.size ?? 0) + (value.objects?.size ?? 0) === 1;
    if (isOne(left) && isOne(right)) {
      if (left.consts?.size && right.consts?.size) {
        const [a] = left.consts, [b] = right.consts;
        // Whether `==` finds two constants equal does not depend on anything else.
        return constant(strict ? a === b : a == b);
      }
      if (left.objects?.size && right.objects?.size) {
        const [a] = left.objects, [b] = right.objects;
        if (a !== b) return a.builtin && b.builtin ? BOOLEAN : constant(false);
        return a.symbol !== undefined || a.builtin && a.builtin !== "anything" ? constant(true) : BOOLEAN;
      }
    }
    if (strict || onlyNullish(left) || onlyNullish(right)) {
      const nullish = (value: Value) => strict ? value : value.canBeNullish ? NULLISH : without(value, () => false);
      const a = nullish(left), b = nullish(right);
      let same = a.any || b.any || !!(a.kinds & b.kinds);
      if (!same && a.consts) for (const each of a.consts) if (b.consts?.has(each) || typeof each === "string" && b.kinds & STRING || typeof each === "number" && b.kinds & NUMBER) { same = true; break; }
      if (!same && b.consts) for (const each of b.consts) if (typeof each === "string" && a.kinds & STRING || typeof each === "number" && a.kinds & NUMBER) { same = true; break; }
      if (!same && a.objects && b.objects) for (const each of a.objects.size < b.objects.size ? a.objects : b.objects) if (a.objects.has(each) && b.objects.has(each)) { same = true; break; }
      // Some functions of the language have two names.
      const isBuiltin = (each: Thing) => !!each.builtin;
      if (!same && [...a.objects ?? []].some(isBuiltin) && [...b.objects ?? []].some(isBuiltin)) same = true;
      if (!strict && onlyNullish(left) && onlyNullish(right)) return constant(true);
      return truths(same, true);
    }
    return BOOLEAN;
  }

  #logical(operator: string, left: Value, right: () => Value): Value {
    const into = new Value();
    if (operator === "&&") {
      if (left.canBeFalse) into.take(without(left, each => !!each, true));
      if (left.canBeTrue) into.take(right());
    } else if (operator === "||") {
      if (left.canBeTrue) into.take(without(left, each => !each));
      if (left.canBeFalse) into.take(right());
    } else {
      into.take(without(left, each => each == null));
      if (left.canBeNullish) into.take(right());
    }
    return into;
  }

  #assign(node: Node): Value {
    const { left, right, operator } = node;
    if (operator === "=") {
      // Copying each property of one object to another, by its name.
      if (left.type === "MemberExpression" && left.computed && right.type === "MemberExpression" && right.computed && left.property.type === "Identifier" && right.property.type === "Identifier" && left.object.type !== "Super" && right.object.type !== "Super") {
        const binding = this.names.bindingOf.get(left.property);
        if (binding && !binding.writes && binding === this.names.bindingOf.get(right.property)) {
          const key = this.#expression(left.property);
          if (!this.#keys(key) && !key.any && !key.objects?.size) {
            const into = this.#expression(left.object), from = this.#expression(right.object);
            this.#expression(right.property);
            const isData = (each: Thing) => (each.base === "Object" || each.base === "Data") && !each.builtin && !each.prototype && !each.accessors && each.symbol === undefined;
            if (!into.any && !from.any && [...into.objects ?? [], ...from.objects ?? []].every(isData)) {
              for (const each of into.objects ?? []) this.#copy(each, `copy${node.start}`, from, new Set(), true);
              const value = this.#memberBy(from, key);
              this.#facts.set(right, value);
              return value;
            }
          }
        }
      }
      if (left.type === "MemberExpression" && left.object.type !== "Super") {
        // The object and key come first.
        const object = this.#expression(left.object), key = left.computed ? this.#expression(left.property) : undefined, value = this.#expression(right);
        if (key) this.#setBy(object, key, value); else this.#set(object, this.#keyOf(left.property), value);
        return value;
      }
      const value = this.#expression(right);
      this.#bind(left, value, false);
      return value;
    }
    const before = this.#expression(left);
    if (/^(&&|\|\||\?\?)=$/.test(operator)) {
      const value = this.#logical(operator.slice(0, -1), before, () => { const next = this.#expression(right); this.#bind(left, next, false); return next; });
      return value;
    }
    const next = this.#expression(right), into = this.#arithmetic(operator.slice(0, -1), before, next);
    // Counting gives a new number every time.
    const value = into.consts && [...into.consts].some(each => typeof each === "number") ? all(into, COUNT) : into;
    this.#bind(left, value, false);
    return value;
  }

  #memberOf(node: Node): { value: Value; object: Value } {
    if (node.object.type === "Super") {
      if (node.computed) this.#convert(this.#expression(node.property));
      const func = this.#ownerOf(this.#unit.func!), home = this.#homes.get(func), self = this.#self(func);
      if (!home || node.computed) { this.#escape(self); return { value: ANY, object: self }; }
      this.#read(home.form);
      const into = new Value();
      if (home.escaped) into.take(ANY);
      if (!home.prototype) this.#ofBase(home.base, keyText(node.property), into);
      else {
        this.#read(home.prototype);
        if (home.prototype.any) into.take(ANY);
        for (const each of home.prototype.objects ?? []) this.#get(each, keyText(node.property), into, self);
      }
      return { value: into, object: self };
    }
    const object = this.#expression(node.object);
    if (node.optional && object.canBeNullish) this.#chainStops = true;
    const value = node.computed ? this.#memberBy(object, this.#expression(node.property), this.isOwn(node)) : this.#member(object, this.#keyOf(node.property));
    return { value, object };
  }

  /** What a call calls, and what on. */
  #callee(node: Node): { callee: Value; self: Value; /** The method that is called, if that is known. */ name?: string } {
    if (node.type === "MemberExpression") {
      this.steps++;
      const { value, object } = this.#memberOf(node);
      this.#facts.set(node, value);
      return { callee: value, self: object, name: node.computed || node.object.type === "Super" ? undefined : this.#keyOf(node.property) };
    }
    if (node.type === "ChainExpression" && node.expression.type === "MemberExpression") {
      const before = this.#chainStops;
      this.#chainStops = false;
      const { value, object } = this.#memberOf(node.expression), stops = this.#chainStops;
      this.#chainStops = before;
      return { callee: stops ? all(value, UNDEFINED) : value, self: object };
    }
    return { callee: this.#expression(node), self: UNDEFINED };
  }

  #argumentsFrom(node: Node): Arguments {
    if (node.forwards) {
      const { list, rest } = this.#passed(this.#unit.func!);
      return { list: list.map(each => this.#read(each)), rest: this.#read(rest).isEmpty ? undefined : rest };
    }
    const list: Value[] = [];
    let rest: Value | undefined;
    for (const each of node.arguments) {
      if (each.type === "SpreadElement") (rest ??= new Value()).take(this.#iterate(this.#expression(each.argument)));
      else { const value = this.#expression(each); if (rest) rest.take(value); else list.push(value); }
    }
    return { list, rest };
  }

  // Loops, promises and what the language itself does

  #promise(node: Node, make: string): Thing { return this.#thing(node, make, made => { made.base = "Promise"; }); }

  /** What a promise is kept with. */
  #awaited(value: Value): Value {
    const into = new Value();
    if (value.any) into.take(ANY);
    into.kinds |= value.any ? 0 : value.kinds;
    if (value.consts) into.take(Object.assign(new Value(), { consts: value.consts }));
    this.#read(this.#patches);
    if (this.#isPatched("then")) { this.#escape(value); return ANY; }
    for (const each of value.objects ?? []) {
      if (each.base === "Promise" && !each.escaped) { into.take(this.#read(this.#inside(each, "value"))); continue; }
      this.#read(each.form);
      if (each.escaped) { into.take(ANY); continue; }
      const then = new Value();
      if (!each.builtin && each.symbol === undefined && !each.func) this.#get(each, "then", then, thing(each));
      if (then.any || [...then.objects ?? []].some(one => one.func || one.builtin)) { this.#escapeThing(each); into.take(ANY); } else into.take(thing(each));
    }
    return into;
  }

  /** What a loop over a value can be given. */
  #iterate(value: Value, skipsHoles = false): Value {
    const into = new Value();
    if (value.any) into.take(ANY);
    if (value.kinds & STRING || [...value.consts ?? []].some(each => typeof each === "string" && each)) into.take(TEXT);
    for (const each of value.objects ?? []) {
      if (each.escaped || each.builtin) { into.take(ANY); this.#escapeThing(each); continue; }
      if (each.symbol !== undefined) continue;
      this.#read(each.form);
      const own = new Value();
      if (each.prototype || this.#named(each).has("@iterator") || each.copies) {
        const found = new Value();
        this.#get(each, "@iterator", found, thing(each));
        if (found.objects?.size) own.take(Object.assign(new Value(), { objects: found.objects }));
      }
      if (own.objects) {
        const iterator = this.#call(own, thing(each), { list: [] }, each.node, "iterator");
        if (iterator.any) into.take(ANY);
        for (const one of iterator.objects ?? []) {
          if (one.inside.has("items") || one.base === "Generator") { into.take(this.#read(this.#inside(one, "items"))); continue; }
          const result = this.#call(this.#member(thing(one), "next"), thing(one), { list: [] }, each.node, "next");
          this.#member(result, "done");
          into.take(this.#member(result, "value"));
          const end = this.#member(thing(one), "return");
          if (end.objects?.size) this.#call(end, thing(one), { list: [] }, each.node, "return");
        }
        continue;
      }
      this.#read(this.#patches);
      if (this.#isPatched("@iterator")) { into.take(ANY); this.#escapeThing(each); continue; }
      if (this.#patchedItems) into.take(ANY);
      switch (each.base) {
        case "Array": case "Data": case "Arguments":
          for (const [name, cell] of this.#named(each)) if (/^\d+$/.test(name)) into.take(this.#read(cell));
          if (each.others) into.take(this.#read(each.others));
          if (each.inside.has("holes") && !skipsHoles) into.take(UNDEFINED);
          break;
        case "Set": into.take(this.#read(this.#inside(each, "keys"))); break;
        case "Map": into.take(thing(this.#pair(each.node, "entries", this.#read(this.#inside(each, "keys")), this.#read(this.#inside(each, "values"))))); break;
        case "Iterator": case "Generator": into.take(this.#read(this.#inside(each, "items"))); break;
        default: into.take(ANY); this.#escapeThing(each);
      }
    }
    return into;
  }

  #pair(node: Node, make: string, first: Value, second: Value): Thing {
    const pair = this.#thing(node, make, made => { made.base = "Array"; made.sure.add("0").add("1"); });
    this.#give(this.#property(pair, "0"), first);
    this.#give(this.#property(pair, "1"), second);
    return pair;
  }

  /** Data from outside: text, numbers, and objects and arrays of those. */
  #data(node: Node, make: string): Value {
    const made = this.#thing(node, make, made => {
      made.base = "Data";
      made.wild = true;
      made.others = new Cell();
      made.others.take(all(PLAIN, UNDEFINED, thing(made)));
    });
    return all(PLAIN, UNDEFINED, thing(made));
  }

  /** An array, which can have places that nothing was put in unless it is known to be `whole`. */
  #array(node: Node, make: string, items: Value, whole = false): Value {
    const made = this.#thing(node, make, made => { made.base = "Array"; });
    this.#give(this.#others(made), items);
    if (!whole) this.#skip(made);
    return thing(made);
  }

  #iterator(node: Node, make: string, items: Value): Value {
    const made = this.#thing(node, make, made => { made.base = "Iterator"; });
    this.#give(this.#inside(made, "items"), items);
    return thing(made);
  }

  static {
    /** Runs a hook itself on values which it only stores, compares and calls. */
    const run = (flow: Flow, of: Thing, args: Arguments): Value => flow.#invokeFunc(of, UNDEFINED, { list: args.list.map(each => each.only ? each : ANY), rest: args.rest && ANY });
    const state = (flow: Flow, of: Thing, args: Arguments, node: Node, make: string, initial: Value, reducer?: Value): Value => {
      const setter = flow.#member(run(flow, of, args), "1");
      const made = flow.#thing(node, `${make}:setter`, made => { made.base = "Function"; });
      flow.#give(flow.#inside(made, "setter"), setter);
      if (reducer) flow.#give(flow.#inside(made, "reducer"), reducer);
      const value = flow.#inside(made, "state");
      flow.#give(value, initial);
      return thing(flow.#pair(node, `${make}:state`, flow.#read(value), thing(made)));
    };
    models.useState = function (of, args, node, make) {
      const given = args.list[0] ?? UNDEFINED, functions = onlyThings(given, isFunction, true);
      const initial = onlyThings(given, isObject, false);
      if (functions.objects?.size) initial.take(this.#call(functions, UNDEFINED, { list: [] }, node, `${make}:initial`));
      return state(this, of, args, node, make, initial);
    };
    models.useReducer = function (of, args, node, make) {
      const init = args.list[2] ?? UNDEFINED, first = args.list[1] ?? UNDEFINED;
      const initial = new Value();
      if (init.canBeFalse) initial.take(first);
      if (init.canBeTrue) initial.take(this.#call(init, UNDEFINED, { list: [first] }, node, `${make}:initial`));
      return state(this, of, args, node, make, initial, args.list[0]);
    };
    models.useMemo = function (of, args, node, make) {
      run(this, of, args);
      return this.#call(args.list[0] ?? UNDEFINED, UNDEFINED, { list: [] }, node, `${make}:memo`);
    };
    models.useCallback = function (of, args) { run(this, of, args); return args.list[0] ?? UNDEFINED; };
    models.useRef = function (of, args, node, make) {
      run(this, of, args);
      const made = this.#thing(node, `${make}:ref`, made => { made.sure.add("current"); });
      this.#give(this.#property(made, "current"), args.list[0] ?? UNDEFINED);
      return thing(made);
    };

    models.jsx = function (of, args, node, make) {
      const result = this.#invokeFunc(of, UNDEFINED, args);
      if ([...args.list[0]?.objects ?? []].some(each => { const found = new Value(); if (each.func) this.#get(each, "defaultProps", found, NOTHING); return found.canBeTrue; })) return result;
      const [type = UNDEFINED, given = UNDEFINED] = args.list, props = new Value();
      if (given.any || args.rest) props.take(ANY);
      if (given.canBeNullish) props.take(thing(this.#thing(node, `${make}:none`)));
      for (const each of given.objects ?? []) {
        const key = new Value();
        if (!this.#get(each, "key", key, thing(each)) && key.only?.is === undefined) { props.take(thing(each)); continue; }
        if (key.canBeNullish) props.take(thing(each));
        const rest = this.#thing(node, `${make}:rest`);
        this.#copy(rest, make, thing(each), new Set(["key"]));
        props.take(thing(rest));
      }
      for (const each of props.objects ?? []) this.#give(this.#at(this.#types, each), type);
      const made = this.#thing(node, `${make}:element`, made => { made.sure.add("$$typeof").add("type").add("key").add("props"); });
      this.#give(this.#property(made, "$$typeof"), thing(this.#symbol("for:react.transitional.element")));
      this.#give(this.#property(made, "type"), type);
      this.#give(this.#property(made, "key"), args.list[2] || props.objects && [...props.objects].some(each => each.node === node) ? all(TEXT, constant(null)) : constant(null));
      this.#give(this.#property(made, "props"), props);
      return thing(made);
    };

    models.c = function (of, args, node, make) {
      const slots = this.#member(run(this, of, args), "0"), made = this.#thing(node, `${make}:slots`, made => { made.base = "Array"; });
      this.#give(this.#others(made), slots);
      return thing(made);
    };

    const argument = ({ list, rest }: Arguments, index: number): Value => list[index] ?? (rest ? all(rest, UNDEFINED) : UNDEFINED);
    handlers[":__inkSlots"] = (_, args) => argument(args, 0);
    const every = ({ list, rest }: Arguments): Value => all(...list, ...rest ? [rest] : []);
    const add = (names: string, handler: (this: Flow, self: Value, args: Arguments, node: Node, make: string) => Value) => { for (const name of names.split(" ")) handlers[name] = handler as Handler; };
    /** One that only gives a primitive. */
    const plain = (names: string, value: Value) => add(names, function (self, args) { this.#convert(self); this.#convert(every(args)); return value; });
    /** The objects of a class of the language, and whether there can be others. */
    const of = (self: Value, base: string): Thing[] => [...self.objects ?? []].filter(each => each.base === base && !each.escaped);
    const known = (flow: Flow, self: Value, base: string): boolean => {
      if (!self.any && !self.kinds && [...self.objects ?? []].every(each => each.base === base && !each.escaped)) return true;
      flow.#escape(self);
      return false;
    };

    plain("String.charAt String.slice String.substring String.substr String.trim String.trimStart String.trimEnd String.toLowerCase String.toUpperCase String.toLocaleLowerCase String.toLocaleUpperCase String.padStart String.padEnd String.repeat String.concat String.normalize String.toString String.valueOf Number.toString Number.toFixed Number.toPrecision Number.toExponential Boolean.toString :String :encodeURIComponent :decodeURIComponent :encodeURI :decodeURI String:fromCharCode String:fromCodePoint", TEXT);
    plain("String.charCodeAt String.indexOf String.lastIndexOf Number.valueOf :parseInt :parseFloat Number:parseInt Number:parseFloat", COUNT);
    add("String.localeCompare", function (self, args) { this.#convert(self); this.#escape(every(args)); return COUNT; });
    plain("String.at", all(TEXT, UNDEFINED));
    plain("String.codePointAt", all(COUNT, UNDEFINED));
    add("String.startsWith String.endsWith String.includes", function (self, args) { this.#convert(self); this.#escape(every(args)); return BOOLEAN; });
    add("Number.toLocaleString", function (self, args) { this.#convert(self); this.#escape(every(args)); return TEXT; });
    plain(":isNaN :isFinite Number:isNaN Number:isFinite Number:isInteger Number:isSafeInteger Object:isFrozen Object:isSealed Object:isExtensible Boolean.valueOf", BOOLEAN);
    plain(Object.getOwnPropertyNames(Math).filter(name => typeof (Math as never as Record<string, unknown>)[name] === "function" && !["sumPrecise", "f16round"].includes(name)).map(name => `Math:${name}`).join(" "), COUNT);
    add(":Number", function (_, args) { this.#convert(every(args)); return COUNT; });
    add(":Boolean", function (_, args) { const value = args.list[0] ?? (args.rest ? ANY : UNDEFINED); return truths(value.canBeTrue, value.canBeFalse); });
    add("String.split", function (self, args, node, make) {
      this.#convert(self); this.#escape(every(args));
      const text = self.only?.is, by = args.list.length === 1 ? args.list[0].only?.is : undefined;
      if (typeof text === "string" && typeof by === "string") return this.#array(node, make, constant(...text.split(by)), true);
      // What a group of a regular expression did not match is in it too.
      const first = argument(args, 0);
      return this.#array(node, make, first.any || first.objects?.size ? all(TEXT, UNDEFINED) : TEXT, true);
    });
    handlers.String = handlers[":String"];
    handlers.Number = handlers[":Number"];
    handlers.Boolean = handlers[":Boolean"];

    add("Object:is", function (_, args) { const a = argument(args, 0), b = argument(args, 1); return a.isEmpty || b.isEmpty ? NOTHING : a.only && b.only ? constant(Object.is(a.only.is, b.only.is)) : a.kinds || b.kinds ? BOOLEAN : this.#compare(a, b, true).canBeTrue ? BOOLEAN : constant(false); });
    add("Object:keys Object:getOwnPropertyNames", function (_, args, node, make) { return this.#array(node, make, args.list[0]?.isEmpty ? NOTHING : TEXT, true); });
    add("Object:values", function (_, args, node, make) { const into = new Value(), object = argument(args, 0); if (object.any) into.take(ANY); if (isText(object)) into.take(TEXT); for (const each of object.objects ?? []) this.#everything(each, into); return this.#array(node, make, into, true); });
    add("Object:entries", function (_, args, node, make) {
      const into = new Value(), object = argument(args, 0);
      if (object.isEmpty) return this.#array(node, make, NOTHING, true);
      if (object.any) into.take(ANY);
      if (isText(object)) into.take(TEXT);
      for (const each of object.objects ?? []) this.#everything(each, into);
      return this.#array(node, make, thing(this.#pair(node, `${make}:pair`, TEXT, into)), true);
    });
    add("Object:fromEntries", function (_, args, node, make) {
      const items = this.#iterate(argument(args, 0)), made = this.#thing(node, make);
      if (!items.isEmpty) { this.#convert(this.#member(items, "0")); this.#give(this.#others(made), this.#member(items, "1")); }
      return thing(made);
    });
    add("Object:assign", function (_, args, node) {
      const into = argument(args, 0), from = all(...args.list.slice(1), ...args.rest ? [args.rest] : []);
      const hard = into.any || into.kinds || [...into.consts ?? []].some(each => each != null) || args.rest || [...into.objects ?? []].some(each => each.builtin || each.symbol !== undefined || isList(each) || each.escaped || this.#hasSetters(each));
      if (hard) { this.#escape(into); this.#escape(from); for (const each of into.objects ?? []) if (each.builtin) this.#patch(each, undefined); if (into.any) this.#patchAny(undefined); return ANY; }
      for (const each of into.objects ?? []) args.list.slice(1).forEach((value, index) => {
        this.#copy(each, `assign${node.start}:${index}`, value, new Set());
        this.#read(each.form);
        if (value.any || value.kinds & STRING) this.#give(this.#others(each), ANY);
      });
      return into;
    });
    add("Object:freeze Object:seal Object:preventExtensions", (_, args) => argument(args, 0));
    add("Object:hasOwn", function (_, args) { const names = this.#keys(argument(args, 1)); this.#convert(argument(args, 1)); return names ? truths(this.#has(argument(args, 0), names).canBeTrue, true) : BOOLEAN; });
    add("Object.hasOwnProperty Object.propertyIsEnumerable", function (self, args) { this.#convert(argument(args, 0)); void self; return BOOLEAN; });
    add("Object:defineProperty", function (_, args) {
      const target = argument(args, 0), key = argument(args, 1), given = argument(args, 2), names = this.#keys(key);
      this.#convert(key);
      const simple = names && !given.any && !args.rest && [...given.objects ?? []].every(inSight)
        && this.#read(this.#patches) && !["value", "get", "set"].some(name => this.#isPatched(name));
      if (target.any || !simple) this.#escape(given);
      if (target.any) this.#patchAny(names);
      for (const each of target.objects ?? []) {
        if (each.builtin) { this.#patch(each, names); this.#escape(given); continue; }
        if (!simple || isList(each) || names.some(name => hasPower(each, name)) || each.func && names.some(name => name === "name" || name === "length")) { this.#escapeThing(each); this.#escape(given); continue; }
        // Without a value, a new property is `undefined`.
        if (![...given.objects ?? []].every(one => one.sure.has("value"))) for (const name of names) this.#give(this.#property(each, name), UNDEFINED);
        for (const name of names) for (const part of ["value", "get", "set"]) {
          if (![...given.objects ?? []].some(one => this.#mentions(one, part))) continue;
          const value = this.#member(given, part);
          if (part === "value") this.#give(this.#property(each, name), value); else this.#access(each, name, part as "get", value);
        }
      }
      return target;
    });
    for (const name of ["defineProperty", "setPrototypeOf"]) add(`Reflect:${name}`, function (_, args, node, make) { handlers[`Object:${name}`].call(this, UNDEFINED, args, node, make); return BOOLEAN; });
    add("Object:setPrototypeOf", function (_, args) {
      const target = argument(args, 0), next = argument(args, 1);
      if (target.any) { this.#escape(next); this.#patchAny(undefined); }
      for (const each of target.objects ?? []) {
        if (each.builtin) this.#patch(each, undefined);
        if (each.builtin || each.escaped || (each.func ? this.#isClass(each) : each.base !== "Object")) { this.#escape(next); this.#escapeThing(each); continue; }
        // It has had the one that it was made with until now.
        if (!each.prototype) { each.prototype = new Cell(); this.#give(each.prototype, thing(this.#builtin(each.func ? "Function.prototype" : "Object.prototype"))); this.#wake(each.form); }
        this.#give(each.prototype, next);
      }
      return target;
    });
    add("Object:create", function (_, args, node, make) {
      if (!args.list.length) { this.#escape(every(args)); return ANY; }
      const made = this.#thing(node, make, made => { made.prototype = new Cell(); });
      this.#give(made.prototype!, args.list[0]);
      if (args.list.length > 1 || args.rest) handlers["Object:defineProperties"].call(this, UNDEFINED, { list: [thing(made), argument(args, 1)], rest: args.rest }, node, make);
      return thing(made);
    });
    add("Object:defineProperties", function (_, args, node, make) {
      const target = argument(args, 0), given = argument(args, 1), all = [...given.objects ?? []];
      if (args.rest || given.any || given.kinds || !all.every(inSight)) { this.#escape(target); this.#escape(given); return target; }
      for (const each of all) {
        this.#read(each.form);
        for (const [name, cell] of this.#named(each)) handlers["Object:defineProperty"].call(this, UNDEFINED, { list: [target, constant(name), this.#read(cell)] }, node, `${make}:${name}`);
      }
      return target;
    });

    // One made in a function can be made many times.
    add(":Symbol", function (_, args, node, make) { this.#convert(every(args)); return this.#unit.func !== this.names.program ? ANY : thing(this.#thing(node, make, made => { made.symbol = `@${node.start}`; })); });
    handlers.Symbol = handlers[":Symbol"];
    add("Symbol:for", function (_, args) { const only = args.list[0]?.only; if (!only) { this.#convert(every(args)); return ANY; } return thing(this.#symbol(`for:${String(only.is)}`)); });

    add("Array:isArray", (_, args) => {
      const value = argument(args, 0);
      if (value.isEmpty) return NOTHING;
      const objects = [...value.objects ?? []], unsure = value.any || objects.some(each => each.escaped && !each.func);
      return truths(unsure || objects.some(each => isArray(each) || each.builtin === "Array.prototype"), unsure || !!value.kinds || !!value.consts?.size || objects.some(each => each.base !== "Array"));
    });
    add("Array:of", function (_, args, node, make) { return this.#array(node, make, every(args), true); });
    add("Array:from", function (_, args, node, make) {
      const from = argument(args, 0), mapper = argument(args, 1), items = new Value();
      const isPlain = (each: Thing) => each.base === "Object" && !each.prototype && !each.escaped && !each.builtin && each.symbol === undefined && !each.accessors && !each.copies && !each.others && !this.#named(each).has("@iterator");
      for (const each of from.objects ?? []) if (isPlain(each)) this.#everything(each, items);
      items.take(this.#iterate(onlyThings(from, each => !isPlain(each), false)));
      const mapped = this.#call(mapper, argument(args, 2), { list: [items, COUNT] }, node, `${make}:map`);
      return this.#array(node, make, mapper.canBeNullish ? all(items, mapped) : mapped, true);
    });
    add("Array new:Array", function (_, args, node, make) {
      return this.#array(node, make, args.list.length === 1 && !args.rest && !args.list[0].any && !args.list[0].objects?.size && ![...args.list[0].consts ?? []].some(each => typeof each !== "number") ? NOTHING : every(args));
    });
    handlers["new Array"] = handlers["new:Array"];
    const items = (flow: Flow, self: Value): Value => { const into = new Value(); if (self.any) into.take(ANY); for (const each of self.objects ?? []) if (isList(each)) flow.#everything(each, into, true); else into.take(ANY); return into; };
    const given = (flow: Flow, self: Value, skipsHoles = false): Value => { const into = new Value(); if (self.any) into.take(ANY); for (const each of self.objects ?? []) if (isList(each)) into.take(flow.#iterate(thing(each), skipsHoles)); else into.take(ANY); return into; };
    /** Whether none of the arrays that a value can be has places that nothing was put in. */
    const isWhole = (flow: Flow, value: Value): boolean => !value.any && [...value.objects ?? []].every(each => { flow.#read(each.form); return !isList(each) || !each.escaped && !each.inside.has("holes"); });
    // What the numbers that some methods are given can run.
    for (const [names, first] of [["at slice splice flat with copyWithin", 0], ["includes indexOf lastIndexOf fill", 1]] as const) for (const name of names.split(" ")) numbers.set(`Array.${name}`, first);
    const loop = (flow: Flow, self: Value, args: Arguments, node: Node, make: string, skipsHoles = false): Value => flow.#call(argument(args, 0), argument(args, 1), { list: [given(flow, self, skipsHoles), COUNT, self] }, node, `${make}:each`);
    add("Array.unshift", function (self, args, node, make) { for (const each of of(self, "Array")) this.#mix(each); return handlers["Array.push"].call(this, self, args, node, make); });
    add("Array.push", function (self, args) {
      for (const each of self.objects ?? []) if (isList(each)) this.#give(this.#others(each), every(args)); else this.#escape(every(args));
      if (self.any) this.#escape(every(args));
      return COUNT;
    });
    add("Array.pop Array.shift", function (self) { for (const each of of(self, "Array")) this.#mix(each); return items(this, self); });
    add("Array.at Array.find Array.findLast", function (self, args, node, make) { if (args.list[0]?.objects?.size || args.list[0]?.any) loop(this, self, args, node, make); return items(this, self); });
    add("Array.findIndex Array.findLastIndex", function (self, args, node, make) { loop(this, self, args, node, make); return COUNT; });
    add("Array.some Array.every", function (self, args, node, make) { loop(this, self, args, node, make, true); return BOOLEAN; });
    add("Array.forEach", function (self, args, node, make) { loop(this, self, args, node, make, true); return UNDEFINED; });
    add("Array.map", function (self, args, node, make) { return this.#array(node, make, loop(this, self, args, node, make, true), isWhole(this, self)); });
    add("Array.flatMap", function (self, args, node, make) { return this.#array(node, make, this.#flat(loop(this, self, args, node, make, true), true), true); });
    add("Array.flat", function (self, args, node, make) { if (args.list.length || args.rest) { this.#escape(self); return ANY; } return this.#array(node, make, this.#flat(given(this, self, true), true), true); });
    add("Array.filter", function (self, args, node, make) { loop(this, self, args, node, make, true); return this.#array(node, make, given(this, self, true), true); });
    add("Array.slice", function (self, _, node, make) { return this.#array(node, make, given(this, self, true), isWhole(this, self)); });
    add("Array.toReversed", function (self, _, node, make) { return this.#array(node, make, given(this, self), true); });
    add("Array.toSorted", function (self, args, node, make) { const each = given(this, self); this.#convert(each); if (args.list[0] ?? args.rest) this.#call(argument(args, 0), UNDEFINED, { list: [each, each] }, node, make); return this.#array(node, make, each, true); });
    add("Array.sort Array.reverse", function (self, args, node, make) {
      for (const each of of(self, "Array")) this.#mix(each);
      const each = given(this, self);
      if (args.list[0] ?? args.rest) this.#call(argument(args, 0), UNDEFINED, { list: [each, each] }, node, make); else this.#convert(each);
      return self;
    });
    add("Array.concat", function (self, args, node, make) {
      const parts = [self, ...args.list, ...args.rest ? [args.rest] : []];
      return this.#array(node, make, all(given(this, self, true), ...parts.slice(1).map(each => this.#flat(each, true))), parts.every(each => isWhole(this, each)));
    });
    add("Array.splice", function (self, args, node, make) {
      const added = all(...args.list.slice(2), ...args.rest ? [args.rest] : []);
      for (const each of self.objects ?? []) if (isList(each)) { this.#mix(each); this.#give(this.#others(each), added); } else this.#escape(added);
      if (self.any) this.#escape(added);
      return this.#array(node, make, items(this, self), true);
    });
    add("Array.fill", function (self, args) { for (const each of self.objects ?? []) if (isList(each)) { this.#mix(each); this.#give(this.#others(each), argument(args, 0)); } else this.#escape(every(args)); if (self.any) this.#escape(every(args)); return self; });
    add("Array.includes", function (self, args) { const a = argument(args, 0), b = items(this, self); return a.isEmpty ? NOTHING : [...a.consts ?? [], ...b.consts ?? []].some(each => each !== each) ? BOOLEAN : this.#compare(a, b, true).canBeTrue ? BOOLEAN : constant(false); });
    add("Array.indexOf Array.lastIndexOf", () => COUNT);
    add("Array.join Array.toString", function (self, args) { this.#convert(given(this, self)); this.#convert(every(args)); return TEXT; });
    add("Array.keys", function (_, __, node, make) { return this.#iterator(node, make, COUNT); });
    add("Array.values Array.@iterator", function (self, _, node, make) { return this.#iterator(node, make, items(this, self)); });
    add("Array.entries", function (self, _, node, make) { return this.#iterator(node, make, thing(this.#pair(node, `${make}:pair`, COUNT, items(this, self)))); });
    add("Array.reduce Array.reduceRight", function (self, args, node, make) {
      const sum = this.#inside(this.#thing(node, `${make}:sum`), "sum"), each = given(this, self);
      this.#give(sum, args.list.length > 1 || args.rest ? argument(args, 1) : each);
      this.#read(sum);
      this.#give(sum, this.#call(argument(args, 0), UNDEFINED, { list: [sum, each, COUNT, self] }, node, make));
      return sum;
    });

    for (const [name, base, value] of [["Map", "Map", true], ["Set", "Set", false], ["WeakMap", "WeakMap", true], ["WeakSet", "WeakSet", false]] as const) {
      add(`new:${name}`, function (_, args, node, make) {
        const made = this.#thing(node, make, made => { made.base = base; }), from = argument(args, 0);
        this.#inside(made, "keys");
        this.#inside(made, "values");
        const each = this.#iterate(without(from, one => one == null));
        if (!each.isEmpty) {
          this.#give(this.#inside(made, "keys"), value ? this.#member(each, "0") : each);
          if (value) this.#give(this.#inside(made, "values"), this.#member(each, "1"));
        }
        return thing(made);
      });
      handlers[`new ${name}`] = handlers[`new:${name}`];
      add(`${base}.get`, function (self, args) { const into = new Value(); void args; if (!known(this, self, base)) into.take(ANY); for (const each of of(self, base)) into.take(this.#read(this.#inside(each, "values"))); into.take(UNDEFINED); return into; });
      add(`${base}.set`, function (self, args) { if (!known(this, self, base)) this.#escape(every(args)); for (const each of of(self, base)) { this.#give(this.#inside(each, "keys"), argument(args, 0)); this.#give(this.#inside(each, "values"), argument(args, 1)); } return self; });
      add(`${base}.add`, function (self, args) { if (!known(this, self, base)) this.#escape(every(args)); for (const each of of(self, base)) this.#give(this.#inside(each, "keys"), argument(args, 0)); return self; });
      add(`${base}.has`, function (self, args) {
        const into = new Value();
        if (!known(this, self, base)) return BOOLEAN;
        for (const each of of(self, base)) { const keys = this.#read(this.#inside(each, "keys")), key = argument(args, 0); into.take(!key.isEmpty && (key.kinds || key.any || keys.any || [...key.consts ?? []].some(one => one !== one) || this.#compare(key, keys, true).canBeTrue) ? BOOLEAN : constant(false)); }
        return into;
      });
      add(`${base}.delete`, function (self) { known(this, self, base); return BOOLEAN; });
      if (base.startsWith("Weak")) continue;
      add(`${base}.clear`, function (self) { known(this, self, base); return UNDEFINED; });
      const read = (flow: Flow, self: Value, name: string): Value => { const into = new Value(); if (!known(flow, self, base)) into.take(ANY); for (const each of of(self, base)) into.take(flow.#read(flow.#inside(each, name))); return into; };
      add(`${base}.forEach`, function (self, args, node, make) { const keys = read(this, self, "keys"), values = value ? read(this, self, "values") : keys; this.#call(argument(args, 0), argument(args, 1), { list: [values, keys, self] }, node, make); return UNDEFINED; });
      add(`${base}.keys`, function (self, _, node, make) { return this.#iterator(node, make, read(this, self, "keys")); });
      add(`${base}.values${value ? "" : " Set.@iterator"}`, function (self, _, node, make) { return this.#iterator(node, make, read(this, self, value ? "values" : "keys")); });
      add(`${base}.entries${value ? " Map.@iterator" : ""}`, function (self, _, node, make) { return this.#iterator(node, make, thing(this.#pair(node, `${make}:pair`, read(this, self, "keys"), read(this, self, value ? "values" : "keys")))); });
    }

    add("Generator.next", function (self, args, node, make) {
      const made = this.#thing(node, `${make}:result`, made => { made.sure.add("value").add("done"); });
      this.#give(this.#property(made, "done"), BOOLEAN);
      if (!known(this, self, "Generator")) { this.#escape(every(args)); return ANY; }
      for (const each of of(self, "Generator")) {
        this.#give(this.#inside(each, "sent"), argument(args, 0));
        this.#give(this.#property(made, "value"), all(this.#read(this.#inside(each, "items")), this.#read(this.#inside(each, "returned")), UNDEFINED));
      }
      return thing(made);
    });
    add("Iterator.next", function (self, _, node, make) {
      const made = this.#thing(node, `${make}:result`, made => { made.sure.add("value").add("done"); });
      this.#give(this.#property(made, "done"), BOOLEAN);
      if (!known(this, self, "Iterator")) return ANY;
      for (const each of of(self, "Iterator")) this.#give(this.#property(made, "value"), all(this.#read(this.#inside(each, "items")), UNDEFINED));
      return thing(made);
    });

    add("new:Promise", function (_, args, node, make) {
      const made = this.#promise(node, make), settle = this.#thing(node, `${make}:settle`, one => { one.builtin = `settle${node.start}`; });
      handlers[settle.builtin!] = function (this: Flow, _self: Value, given: Arguments) { this.#give(this.#inside(made, "value"), this.#awaited(argument(given, 0))); return UNDEFINED; } as Handler;
      this.#call(argument(args, 0), UNDEFINED, { list: [thing(settle), thing(this.#builtin("reject"))] }, node, `${make}:start`);
      return thing(made);
    });
    handlers["new Promise"] = handlers["new:Promise"];
    add("reject", function (_, args) { this.#escape(every(args)); return UNDEFINED; });
    add("Promise:resolve", function (_, args, node, make) {
      const made = this.#promise(node, make), given = argument(args, 0);
      this.#give(this.#inside(made, "value"), this.#awaited(given));
      // A promise is given back as it is.
      return given.any ? ANY : all(thing(made), ...of(given, "Promise").map(thing));
    });
    add("Promise:reject", function (_, args, node, make) { this.#escape(every(args)); return thing(this.#promise(node, make)); });
    add("Promise:all", function (_, args, node, make) { const made = this.#promise(node, make); this.#give(this.#inside(made, "value"), this.#array(node, `${make}:all`, this.#awaited(this.#iterate(argument(args, 0))), true)); return thing(made); });
    add("Promise.then", function (self, args, node, make) {
      const made = this.#promise(node, make), value = new Value();
      if (!known(this, self, "Promise")) value.take(ANY);
      for (const each of of(self, "Promise")) value.take(this.#read(this.#inside(each, "value")));
      const kept = argument(args, 0), broken = argument(args, 1), settled = this.#inside(made, "value");
      // Only a function gets in between.
      if (kept.any || kept.kinds || kept.consts?.size || ![...kept.objects ?? []].every(isFunction)) this.#give(settled, value);
      this.#give(settled, this.#awaited(this.#call(kept, UNDEFINED, { list: [value] }, node, `${make}:then`)));
      this.#give(settled, this.#awaited(this.#call(broken, UNDEFINED, { list: [ANY] }, node, `${make}:catch`)));
      return thing(made);
    });
    add("Promise.catch", function (self, args, node, make) { return handlers["Promise.then"].call(this, self, { list: [UNDEFINED, argument(args, 0)] }, node, make); });
    add("Promise.finally", function (self, args, node, make) {
      if (!known(this, self, "Promise")) { this.#escape(self); this.#escape(every(args)); return ANY; }
      this.#call(argument(args, 0), UNDEFINED, { list: [] }, node, `${make}:finally`);
      return handlers["Promise.then"].call(this, self, { list: [] }, node, make);
    });

    for (const name of errors) {
      add(`new:${name}`, function (_, args, node, make) {
        this.#convert(argument(args, 0));
        const made = this.#thing(node, make, made => { made.base = name; made.sure.add("message").add("stack"); });
        this.#give(this.#property(made, "message"), TEXT);
        this.#give(this.#property(made, "stack"), all(TEXT, UNDEFINED));
        if (args.list[1] ?? args.rest) { this.#escape(every(args)); this.#give(this.#property(made, "cause"), ANY); }
        return thing(made);
      });
      handlers[`new ${name}`] = handlers[name] = handlers[`new:${name}`];
    }

    const runsCode = (flow: Flow, value: Value, seen = new Set<Thing>()): boolean => [...value.objects ?? []].some(each => {
      if (seen.has(each) || each.escaped || each.builtin || each.symbol !== undefined) return false;
      seen.add(each);
      flow.#read(each.form);
      return !!each.accessors || [...flow.#named(each).values(), ...each.others ? [each.others] : [], ...(each.copies ?? []).map(({ from }) => from)].some(cell => runsCode(flow, flow.#read(cell), seen));
    });
    add("JSON:stringify", function (_, args) { if (args.list.length > 1 && !args.list[1].only || args.rest || this.text.includes("toJSON") || runsCode(this, argument(args, 0))) this.#escape(every(args)); return all(TEXT, UNDEFINED); });
    add("JSON:parse", function (_, args, node, make) { this.#convert(argument(args, 0)); if (args.list.length > 1 || args.rest) { this.#escape(every(args)); return ANY; } return this.#data(node, make); });
    add("Function.call", function (self, args, node, make) { return this.#call(self, argument(args, 0), { list: args.list.slice(1), rest: args.rest }, node, make); });
    add("Function.apply", function (self, args, node, make) { return this.#call(self, argument(args, 0), { list: [], rest: this.#iterate(without(argument(args, 1), each => each == null)) }, node, make); });
    add("Function.bind", function (self, args, node, make) {
      if (args.list.length > 1 || args.rest || self.any) { this.#escape(self); this.#escape(every(args)); return ANY; }
      const made = this.#thing(node, make, made => { made.base = "Function"; });
      this.#give(this.#inside(made, "bound"), self);
      this.#give(this.#inside(made, "self"), argument(args, 0));
      return thing(made);
    });
    add(":queueMicrotask", function (_, args, node, make) { this.#call(argument(args, 0), UNDEFINED, { list: [] }, node, make); return UNDEFINED; });
    add(":setTimeout :setInterval", function (_, args, node, make) { this.#call(argument(args, 0), UNDEFINED, { list: args.list.slice(2), rest: args.rest }, node, make); return ANY; });
    add(":clearTimeout :clearInterval", () => UNDEFINED);
    // These only look at what they are given.
    add(":__inkCommit :__inkPost :__inkPostBytes", () => UNDEFINED);
    add(":__inkIsDenseArray :__inkIsPlainData :__inkSameArrayRange :__inkSameProps", () => BOOLEAN);
    add(":__inkIsProxy", (_, args) => { const value = argument(args, 0); return value.isEmpty ? NOTHING : value.any || [...value.objects ?? []].some(each => each.escaped) ? BOOLEAN : constant(false); });

    add("Reflect:ownKeys", function (_, args, node, make) { return this.#array(node, make, args.list[0]?.isEmpty ? NOTHING : ANY, true); });
    add("Reflect:get", function (_, args) { if (args.list.length !== 2 || args.rest) { this.#escape(every(args)); return ANY; } return this.#memberBy(args.list[0], args.list[1]); });
    add("Object:getPrototypeOf Reflect:getPrototypeOf", function (_, args) {
      const value = argument(args, 0), into = new Value();
      if (value.any || value.kinds || value.consts?.size) into.take(ANY);
      for (const each of value.objects ?? []) {
        this.#read(each.form);
        if (each.escaped || each.builtin || each.symbol !== undefined || each.func?.async || each.func?.generator) into.take(ANY);
        else if (each.prototype) into.take(this.#read(each.prototype));
        else if (builtinRoots.has(each.base)) into.take(thing(this.#builtin(`${each.base}.prototype`)));
        else into.take(ANY);
      }
      return into;
    });
    add("Object:getOwnPropertyDescriptor", function (_, args, node, make) {
      const value = argument(args, 0), key = argument(args, 1);
      if (value.isEmpty || key.isEmpty) return NOTHING;
      if (value.any || value.objects && [...value.objects].some(each => each.escaped || each.builtin || each.accessors || each.func || each.base === "Arguments")) { this.#escape(value); return ANY; }
      const made = this.#thing(node, make, made => { for (const name of ["value", "writable", "enumerable", "configurable"]) made.sure.add(name); });
      this.#give(this.#property(made, "value"), this.#memberBy(value, key));
      for (const name of ["writable", "enumerable", "configurable"]) this.#give(this.#property(made, name), BOOLEAN);
      return all(thing(made), UNDEFINED);
    });
  }

  /** What is in the arrays that a value can be, or the value itself. */
  #flat(value: Value, skipsHoles = false): Value {
    const into = new Value();
    if (value.any) into.take(ANY);
    into.take(Object.assign(new Value(), { kinds: value.any ? 0 : value.kinds, consts: value.any ? undefined : value.consts }));
    for (const each of value.objects ?? []) {
      this.#read(each.form);
      if (isList(each) && !each.escaped) { into.take(this.#iterate(thing(each), skipsHoles)); continue; }
      into.take(thing(each));
      if (this.text.includes("isConcatSpreadable")) this.#escapeThing(each);
      if (each.escaped) into.take(ANY);
    }
    return into;
  }
}

const isFunction = (of: Thing): boolean => typeOf(of).includes("function");
/** Whether a key is an index if it is anything. */
const isNumber = (key: Value): boolean => !key.any && !(key.kinds & ~NUMBER) && !key.objects?.size && ![...key.consts ?? []].some(each => typeof each !== "number");
/** Whether methods of the language ask an object for a property that it does not have itself. */
const hasPower = (of: Thing, name: string): boolean => name === "constructor" && (isList(of) || of.base === "Promise") || name === "then" && of.base === "Promise";
/** Whether an object has only the properties that are known of it. */
const inSight = (of: Thing): boolean => of.base === "Object" && !of.escaped && !of.builtin && !of.prototype && !of.copies && !of.others && !of.accessors;
const isText = (value: Value): boolean => !!(value.kinds & STRING) || [...value.consts ?? []].some(each => typeof each === "string");
const isObject = (of: Thing): boolean => typeOf(of).includes("object");
const isList = (of: Thing): boolean => of.base === "Array" || of.base === "Data" || of.base === "Arguments";
/** What `Array.isArray` says of an object, which it can say of data that is not one too. */
const isArray = (of: Thing): boolean => of.base === "Array" || of.base === "Data";

const NULLISH = constant(undefined);
const truths = (yes: boolean, no: boolean): Value => yes ? no ? BOOLEAN : TRUE : no ? FALSE : NOTHING;
const TRUE = constant(true), FALSE = constant(false);

const onlyNullish = (value: Value): boolean => !value.any && !value.kinds && !value.objects?.size && !!value.consts?.size && [...value.consts].every(each => each == null);

function typeOf(of: Thing): string[] {
  if (of.symbol !== undefined) return ["symbol"];
  if (of.builtin === "anything") return ["function", "object", "string", "number", "undefined"];
  if (of.builtin) return [/^(Math|JSON|Reflect|globalThis|(?!Function)\w+\.prototype)$/.test(of.builtin) ? "object" : "function"];
  return [of.func || of.inside.has("bound") || of.inside.has("setter") ? "function" : "object"];
}

/** The constants of a value that `pick` picks out, and nothing else. */
function keep(value: Value, pick: (each: Primitive) => boolean): Value {
  const into = new Value();
  for (const each of value.consts ?? []) if (pick(each)) (into.consts ??= new Set()).add(each);
  return into;
}

/** The objects of a value that `pick` picks out, and whether they are all it can be. */
function onlyThings(value: Value, pick: (each: Thing) => boolean, only: boolean): Value {
  const into = only ? new Value() : without(value, () => false, true);
  into.any = value.any;
  for (const each of value.objects ?? []) if (pick(each)) (into.objects ??= new Set()).add(each);
  return into;
}

/** The rest of a value, without the constants that `drop` picks out. */
function without(value: Value, drop: (each: Primitive) => boolean, objects = false): Value {
  const into = new Value();
  into.any = value.any;
  into.kinds = value.kinds;
  if (value.objects && !objects) into.objects = value.objects;
  for (const each of value.consts ?? []) if (!drop(each)) (into.consts ??= new Set()).add(each);
  return into;
}

function compute(operator: string, a: any, b: any): Primitive {
  switch (operator) {
    case "+": return a + b;
    case "-": return a - b;
    case "*": return a * b;
    case "/": return a / b;
    case "%": return a % b;
    case "**": return a ** b;
    case "|": return a | b;
    case "&": return a & b;
    case "^": return a ^ b;
    case "<<": return a << b;
    case ">>": return a >> b;
    case ">>>": return a >>> b;
    case "<": return a < b;
    case ">": return a > b;
    case "<=": return a <= b;
    case ">=": return a >= b;
    default: throw new Error(`Cannot work out ${operator}`);
  }
}

/** Whether working out a field looks at the object that is being made. */
function seesSelf(node: Node, called = false): boolean {
  if (!node || typeof node !== "object") return false;
  if (Array.isArray(node)) return node.some(each => seesSelf(each, called));
  if (node.type === "ThisExpression" || node.type === "Super") return true;
  if (node.type === "FunctionExpression" || node.type === "FunctionDeclaration" || node.type === "ClassExpression") return false;
  if (node.type === "ArrowFunctionExpression" && !called) return false;
  const calls = called || node.type === "CallExpression" || node.type === "NewExpression" || node.type === "TaggedTemplateExpression";
  for (const key in node) if (key !== "type" && typeof node[key] === "object" && seesSelf(node[key], calls)) return true;
  return false;
}
