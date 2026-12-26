// Leaves out of a program what its own calls show can never happen.
//
// A component or function whose every use is in sight is only ever given the properties and arguments
// written there. One that no caller passes is `undefined`, and one that every caller passes the same
// constant is that constant, so the conditions which ask about them have an answer now. What that leaves
// unused goes too, and the rest is looked at again until nothing changes.
//
// When that finds nothing more, `flow.ts` follows every value through the program. What it shows of an
// expression counts like what is written there, and a function that never runs loses its body.
//
// With the names that are read elsewhere, members of Ink's own classes that nothing reads go as well,
// and a class which nothing left could make has no instances.
//
// This takes for granted what React does: that nothing changes an element's `props`.

import { Flow } from "./flow.ts";
import { reads } from "./members.ts";
import { parse } from "./parse.ts";
import { keyText, resolve, type Binding, type Func, type Node, type Resolution } from "./scope.ts";

type Primitive = string | number | boolean | null | undefined;
/** A property of an object. `maybe` tells that some of the objects it stands for do not have it. */
interface Property { value: Value; maybe: boolean }
type Shape = Map<string, Property>;
/** What is known of a value: the primitive it always is, that it is an object, that and its only properties, or that it counts as false. */
type Value = { is: Primitive } | { shape?: Shape } | { falsy: true } | undefined;

/** A place in the text, and the module whose code it is. */
export interface Place { start: number; end: number; module: string }

/** An element that a module makes of a type which is not a component, with the properties it can be given. What is not known is absent. */
export interface Element extends Place { type?: string; props?: Set<string>; /** The values that a property can have, if they are known. */ values: (name: string) => Primitive[] | undefined }

/** A call of native code, or something else done with what makes those. What is not known is absent. */
export interface NativeCall extends Place { target?: string[]; operation?: string[]; /** The values that a property of its payload can have, if they are known. */ values: (name: string) => Primitive[] | undefined }

/** A use of what scans barcodes, with the formats that it asks for if they are known. */
export interface Scan extends Place { formats?: string[] }

export interface Specialised {
  text: string;
  elements: Element[];
  calls: NativeCall[];
  scans: Scan[];
  /** Where elements are made with properties whose names are not written in the program. */
  unnamed: Place[];
  /** The statements that are left. */
  statements: Place[];
}

export interface Sources {
  /** The paths that head the code of each module. */
  modules: Set<string>;
  /** Whether a module is Ink's own. Those make no element again out of another. */
  own: (module: string) => boolean;
  /** Values for properties of `globalThis` that depend on which elements are left. */
  answers?: (elements: Element[]) => Record<string, boolean>;
  /** The names read by what is not in the text. */
  outside?: Set<string>;
}

const functionTypes = new Set(["FunctionDeclaration", "FunctionExpression", "ArrowFunctionExpression"]);
const inherited = new Set(Object.getOwnPropertyNames(Object.prototype));
const absent: Value = { is: undefined };
const something: Value = {};
const falsy: Value = { falsy: true };
/** A longer text is better kept once. */
const TEXT_LIMIT = 40;
const ROUNDS = 20;
/** How often something is worked out again because a part of it was not known yet. Functions that all call each other would otherwise take for ever. */
const REPEATS = 100000;

const isKnown = (value: Value): value is { is: Primitive } => !!value && "is" in value;
const shapeOf = (value: Value): Shape | undefined => value && "shape" in value ? value.shape : undefined;
const truth = (value: Value) => isKnown(value) ? !!value.is : value ? value !== falsy : undefined;
const isAbsent = (value: Value) => isKnown(value) && value.is === undefined;
const isNullish = (value: Value) => isKnown(value) && value.is == null;

function either(a: Value, b: Value): Value {
  if (!a || !b) return undefined;
  if (isKnown(a) && isKnown(b) && Object.is(a.is, b.is)) return a;
  if (!truth(a) || !truth(b)) return truth(a) === truth(b) ? falsy : undefined;
  if (isKnown(a) || isKnown(b)) return undefined;
  const left = shapeOf(a), right = shapeOf(b);
  if (!left || !right) return something;
  const shape: Shape = new Map();
  for (const name of new Set([...left.keys(), ...right.keys()])) {
    const one = left.get(name), other = right.get(name);
    shape.set(name, one && other ? { value: either(one.value, other.value), maybe: one.maybe || other.maybe } : { value: (one ?? other)!.value, maybe: true });
  }
  return { shape };
}

function property(value: Value, name: string): Value {
  const shape = shapeOf(value), found = shape?.get(name);
  if (!shape) return undefined;
  const read = !found || found.maybe ? inherited.has(name) ? undefined : found ? either(found.value, absent) : absent : found.value;
  // Nothing follows what happens to the objects in an object.
  return shapeOf(read) ? something : read;
}

function spread(into: Shape, from: Shape) {
  for (const [name, { value, maybe }] of from) {
    const before = into.get(name);
    into.set(name, maybe && before ? { value: either(before.value, value), maybe: before.maybe } : { value, maybe });
  }
}

export function specialise(text: string, sources: Sources): Specialised {
  let answers: Record<string, boolean> = {};
  for (let round = 1; ; round++) {
    let pass = new Pass(text, sources, answers), next = pass.run();
    // Following every value takes longer, so it only looks at what the rest leaves.
    if (next === text) { pass = new Pass(text, sources, answers, true); next = pass.run(); }
    if (next === text || round === ROUNDS) {
      const elements = pass.elements(), known = answers;
      answers = sources.answers?.(elements) ?? {};
      if (round === ROUNDS || Object.keys(answers).every(name => name in known)) return { text, elements, calls: pass.calls(), scans: pass.scans(), unnamed: pass.unnamed(), statements: pass.statements() };
    }
    text = next;
  }
}

/** A call of a function, or an element made of it. */
interface Site { call: Node; element?: "jsx" | "createElement"; /** The call can be of another function too. */ shared: boolean }
interface Uses { /** Some use can call it with anything. */ open: boolean; sites: Site[] }
/** What a function does with an object it is given. */
interface Reads { names: Set<string>; /** It can see every property, not only those it names. */ all: boolean }

class Pass {
  readonly names: Resolution;
  readonly parents = new Map<Node, Node>();
  /** The names that are read, each with what it is a name of. */
  readonly reads = new Map<Node, Binding | undefined>();
  readonly heads: { start: number; path: string }[] = [];
  readonly body: Node[];
  readonly top: Set<Node>;
  readonly live = new Set<Node>();
  /** Members that nothing reads. */
  readonly #dropped = new Set<Node>();
  /** Own classes that only the statements left could give instances. */
  readonly #classes = new Set<Binding>();
  readonly #flow?: Flow;
  readonly #made = new Set<Binding>();
  readonly #asked = new Set<Node | Binding>();
  readonly #origins = new Map<Binding, () => Value>();
  readonly #declared = new Map<Node, Binding>();
  readonly #holders = new Map<Func, Binding[]>();
  readonly #uses = new Map<Func, Uses>();
  readonly #values = new Map<Node | Binding, Value>();
  readonly #unneeded = new Map<Func, Set<number>>();
  readonly #busy = new Set<unknown>();
  /** How often something was asked about while it was being worked out. */
  #cuts = 0;
  /** How many answers were not kept, because they could be better once that is worked out. */
  #repeats = 0;
  #added?: Set<string> | "any";
  #seen?: Set<string> | "any";

  constructor(readonly text: string, readonly sources: Sources, readonly answers: Record<string, boolean>, follow = false) {
    const tree = parse(text, "module");
    this.names = resolve(tree);
    this.body = tree.body;
    this.top = new Set(this.body);
    for (const match of text.matchAll(/^\/\/ (.+)$/gm)) if (sources.modules.has(match[1])) this.heads.push({ start: match.index, path: match[1] });
    const walk = (node: Node) => { for (const child of children(node)) if (!this.parents.has(child)) { this.parents.set(child, node); walk(child); } };
    walk(tree);
    for (const binding of this.names.bindings) {
      for (const { node, write, declares } of binding.uses) if (declares) this.#declared.set(node, binding); else if (!write) this.reads.set(node, binding);
      if (binding.known && !binding.writes) this.#holders.set(binding.known, [...this.#holders.get(binding.known) ?? [], binding]);
    }
    for (const uses of this.names.undeclared.values()) for (const { node, write } of uses) if (!write) this.reads.set(node, undefined);
    visit(tree, node => this.#originate(node));
    if (follow) {
      const flow = new Flow(text, this.names, this.body, node => this.sources.own(this.moduleAt(node.start)));
      if (flow.complete) this.#flow = flow;
    }
    this.#reach();
    this.#reached = true;
    // Until now every statement counted as one that is left, and every class as one that something makes.
    for (const answers of [this.#values, this.#uses, this.#unneeded]) answers.clear();
    this.#added = this.#seen = undefined;
  }
  #reached = false;

  /** What following every value shows of an expression. */
  #fact(node: Node): Value {
    const value = this.#flow?.valueOf(node);
    if (!value || value.isEmpty) return undefined;
    if (value.only) return value.only;
    if (!value.canBeTrue) return falsy;
    return !value.any && !value.kinds && !value.consts?.size ? something : undefined;
  }

  moduleAt(position: number): string {
    let low = 0, high = this.heads.length;
    while (low < high) {
      const middle = low + high >> 1;
      if (this.heads[middle].start <= position) low = middle + 1; else high = middle;
    }
    return this.heads[low - 1]?.path ?? "";
  }

  #placeOf(node: Node): Place { return { start: node.start, end: node.end, module: this.moduleAt(node.start) }; }

  statements(): Place[] {
    // For a module that is loaded on demand, Bun starts those it imports even when it leaves out all else of it.
    const starts = (node: Node): boolean => {
      switch (node?.type) {
        case "ExpressionStatement": return node.expression.type === "CallExpression" && !node.expression.arguments.length && !!this.#lazy(this.#initial(node.expression.callee));
        case "VariableDeclaration": return node.declarations.every(starts);
        case "VariableDeclarator": return !!this.#lazy(node.init)?.body.body?.every(starts);
        default: return false;
      }
    };
    return [...this.live].filter(node => !starts(node)).map(node => this.#placeOf(node));
  }

  /** The function that starts a module which is loaded on demand, in what makes its name. */
  #lazy(made?: Node): Node | undefined {
    return made?.type === "CallExpression" && made.callee.type === "Identifier" && made.callee.name === "__esm" && functionTypes.has(made.arguments[0]?.type) ? made.arguments[0] : undefined;
  }

  run(): string {
    let text = "", at = 0;
    for (const node of this.body) {
      text += this.text.slice(at, node.start) + (this.live.has(node) ? this.#render(node) : "");
      at = node.end;
    }
    return text + this.text.slice(at);
  }

  #within(node: Node, outer: Node): boolean {
    for (let at: Node | undefined = node; at; at = this.parents.get(at)) if (at === outer) return true;
    return false;
  }

  // Which statements can matter

  /** Whether working an expression out does nothing else, and cannot fail. */
  #isPure(node: Node): boolean {
    if (!node) return true;
    switch (node.type) {
      case "Literal": case "FunctionExpression": case "ArrowFunctionExpression": return true;
      case "Identifier": {
        const binding = this.reads.get(node);
        return binding ? !binding.checked : node.name === "undefined";
      }
      case "ChainExpression": return this.#isPure(node.expression);
      case "UnaryExpression": return node.operator !== "delete" && this.#isPure(node.argument) && (!/^[-+~]$/.test(node.operator) || isKnown(this.evaluate(node.argument)));
      case "ConditionalExpression": {
        const test = truth(this.evaluate(node.test));
        return this.#isPure(node.test) && (test === false || this.#isPure(node.consequent)) && (test === true || this.#isPure(node.alternate));
      }
      case "LogicalExpression": return this.#isPure(node.left) && (this.#takesLeft(node) === true || this.#isPure(node.right));
      case "BinaryExpression": return this.#isPure(node.left) && this.#isPure(node.right) && (/^[!=]==$/.test(node.operator) || isKnown(this.evaluate(node)));
      case "TemplateLiteral": return node.expressions.length === 0;
      case "SequenceExpression": return node.expressions.every((each: Node) => this.#isPure(each));
      case "ArrayExpression": return node.elements.every((each: Node) => each?.type !== "SpreadElement" && this.#isPure(each));
      case "ObjectExpression": return node.properties.every((each: Node) => each.type === "SpreadElement" ? !!this.#spread(each.argument) && this.#isPure(each.argument) : !each.computed && this.#isPure(each.value));
      case "ClassExpression": case "ClassDeclaration": return (!node.superClass || this.reads.get(node.superClass)?.kind === "class") && node.body.body.every((each: Node) => (!each.computed || this.#isSymbol(each.key)) && each.type !== "StaticBlock" && (!each.static || each.type === "MethodDefinition" || this.#isPure(each.value)));
      case "MemberExpression": {
        if (this.#answered(node) !== undefined) return true;
        const object = this.evaluate(node.object);
        // The rest of a chain does not run.
        if (isNullish(object)) return this.#endsEarly(node) && this.#isPure(node.object);
        // Ink's own modules read a property only for its value.
        if (this.sources.own(this.moduleAt(node.start))) return this.#isPure(node.object) && (!node.computed || this.#isPure(node.property));
        return !node.computed && !!shapeOf(object) && this.#isPure(node.object);
      }
      case "NewExpression": return this.#isMarkedPure(node) && node.arguments.every((each: Node) => each.type !== "SpreadElement" && this.#isPure(each));
      case "CallExpression": {
        if (isNullish(this.evaluate(node.callee))) return this.#endsEarly(node) && this.#isPure(node.callee);
        if (!node.arguments.every((each: Node) => each.type !== "SpreadElement" && this.#isPure(each))) return false;
        if (this.#isMarkedPure(node) || this.#isGlobalSymbol(node.callee) && node.arguments.every((each: Node) => each.type === "Literal")) return true;
        const func = this.#plain(node.callee);
        if (!func || func.async || func.generator || this.#busy.has(node) || !func.node.params.every((each: Node) => each.type === "Identifier")) return false;
        const { body } = func.node, only = body.type !== "BlockStatement" ? { argument: body } : body.body.length === 1 && body.body[0].type === "ReturnStatement" ? body.body[0] : undefined;
        if (!only?.argument) return !!only || body.body.length === 0;
        this.#busy.add(node);
        const pure = this.#isPure(only.argument);
        this.#busy.delete(node);
        return pure;
      }
      default: return false;
    }
  }

  #isMarkedPure(node: Node): boolean { return /\/\* ?[@#]__PURE__ ?\*\/ *$/.test(this.text.slice(Math.max(0, node.start - 24), node.start)); }

  #isGlobalSymbol(node: Node): boolean { return node?.type === "Identifier" && node.name === "Symbol" && !this.reads.get(node); }

  #isSymbol(node: Node): boolean {
    const made = this.#initial(node);
    return node.type === "MemberExpression" ? this.#isGlobalSymbol(node.object) : made?.type === "CallExpression" && this.#isGlobalSymbol(made.callee);
  }

  /** The class that a statement only sets something on, and the member it defines. */
  #setsOn(node: Node): { binding: Binding; name?: string } | undefined {
    const member = (of: Node) => of?.type === "MemberExpression" && !of.computed && keyText(of.property) === "prototype";
    const classOf = (of: Node) => {
      const name = member(of) ? of.object : of, binding = name?.type === "Identifier" ? this.reads.get(name) : undefined;
      return binding && this.#classes.has(binding) ? binding : undefined;
    };
    if (node.type === "AssignmentExpression") {
      const { left, right } = node, binding = node.operator === "=" && left.type === "MemberExpression" && member(left.object) ? classOf(left.object) : undefined;
      return binding && this.#isPure(right) && (!left.computed || this.#isSymbol(left.property)) ? { binding } : undefined;
    }
    if (node.type !== "CallExpression") return undefined;
    const { callee, arguments: [target, key, ...rest] } = node, binding = classOf(target);
    if (!binding) return undefined;
    const object = callee.type === "MemberExpression" && callee.object.name === "Object" && !this.reads.get(callee.object) && keyText(callee.property);
    if (object === "defineProperty") return { binding, name: typeof key?.value === "string" ? key.value : undefined };
    if (object === "setPrototypeOf") return { binding };
    // A function that does nothing but define a property on what it is given.
    const body = this.#plain(callee)?.node.body.body, only = body?.length === 1 ? body[0].expression : undefined, given = only?.arguments?.[0];
    const first = this.#plain(callee)?.node.params[0];
    return only?.callee?.type === "MemberExpression" && only.callee.object.name === "Object" && keyText(only.callee.property) === "defineProperty"
      && (member(given) ? given.object : given)?.name === first?.name && [key, ...rest].every(each => !each || this.#isPure(each)) ? { binding } : undefined;
  }

  /** Finds the statements that do something, and what those use in turn. */
  #reach() {
    const owned = new Map<Binding, Node[]>(), waiting: [Node, Binding?][] = [];
    // The class that a statement belongs to, and the member a statement defines.
    const selves = new Map<Node, Binding>(), defines = new Map<Node, string>();
    const { outside } = this.sources, read = new Set(outside), later = new Map<string, (() => void)[]>();
    const when = (name: string, run: () => void) => { if (read.has(name)) run(); else later.set(name, [...later.get(name) ?? [], run]); };
    const note = (name: string) => {
      if (read.has(name)) return;
      read.add(name);
      for (const run of later.get(name) ?? []) run();
    };
    const add = (node: Node) => { if (!this.live.has(node)) { this.live.add(node); waiting.push([node, selves.get(node)]); } };
    const take = (node: Node) => { const name = defines.get(node); if (name === undefined) add(node); else when(name, () => add(node)); };
    const own = (name: string, node: Node) => {
      const binding = this.names.program.scope.names.get(name)!;
      owned.set(binding, [...owned.get(binding) ?? [], node]);
    };
    const fresh = new Set<Binding | undefined>();
    for (const node of this.body) {
      if (node.type === "ClassDeclaration" && outside) selves.set(node, this.names.program.scope.names.get(node.id.name)!);
      if (node.type === "FunctionDeclaration" || node.type === "ClassDeclaration" && this.#isPure(node)) {
        own(node.id.name, node);
        const binding = this.names.program.scope.names.get(node.id.name)!;
        if (!hasSetter(node)) fresh.add(binding);
        if (outside && node.type === "ClassDeclaration" && !binding.writes && this.sources.own(this.moduleAt(node.start))) this.#classes.add(binding);
      } else if (node.type === "VariableDeclaration") for (const declarator of node.declarations) {
        if (declarator.id.type !== "Identifier" || !this.#isPure(declarator.init) || isUsing(node)) { take(declarator); continue; }
        own(declarator.id.name, declarator);
        if (/^(Object|Array|Class|Function|ArrowFunction)Expression$/.test(declarator.init?.type) && !hasSetter(declarator.init)) fresh.add(this.#declared.get(declarator.id));
      } else if (node.type !== "ExpressionStatement") { if (node.type !== "EmptyStatement") take(node); }
      else {
        const set = this.#setsOn(node.expression);
        if (set) {
          selves.set(node, set.binding);
          if (set.name !== undefined) defines.set(node, set.name);
          own(set.binding.name, node);
        } else if (!this.#isPure(node.expression)) {
          // What is set on an object matters as much as the object does.
          const { type, operator, left, right } = node.expression, target = left?.type === "MemberExpression" && !left.computed && this.reads.get(left.object);
          if (type === "AssignmentExpression" && operator === "=" && target && fresh.has(target) && !target.writes && this.#isPure(right)) own(target.name, node);
          else take(node);
        }
      }
    }
    for (let next = waiting.pop(); next; next = waiting.pop()) {
      const [start, self] = next;
      const walk = (node: Node) => {
        if (outside) reads(node, this.parents, this.sources.own(this.moduleAt(node.start)), note);
        if (node.type === "Identifier" && !this.#declared.has(node)) {
          const binding = this.names.bindingOf.get(node), parent = this.parents.get(node);
          // The name of a member or a key is not a use.
          if (!binding) return;
          if (binding !== self && !(parent.operator === "instanceof" && parent.right === node)) this.#made.add(binding);
          for (const owner of owned.get(binding) ?? []) take(owner);
        } else if (node.type === "ClassBody" && outside && this.sources.own(this.moduleAt(node.start))) {
          for (const member of node.body) {
            if (member.type !== "MethodDefinition" || member.computed || member.kind === "constructor") { walk(member); continue; }
            this.#dropped.add(member);
            when(member.key.type === "PrivateIdentifier" ? `#${member.key.name}` : keyText(member.key), () => { this.#dropped.delete(member); waiting.push([member, self]); });
          }
          return;
        }
        for (const child of children(node)) walk(child);
      };
      walk(start);
    }
    for (const node of this.body) if (node.type === "VariableDeclaration" && node.declarations.some((each: Node) => this.live.has(each))) this.live.add(node);
  }

  #isNeverMade(node: Node): boolean {
    const binding = node.type === "Identifier" ? this.reads.get(node) : undefined;
    return this.#reached && !!binding && this.#classes.has(binding) && !this.#made.has(binding);
  }

  #isLive(node: Node): boolean {
    if (!this.#reached) return true;
    for (let at = node, parent; ; at = parent) {
      parent = this.parents.get(at);
      if (!parent) return true;
      if (at.type === "VariableDeclarator" && this.top.has(parent) || this.top.has(at)) return this.live.has(at);
    }
  }

  // What names hold

  /** Notes where the names that a node declares get their values. */
  #originate(node: Node) {
    const declare = (pattern: Node, value: () => Value) => {
      if (pattern.type === "Identifier") {
        const binding = this.#declared.get(pattern);
        if (binding) this.#origins.set(binding, this.#origins.has(binding) ? () => undefined : value);
      } else if (pattern.type === "AssignmentPattern") declare(pattern.left, () => {
        const given = value();
        // It can be missing when all that is known is that it counts as false.
        return isAbsent(given) ? this.evaluate(pattern.right) : given === falsy ? undefined : given;
      });
      else if (pattern.type === "ObjectPattern") {
        const taken = new Set<string>();
        for (const each of pattern.properties) {
          if (each.type === "RestElement") declare(each.argument, () => {
            const shape = pattern.properties.some((other: Node) => other.computed) ? undefined : shapeOf(value());
            return shape ? { shape: new Map([...shape].filter(([name]) => !taken.has(name))) } : something;
          });
          else if (each.computed) declare(each.value, () => undefined);
          else {
            const name = keyText(each.key);
            taken.add(name);
            declare(each.value, () => property(value(), name));
          }
        }
      }
    };
    if (node.type === "VariableDeclarator" && node.init) declare(node.id, () => this.evaluate(node.init));
    if (!functionTypes.has(node.type)) return;
    const func = this.names.funcOf.get(node)!;
    node.params.forEach((parameter: Node, index: number) => { if (parameter.type !== "RestElement") declare(parameter, () => this.#argument(func, index)); });
  }

  #valueOf(binding: Binding): Value {
    if (this.#values.has(binding)) return this.#values.get(binding);
    // It can be read before it has its value.
    if (binding.checked || binding.kind === "var" && !binding.certain) return undefined;
    if (binding.writes) return this.#once(binding, () => this.#alwaysWritten(binding));
    if (binding.known || binding.kind === "class") return something;
    const origin = this.#origins.get(binding);
    if (!origin) return undefined;
    return this.#once(binding, () => {
      const value = origin();
      return shapeOf(value) && !this.#isOnlyRead(binding) ? something : value;
    });
  }

  /** The constant that everything which sets a name gives it. */
  #alwaysWritten(binding: Binding): Value {
    // The others keep the value that they start with, or have more than one.
    if (binding.kind !== "let" && binding.kind !== "var") return undefined;
    let value: Value;
    for (const { node, declares, write } of binding.uses) {
      if (!declares && !write) continue;
      const parent = this.parents.get(node);
      let given: Node;
      if (declares && parent.type === "VariableDeclarator" && parent.id === node && this.parents.get(parent).type === "VariableDeclaration" && !/^For(In|Of)Statement$/.test(this.parents.get(this.parents.get(parent)).type)) given = parent.init;
      else if (write && parent.type === "AssignmentExpression" && parent.operator === "=" && parent.left === node) given = parent.right;
      else return undefined;
      const next = given ? this.evaluate(given) : absent;
      if (!isKnown(next) || value && !Object.is((value as { is: Primitive }).is, next.is)) return undefined;
      value = next;
    }
    return value;
  }

  #once(key: Node | Binding, work: () => Value): Value {
    if (this.#busy.has(key)) { this.#cuts++; return undefined; }
    const cuts = this.#cuts;
    this.#busy.add(key);
    const value = work();
    this.#busy.delete(key);
    if (cuts === this.#cuts || !this.#busy.size || this.#repeats > REPEATS) this.#values.set(key, value); else this.#repeats++;
    return value;
  }

  /** Whether nothing can change an object through this name for it. */
  #isOnlyRead(binding: Binding): boolean {
    return this.#isProps(binding) || binding.uses.every(({ node, declares }) => {
      if (declares) return true;
      const parent = this.parents.get(node);
      if (parent.type === "SpreadElement") return this.parents.get(parent).type === "ObjectExpression";
      if (parent.type === "VariableDeclarator") return parent.id.type === "ObjectPattern";
      if (parent.type !== "MemberExpression" || parent.object !== node || parent.computed || this.#isTarget(parent)) return false;
      const user = this.parents.get(parent);
      return !(user.type === "CallExpression" && user.callee === parent) && user.type !== "TaggedTemplateExpression";
    });
  }

  /** Whether a name is for the properties of elements. */
  #isProps(binding: Binding): boolean {
    if (binding.kind !== "param" || !binding.uses.some(use => use.declares && this.parents.get(use.node) === binding.func.node)) return false;
    const { open, sites } = this.#usesOf(binding.func);
    return !open && sites.every(site => site.element);
  }

  #isTarget(node: Node): boolean {
    const parent = this.parents.get(node);
    switch (parent.type) {
      case "AssignmentExpression": case "AssignmentPattern": case "ForInStatement": case "ForOfStatement": return parent.left === node;
      case "UpdateExpression": case "ArrayPattern": case "RestElement": return true;
      case "UnaryExpression": return parent.operator === "delete";
      case "ChainExpression": return this.#isTarget(parent);
      case "Property": return parent.value === node && this.parents.get(parent).type === "ObjectPattern";
      default: return false;
    }
  }

  // Where functions are used

  /** What a name that never changes was declared with. */
  #initial(node: Node): Node | undefined {
    const binding = node?.type === "Identifier" ? this.reads.get(node) : undefined;
    if (!binding || binding.writes) return undefined;
    const declared = binding.uses.filter(use => use.declares).map(use => this.parents.get(use.node));
    return declared.length === 1 && declared[0].type === "VariableDeclarator" && declared[0].id.type === "Identifier" ? declared[0].init : undefined;
  }

  /** The function that an expression always is. */
  #plain(node: Node): Func | undefined {
    for (let depth = 0; node && depth < 8; depth++) {
      if (functionTypes.has(node.type)) return this.names.funcOf.get(node);
      const known = node.type === "Identifier" && this.reads.get(node)?.known;
      if (known) return known;
      node = this.#initial(node);
    }
  }

  /** The component that an element's type shows, which can be one that `memo` made. */
  #component(node: Node): Func | undefined {
    for (let depth = 0; node && depth < 8; depth++) {
      const plain = this.#plain(node);
      if (plain) return plain;
      if (node.type === "Identifier") node = this.#initial(node);
      else if (node.type === "CallExpression" && node.arguments.length === 1 && this.#maker(node.callee) === "memo") node = node.arguments[0];
      else return undefined;
    }
  }

  /** Which of the functions that make elements and components a name is for. */
  #maker(node: Node): "jsx" | "createElement" | "cloneElement" | "memo" | undefined {
    const func = node.type === "Identifier" ? this.#plain(node) : undefined;
    return func && this.#makerOf(func);
  }

  #makerOf(func: Func): "jsx" | "createElement" | "cloneElement" | "memo" | undefined {
    if (func.node.type !== "FunctionDeclaration") return undefined;
    const name = /^(jsx|createElement|cloneElement|memo)\d*$/.exec(func.node.id.name)?.[1], module = name && this.moduleAt(func.node.start);
    return module && this.sources.own(module) && /\/fiber\/(element|memo)\.ts$/.test(module) ? name as "jsx" : undefined;
  }

  #usesOf(func: Func): Uses {
    const found = this.#uses.get(func);
    if (found) return found;
    // What makes elements keeps its parameters, because the pass knows those by their places.
    const uses: Uses = { open: func.special.has("arguments") || /^(jsx|createElement|cloneElement)$/.test(this.#makerOf(func) ?? ""), sites: [] };
    this.#uses.set(func, uses);
    const names = new Set(this.#holders.get(func));
    if (func.node.type !== "FunctionDeclaration") this.#use(func.node, uses, names);
    else if (!names.size) uses.open = true;
    for (const name of names) for (const { node, declares, write } of name.uses) {
      if (declares || uses.open) continue;
      if (write || name.writes) uses.open = true;
      else if (this.#isLive(node)) this.#use(node, uses, names);
    }
    return uses;
  }

  /** Follows one use of a function, or of another name for it. */
  #use(node: Node, uses: Uses, names: Set<Binding>) {
    let parent = this.parents.get(node), shared = false;
    while (parent.type === "ConditionalExpression" && parent.test !== node || parent.type === "LogicalExpression" && parent.right === node) {
      shared = true;
      node = parent;
      parent = this.parents.get(node);
    }
    switch (parent.type) {
      case "CallExpression": {
        if (parent.callee === node) { uses.sites.push({ call: parent, shared }); return; }
        const maker = parent.arguments[0] === node ? this.#maker(parent.callee) : undefined;
        if (maker === "jsx" || maker === "createElement") { uses.sites.push({ call: parent, element: maker, shared }); return; }
        if (maker === "memo") { this.#use(parent, uses, names); return; }
        break;
      }
      case "VariableDeclarator": {
        const name = parent.init === node && !shared ? this.#declared.get(parent.id) : undefined;
        if (name && !name.writes) { names.add(name); return; }
        break;
      }
      case "UnaryExpression": if (parent.operator === "typeof") return; break;
      case "BinaryExpression": if (/^[!=]==?$/.test(parent.operator)) return; break;
      case "MemberExpression": if (parent.object === node && !parent.computed && keyText(parent.property) === "displayName" && this.#isTarget(parent)) return; break;
      case "ExpressionStatement": return;
    }
    uses.open = true;
  }

  /** What every use of a function gives one of its parameters. */
  #argument(func: Func, index: number): Value {
    const { open, sites } = this.#usesOf(func);
    if (open || !sites.length) return undefined;
    let value: Value;
    for (const [at, site] of sites.entries()) {
      const { arguments: given } = site.call;
      const next = site.element ? index === 0 ? this.#propsOf(site) : absent
        : given.slice(0, index + 1).some((each: Node) => each.type === "SpreadElement") ? undefined : given[index] ? this.evaluate(given[index]) : absent;
      value = at ? either(value, next) : next;
      if (!value) return undefined;
    }
    return value;
  }

  /** The properties that a component is given for an element. */
  #propsOf({ call, element }: Site): Value {
    const [type, config, ...inside] = call.arguments, added = this.#addedProps();
    if (type.type === "SpreadElement" || config?.type === "SpreadElement" || added === "any") return something;
    const given = config ? this.evaluate(config) : absent, shape = isNullish(given) ? new Map() : shapeOf(given);
    if (!shape) return something;
    const props: Shape = new Map(shape);
    props.delete("key");
    if (element === "createElement" && inside.length) {
      props.set("children", { value: inside.some((each: Node) => each.type === "SpreadElement") ? undefined : inside.length > 1 ? something : this.evaluate(inside[0]), maybe: false });
    }
    for (const name of added) props.set(name, { value: undefined, maybe: true });
    return { shape: props };
  }

  /** The properties that an element can get when it is made again out of another. */
  #addedProps(): Set<string> | "any" {
    if (this.#added) return this.#added;
    // An answer is needed for the questions that this asks itself.
    this.#added = "any";
    const names = new Set<string>();
    let any = false;
    const add = (call: Node) => {
      const config = call.arguments[1], given = config ? this.evaluate(config) : absent, shape = shapeOf(given);
      if (config?.type === "SpreadElement" || !shape && !isNullish(given)) any = true;
      for (const name of shape?.keys() ?? []) names.add(name);
      if (call.arguments.length > 2) names.add("children");
    };
    for (const statement of this.body) if (this.live.has(statement) && !this.sources.own(this.moduleAt(statement.start))) visit(statement, node => {
      if (node.type === "ObjectExpression") {
        const names = node.properties.map((each: Node) => each.type === "SpreadElement" ? "..." : each.computed ? undefined : keyText(each.key));
        if (names.includes("...") && names.includes("props")) any = true;
      } else if (node.type === "Identifier" && this.reads.has(node) && this.#maker(node) === "cloneElement") {
        const parent = this.parents.get(node);
        if (parent.type === "CallExpression" && parent.callee === node) add(parent); else any = true;
      } else if (node.type === "CallExpression" && /^(jsx|createElement)$/.test(this.#maker(node.callee) ?? "") && !this.#isNamedType(node.arguments[0])) add(node);
    });
    names.delete("key");
    this.#values.clear();
    return this.#added = any ? "any" : names;
  }

  /** Whether the type of an element cannot be one read off another element. */
  #isNamedType(node: Node, depth = 0): boolean {
    if (!node || depth > 8) return false;
    switch (node.type) {
      case "Literal": case "ArrowFunctionExpression": case "FunctionExpression": case "ClassExpression": return true;
      case "MemberExpression": return !node.computed && keyText(node.property) !== "type";
      case "ChainExpression": return this.#isNamedType(node.expression, depth);
      case "ConditionalExpression": return this.#isNamedType(node.consequent, depth + 1) && this.#isNamedType(node.alternate, depth + 1);
      case "LogicalExpression": return this.#isNamedType(node.left, depth + 1) && this.#isNamedType(node.right, depth + 1);
      case "CallExpression": return this.#maker(node.callee) === "memo";
      case "Identifier": {
        const binding = this.reads.get(node);
        if (!binding || binding.known || binding.kind === "class") return true;
        const declared = binding.uses.find(use => use.declares), parent = declared && this.parents.get(declared.node);
        if (parent?.type === "VariableDeclarator") return parent.init?.type === "CallExpression" && binding.scope === this.names.program.scope || this.#isNamedType(parent.init, depth + 1);
        const from = parent?.type === "AssignmentPattern" ? this.parents.get(parent) : parent;
        return from?.type === "Property" ? !from.computed && keyText(from.key) !== "type" : functionTypes.has(from?.type);
      }
      default: return false;
    }
  }

  /** The properties that something other than a component reads off its elements. */
  #seenProps(): Set<string> | "any" {
    if (this.#seen) return this.#seen;
    const names = new Set<string>();
    let any = false;
    for (const statement of this.body) if (this.live.has(statement)) {
      const module = this.moduleAt(statement.start), own = this.sources.own(module);
      if (!own || !module.includes("/fiber/")) visit(statement, node => {
        if (node.type === "Property" && !node.computed && keyText(node.key) === "props" && this.parents.get(node).type === "ObjectPattern" && !own) any = true;
        if (node.type !== "MemberExpression" || node.computed || keyText(node.property) !== "props") return;
        const parent = this.parents.get(node);
        if (parent.type === "MemberExpression" && parent.object === node && !parent.computed) names.add(keyText(parent.property));
        else if (parent.type === "VariableDeclarator" && parent.id.type === "ObjectPattern" && !hasRest(parent.id)) for (const each of parent.id.properties) names.add(keyText(each.key));
        // Ink's own modules only look at all the properties of what the host shows.
        else if (!own) any = true;
      });
    }
    return this.#seen = any ? "any" : names;
  }

  /** What a function reads of an object it is given. */
  #readsOf(func: Func, index: number): Reads {
    let parameter = func.node.params[index];
    const reads: Reads = { names: new Set(), all: func.special.has("arguments") || !parameter && func.node.params.at(-1)?.type === "RestElement" };
    if (parameter?.type === "AssignmentPattern") parameter = parameter.left;
    const take = (pattern: Node) => {
      if (hasRest(pattern)) reads.all = true;
      else for (const each of pattern.properties) reads.names.add(keyText(each.key));
    };
    if (parameter?.type === "ObjectPattern") take(parameter);
    else if (parameter?.type === "Identifier") for (const { node, declares } of this.#declared.get(parameter)!.uses) {
      if (declares) continue;
      const parent = this.parents.get(node);
      if (parent.type === "MemberExpression" && parent.object === node && !parent.computed) reads.names.add(keyText(parent.property));
      else if (parent.type === "VariableDeclarator" && parent.id.type === "ObjectPattern") take(parent.id);
      else reads.all = true;
    } else if (parameter) reads.all = true;
    return reads;
  }

  // What expressions are

  evaluate(node: Node): Value {
    return this.#values.has(node) ? this.#values.get(node) : this.#once(node, () => {
      const value = this.#evaluate(node);
      // What a part of a chain is says nothing of when the chain ends before it.
      return isKnown(value) || shapeOf(value) || isChained(node) ? value : this.#fact(node) ?? value;
    });
  }

  #evaluate(node: Node): Value {
    switch (node.type) {
      case "Literal": return node.regex || node.bigint !== undefined ? undefined : { is: node.value };
      case "ChainExpression": return this.evaluate(node.expression);
      case "FunctionExpression": case "ArrowFunctionExpression": case "ClassExpression": case "ArrayExpression": case "NewExpression": return something;
      case "TemplateLiteral": return node.expressions.length ? undefined : { is: node.quasis[0].value.cooked };
      case "SequenceExpression": return this.evaluate(node.expressions.at(-1));
      case "Identifier": {
        const binding = this.reads.get(node);
        return binding ? this.#valueOf(binding) : node.name === "undefined" ? absent : undefined;
      }
      case "UnaryExpression": {
        if (node.operator === "void") return absent;
        const value = this.evaluate(node.argument), truthy = truth(value);
        if (node.operator === "!") return truthy === undefined ? undefined : { is: !truthy };
        if (!isKnown(value)) return undefined;
        if (node.operator === "typeof") return { is: value.is === null ? "object" : typeof value.is };
        if (typeof value.is !== "number") return undefined;
        return node.operator === "-" ? { is: -value.is } : node.operator === "~" ? { is: ~value.is } : undefined;
      }
      case "ObjectExpression": {
        const shape: Shape = new Map();
        for (const each of node.properties) {
          if (each.type === "SpreadElement") {
            const more = this.#spread(each.argument);
            if (!more) return something;
            spread(shape, more);
          } else if (each.computed || each.kind !== "init" || keyText(each.key) === "__proto__") return something;
          else shape.set(keyText(each.key), { value: this.evaluate(each.value), maybe: false });
        }
        return { shape };
      }
      case "ConditionalExpression": {
        const test = truth(this.evaluate(node.test));
        return test === undefined ? either(this.evaluate(node.consequent), this.evaluate(node.alternate)) : this.evaluate(test ? node.consequent : node.alternate);
      }
      case "LogicalExpression": {
        const left = this.#takesLeft(node);
        if (left !== undefined) return this.evaluate(left ? node.left : node.right);
        const right = this.evaluate(node.right);
        if (node.operator !== "&&" || truth(right) !== false) return undefined;
        return isKnown(right) && right.is === false && isBoolean(node.left) ? right : falsy;
      }
      case "BinaryExpression": return node.operator === "instanceof" && this.#isNeverMade(node.right) ? { is: false } : this.#compute(node.operator, this.evaluate(node.left), this.evaluate(node.right));
      case "MemberExpression": {
        const answer = this.#answered(node);
        if (answer !== undefined) return { is: answer };
        const object = this.evaluate(node.object);
        if (isNullish(object)) return this.#endsEarly(node) ? absent : undefined;
        return node.computed || node.property.type === "PrivateIdentifier" ? undefined : property(object, keyText(node.property));
      }
      case "CallExpression": {
        if (isNullish(this.evaluate(node.callee))) return this.#endsEarly(node) ? absent : undefined;
        const func = this.#plain(node.callee);
        return func && this.#result(func);
      }
      default: return undefined;
    }
  }

  #answered(node: Node): boolean | undefined {
    if (node.computed || node.object.type !== "Identifier" || node.object.name !== "globalThis" || this.reads.get(node.object)) return undefined;
    const name = keyText(node.property);
    return Object.hasOwn(this.answers, name) ? this.answers[name] : undefined;
  }

  /** Whether `?.` in a chain ends it. */
  #endsEarly(node: Node): boolean {
    if (node.type !== "MemberExpression" && node.type !== "CallExpression") return false;
    const inner = node.type === "MemberExpression" ? node.object : node.callee;
    return node.optional && isNullish(this.evaluate(inner)) || this.#endsEarly(inner);
  }

  /** Whether `&&`, `||` or `??` gives its left side. */
  #takesLeft({ operator, left }: Node): boolean | undefined {
    const value = this.evaluate(left), truthy = truth(value);
    if (operator === "??") return value === falsy ? undefined : value && !isNullish(value);
    return truthy === undefined ? undefined : operator === "&&" ? !truthy : truthy;
  }

  #compute(operator: string, left: Value, right: Value): Value {
    if (!left || !right || left === falsy || right === falsy) return undefined;
    const equal = /^([!=])=(=?)$/.exec(operator);
    if (equal) {
      const same = this.#isSame(left, right, !!equal[2]);
      return same === undefined ? undefined : { is: same === (equal[1] === "=") };
    }
    if (!isKnown(left) || !isKnown(right) || typeof left.is !== "number" || typeof right.is !== "number") return undefined;
    const a = left.is, b = right.is;
    switch (operator) {
      case "<": return { is: a < b };
      case ">": return { is: a > b };
      case "<=": return { is: a <= b };
      case ">=": return { is: a >= b };
      case "+": return { is: a + b };
      case "-": return { is: a - b };
      case "*": return { is: a * b };
      case "|": return { is: a | b };
      case "&": return { is: a & b };
      case "^": return { is: a ^ b };
      case "<<": return { is: a << b };
      default: return undefined;
    }
  }

  #isSame(left: Value, right: Value, strict: boolean): boolean | undefined {
    if (isKnown(left) && isKnown(right)) return strict || typeof left.is === typeof right.is ? left.is === right.is : isNullish(left) || isNullish(right) ? left.is == right.is : undefined;
    // An object can be equal to a text, though not to `undefined` or in type.
    return isKnown(left) || isKnown(right) ? strict || isNullish(left) || isNullish(right) ? false : undefined : undefined;
  }

  /** The properties that spreading a value gives. */
  #spread(node: Node): Shape | undefined {
    if (node.type === "LogicalExpression" && node.operator === "&&" && truth(this.evaluate(node.left)) === undefined) {
      const right = this.#spread(node.right);
      return right && new Map([...right].map(([name, { value }]) => [name, { value, maybe: true }]));
    }
    if (node.type === "ConditionalExpression" && truth(this.evaluate(node.test)) === undefined) {
      const consequent = this.#spread(node.consequent), alternate = this.#spread(node.alternate);
      return consequent && alternate && shapeOf(either({ shape: consequent }, { shape: alternate }));
    }
    const value = this.evaluate(node);
    return isKnown(value) ? typeof value.is === "string" ? undefined : new Map() : shapeOf(value);
  }

  /** What a function always returns. */
  #result(func: Func): Value {
    if (func.async || func.generator) return undefined;
    return this.#once(func.node.body, () => {
      const { body } = func.node, results: Value[] = [];
      if (body.type !== "BlockStatement") return this.evaluate(body);
      const search = (node: Node) => {
        if (functionTypes.has(node.type)) return;
        if (node.type === "ReturnStatement") results.push(node.argument ? this.evaluate(node.argument) : absent);
        else for (const child of this.#remaining(node) ?? children(node)) search(child);
      };
      for (const node of body.body) {
        search(node);
        if (this.#ends(node)) return results.length ? results.reduce(either) : undefined;
      }
      return [...results, absent].reduce(either);
    });
  }

  /** The one branch that an `if` takes. */
  #remaining(node: Node): Node[] | undefined {
    if (node.type !== "IfStatement") return undefined;
    const test = truth(this.evaluate(node.test));
    if (test === undefined) return undefined;
    const taken = test ? node.consequent : node.alternate;
    return taken ? [taken] : [];
  }

  /** Whether nothing after a statement runs. */
  #ends(node: Node): boolean {
    if (node.type === "ReturnStatement" || node.type === "ThrowStatement") return true;
    if (node.type === "BlockStatement") return node.body.some((each: Node) => this.#ends(each));
    if (node.type !== "IfStatement") return false;
    const branches = this.#remaining(node) ?? [node.consequent, node.alternate];
    return branches.length > 0 && branches.every(branch => branch && this.#ends(branch));
  }

  // Writing the program again

  #render(node: Node): string {
    const answer = this.#answer(node);
    if (answer !== undefined) return answer;
    switch (node.type) {
      case "BlockStatement": {
        if (!node.body.length && this.#isStatement(node)) return "";
        const end = node.body.findIndex((each: Node) => this.#ends(each));
        const left = end < 0 ? [] : node.body.slice(end + 1);
        if (!left.length || left.every(declaresVar)) break;
        return `${this.text.slice(node.start, node.body[0].start)}${node.body.filter((each: Node) => !left.includes(each) || declaresVar(each)).map((each: Node) => this.#render(each)).join("\n")}\n}`;
      }
      case "MethodDefinition": if (this.#dropped.has(node)) return ""; break;
      case "Property": return node.shorthand ? this.#shorthand(node) : this.#copy(node);
      case "ObjectExpression": return this.#object(node);
      case "ObjectPattern": return this.#pattern(node);
      case "VariableDeclaration": return this.#declaration(node);
      case "FunctionDeclaration": if (!this.top.has(node) && this.#isUnused(this.names.funcOf.get(node)!.binding, node) && this.#isStatement(node)) return ""; return this.#function(node);
      case "FunctionExpression": case "ArrowFunctionExpression": return this.#function(node);
      case "CallExpression": return this.#call(node);
      case "ExpressionStatement": {
        if (this.top.has(node) || !this.#isStatement(node) || node.directive) break;
        return this.#effects(node.expression).map(each => `${each};`).join(" ");
      }
      case "TryStatement": if (node.block.body.length) break; return node.finalizer ? this.#render(node.finalizer) : "{}";
      case "IfStatement": {
        const taken = this.#remaining(node);
        if (!taken || [node.consequent, node.alternate].some(branch => branch && branch !== taken[0] && declaresVar(branch))) break;
        const left = [...this.#effects(node.test).map(each => `${each};`), ...taken.map(each => this.#render(each))];
        return left.length === 1 && taken.length ? left[0] : left.length || !this.#isStatement(node) ? `{ ${left.join(" ")} }` : "";
      }
      case "ConditionalExpression": {
        const test = truth(this.evaluate(node.test));
        if (test === undefined || !this.#isPure(node.test)) break;
        return this.#instead(node, test ? node.consequent : node.alternate);
      }
      case "LogicalExpression": {
        const left = this.#takesLeft(node), right = truth(this.evaluate(node.right));
        if (truth(this.evaluate(node)) === false && this.#isTest(node) && this.#isPure(node)) return "(!1)";
        if (left === undefined && node.operator !== "??" && right === (node.operator === "&&") && this.#isPure(node.right) && (this.#isTest(node) || isBoolean(node.left))) {
          if (this.#isTest(node) || typeof (this.evaluate(node.right) as { is?: Primitive }).is === "boolean") return this.#instead(node, node.left);
        }
        if (left === undefined || !left && !this.#isPure(node.left)) break;
        return this.#instead(node, left ? node.left : node.right);
      }
    }
    return this.#copy(node);
  }

  /** What is left of an expression whose value nothing uses. */
  #effects(node: Node): string[] {
    if (this.#isPure(node)) return [];
    switch (node.type) {
      case "SequenceExpression": return node.expressions.flatMap((each: Node) => this.#effects(each));
      case "UnaryExpression": if (/^(!|void|typeof)$/.test(node.operator)) return this.#effects(node.argument); break;
      case "LogicalExpression": if (this.#isPure(node.right)) return this.#effects(node.left); break;
      case "AssignmentExpression": if (node.operator === "=" && node.left.type === "Identifier" && this.#isUnread(node.left)) return this.#effects(node.right); break;
    }
    const text = this.#render(node);
    return [/^(\{|(async +)?function\b|class\b|let\b)/.test(text) ? `(${text})` : text];
  }

  /** Whether it only matters if an expression is true. */
  #isTest(node: Node): boolean {
    const parent = this.parents.get(node);
    switch (parent.type) {
      case "IfStatement": case "ConditionalExpression": case "WhileStatement": case "DoWhileStatement": case "ForStatement": return parent.test === node;
      case "UnaryExpression": return parent.operator === "!";
      case "LogicalExpression": return parent.operator !== "??" && this.#isTest(parent);
      default: return false;
    }
  }

  #copy(node: Node, from = node.start): string {
    let text = "", at = from;
    for (const child of [...children(node)].sort((a, b) => a.start - b.start)) {
      if (child.start < at) continue;
      text += this.text.slice(at, child.start) + this.#render(child);
      at = child.end;
    }
    return text + this.text.slice(at, node.end);
  }

  /** One side of an expression in its place. A method must not get `this` from being the only one left. */
  #instead(node: Node, part: Node): string {
    const parent = this.parents.get(node);
    return `(${parent.type === "CallExpression" && parent.callee === node ? "0, " : ""}${this.#render(part)})`;
  }

  /** The constant to write for an expression. */
  #answer(node: Node): string | undefined {
    if (!/^(Identifier|(Member|Logical|Conditional|Binary|Unary|Chain|Call)Expression)$/.test(node.type)) return undefined;
    if (node.type === "Identifier" ? !this.reads.get(node) : node.type === "MemberExpression" ? this.#isTarget(node) : node.type === "UnaryExpression" && node.argument.type === "Literal") return undefined;
    const parent = this.parents.get(node);
    if (parent.type === "ExportSpecifier") return undefined;
    // `x += 1` and `x++` read `x` as well.
    if (parent.type === "UpdateExpression" || parent.type === "AssignmentExpression" && parent.left === node || parent.type === "UnaryExpression" && parent.operator === "delete") return undefined;
    const value = this.evaluate(node);
    if (!isKnown(value) || !this.#isPure(node)) return undefined;
    if (typeof value.is === "string") return value.is.length <= TEXT_LIMIT ? `(${JSON.stringify(value.is)})` : undefined;
    if (typeof value.is === "number") return Number.isFinite(value.is) ? Object.is(value.is, -0) ? "(-0)" : `(${value.is})` : undefined;
    return value.is === undefined ? "(void 0)" : value.is === null ? "(null)" : value.is ? "(!0)" : "(!1)";
  }

  #shorthand(node: Node): string {
    const text = this.#render(node.value), name = keyText(node.key);
    return text === name || node.value.type === "AssignmentPattern" ? text : `${name}: ${text}`;
  }

  /** Whether what a name is set to makes no difference. */
  #isUnread(node: Node): boolean {
    const binding = this.names.bindingOf.get(node);
    if (!binding || binding.scope === this.names.program.scope || binding.kind !== "let" && binding.kind !== "var" || binding.checked) return false;
    return binding.uses.every(({ node, declares, write }) => {
      const parent = this.parents.get(node);
      return declares ? parent.type === "VariableDeclarator" : write ? parent.type === "AssignmentExpression" && parent.operator === "=" : this.#answer(node) !== undefined;
    });
  }

  /** Whether a statement can be left out where it is. */
  #isStatement(node: Node): boolean { return /^(Program|BlockStatement|SwitchCase)$/.test(this.parents.get(node).type); }

  /** Whether nothing reads a name, or only what it names does. */
  #isUnused(binding: Binding | undefined, itself?: Node): boolean {
    return !!binding && !binding.writes && binding.uses.every(({ node, declares }) => declares || !!itself && this.#within(node, itself));
  }

  #declaration(node: Node): string {
    const isTop = this.top.has(node);
    if (!isTop && !this.#isStatement(node) || isUsing(node)) return this.#copy(node);
    const kept = node.declarations.filter((each: Node) => isTop ? this.live.has(each)
      : each.id.type === "Identifier" ? !this.#isUnused(this.#declared.get(each.id), each.init) || !this.#isPure(each.init)
      : each.id.type !== "ObjectPattern" || each.id.properties.length > 0 || !this.#isPure(each.init) || !truth(this.evaluate(each.init)));
    if (kept.length === node.declarations.length) return this.#copy(node);
    return kept.length ? `${node.kind} ${kept.map((each: Node) => this.#render(each)).join(", ")};` : "";
  }

  /** A pattern without the names that nothing reads. */
  #pattern(node: Node): string {
    const parent = this.parents.get(node);
    // Taking a property from what is not only data could run code.
    const plain = !hasRest(node) && (functionTypes.has(parent.type) ? !!shapeOf(this.#argument(this.names.funcOf.get(parent)!, parent.params.indexOf(node)))
      : parent.type === "VariableDeclarator" && !!parent.init && !!shapeOf(this.evaluate(parent.init)));
    if (!plain) return this.#copy(node);
    const kept = node.properties.filter((each: Node) => {
      const name = each.value.type === "AssignmentPattern" ? each.value.left : each.value;
      return name.type !== "Identifier" || !this.#isUnused(this.#declared.get(name)) || each.value !== name && !this.#isPure(each.value.right);
    });
    return kept.length === node.properties.length ? this.#copy(node) : `{ ${kept.map((each: Node) => this.#render(each)).join(", ")} }`;
  }

  /** The parameters that a function does not use, when it can be called without them. */
  #unneededOf(func: Func): Set<number> {
    const found = this.#unneeded.get(func);
    if (found) return found;
    const unneeded = new Set<number>(), { open, sites } = this.#usesOf(func), { params } = func.node;
    this.#unneeded.set(func, unneeded);
    // The capabilities of an app are read off the arguments of its native calls.
    if (open || this.#isNativeCaller(func) || sites.some(site => site.element || site.shared || site.call.arguments.some((each: Node) => each.type === "SpreadElement"))) return unneeded;
    if (params.some((each: Node) => each.type === "RestElement") || !/\(\s*$/.test(this.text.slice(func.node.start, params[0]?.start))) return unneeded;
    params.forEach((parameter: Node, index: number) => {
      const isEmpty = parameter.type === "ObjectPattern" && !parameter.properties.length;
      if (!isEmpty && (parameter.type !== "Identifier" || !this.#isUnused(this.#declared.get(parameter)))) return;
      if (sites.every(({ call }) => this.#isPure(call.arguments[index]) && (!isEmpty || call.arguments[index] && truth(this.evaluate(call.arguments[index]))))) unneeded.add(index);
    });
    return unneeded;
  }

  #function(node: Node): string {
    if (this.#flow && !this.#flow.runs(this.names.funcOf.get(node)!) && (node.body.type !== "BlockStatement" || node.body.body.length)) {
      const head = this.text.slice(node.start, node.body.start);
      return `${node.body.type === "BlockStatement" ? head : head.slice(0, head.lastIndexOf("=>") + 2)} {}`;
    }
    const unneeded = this.#unneededOf(this.names.funcOf.get(node)!), { params } = node;
    if (!unneeded.size) return this.#copy(node);
    const kept = params.filter((_: Node, index: number) => !unneeded.has(index));
    return this.text.slice(node.start, params[0].start) + kept.map((each: Node) => this.#render(each)).join(", ") + this.#copy(node, params.at(-1).end);
  }

  #call(node: Node): string {
    const func = this.#plain(node.callee), unneeded = func && this.#unneededOf(func);
    if (!unneeded || !node.arguments.some((_: Node, index: number) => unneeded.has(index))) return this.#copy(node);
    const kept = node.arguments.filter((_: Node, index: number) => !unneeded.has(index));
    return `${this.#render(node.callee)}${node.optional ? "?." : ""}(${kept.map((each: Node) => this.#render(each)).join(", ")})`;
  }

  /** An object without the properties that what it is for has no use for. */
  #object(node: Node): string {
    const reads = this.#readerOf(node);
    if (!reads) return this.#copy(node);
    const before = new Set<string>();
    let open = false;
    const kept = node.properties.filter((each: Node) => {
      if (each.type === "SpreadElement") {
        const more = this.#spread(each.argument);
        if (more && !more.size && this.#isPure(each.argument)) return false;
        if (more) for (const name of more.keys()) before.add(name); else open = true;
        return true;
      }
      if (each.computed) { open = true; return true; }
      const name = keyText(each.key);
      if (each.kind === "init" && this.#isPure(each.value) && name !== "__proto__" && name !== "key"
        && (!reads.all && !reads.names.has(name) || isAbsent(this.evaluate(each.value)) && !open && !before.has(name))) return false;
      before.add(name);
      return true;
    });
    return kept.length === node.properties.length ? this.#copy(node) : kept.length ? `{ ${kept.map((each: Node) => this.#render(each)).join(", ")} }` : "{}";
  }

  /** What reads an object that is written where it is passed on, if leaving out a property that is not set makes no difference to it. */
  #readerOf(node: Node): Reads | undefined {
    const call = this.parents.get(node), index = call.type === "CallExpression" ? call.arguments.indexOf(node) : -1;
    if (index < 0 || call.arguments.slice(0, index).some((each: Node) => each.type === "SpreadElement")) return undefined;
    const maker = this.#maker(call.callee);
    if (maker === "jsx" || maker === "createElement") {
      if (index !== 1) return undefined;
      const type = this.evaluate(call.arguments[0]), func = this.#component(call.arguments[0]);
      // The host does not tell a property that is not set from one that is not there.
      if (isKnown(type) && typeof type.is === "string") return { names: new Set(), all: true };
      const seen = this.#seenProps(), reads = func && this.#readsOf(func, 0);
      return !reads || reads.all || seen === "any" ? undefined : { names: new Set([...reads.names, ...seen]), all: false };
    }
    const func = this.#plain(call.callee), reads = func && this.#readsOf(func, index);
    return reads?.all ? undefined : reads;
  }

  elements(): Element[] {
    const found: Element[] = [];
    for (const statement of this.body) if (this.live.has(statement)) visit(statement, node => {
      if (node.type !== "CallExpression" || !node.arguments.length) return;
      const maker = this.#maker(node.callee) ?? this.#likelyMaker(node.callee);
      if (maker !== "jsx" && maker !== "createElement") return;
      const shape = shapeOf(this.#propsOf({ call: node, element: maker, shared: false }));
      const props = shape && new Set([...shape].filter(([, { value }]) => !isAbsent(value)).map(([name]) => name));
      const values = (name: string) => this.#valuesOf(node.arguments[1], name);
      for (const type of this.#typesOf(node.arguments[0])) found.push({ ...this.#placeOf(node), type, props, values });
    });
    return found;
  }

  /** Whether a function takes the name of a native module first and then what it is asked to do. */
  #isNativeCaller(func: Func): boolean {
    return func.node.type === "FunctionDeclaration" && /^(callNative|callNativeBytes|postNative|attachNativeController)\d*$/.test(func.node.id.name)
      && /\/ink(?:-framework)?\/src\/(native|controller)\.ts$/.test(this.moduleAt(func.node.start)) && this.sources.own(this.moduleAt(func.node.start));
  }

  calls(): NativeCall[] {
    const found: NativeCall[] = [], unknown = () => undefined;
    for (const statement of this.body) if (this.live.has(statement)) visit(statement, node => {
      const func = node.type === "Identifier" && this.reads.has(node) ? this.#plain(node) : undefined;
      if (!func || !this.#isNativeCaller(func)) return;
      const call = this.parents.get(node);
      if (call.type !== "CallExpression" || call.callee !== node) { found.push({ ...this.#placeOf(node), values: unknown }); return; }
      const [target, operation, payload] = call.arguments, isSpread = call.arguments.slice(0, 3).some((each: Node) => each.type === "SpreadElement");
      const texts = (of: Node) => isSpread || !of ? undefined : this.#textsOf(of);
      // A controller is started with what it is for, and only then asked for anything.
      const starts = /^attach/.test(func.node.id.name), given = starts ? operation : payload;
      found.push({ ...this.#placeOf(call), target: texts(target), operation: starts ? ["activate"] : texts(operation), values: isSpread ? unknown : name => this.#valuesOf(given, name) });
    });
    return found;
  }

  scans(): Scan[] {
    const found: Scan[] = [];
    for (const statement of this.body) if (this.live.has(statement)) visit(statement, node => {
      const func = node.type === "Identifier" && this.reads.has(node) ? this.#plain(node) : undefined;
      if (func?.node.type !== "FunctionDeclaration" || !/^useCodeScanner\d*$/.test(func.node.id.name) || !this.sources.own(this.moduleAt(func.node.start))) return;
      const call = this.parents.get(node), asked = call.type === "CallExpression" && call.callee === node && call.arguments[0];
      const formats = asked ? this.#madeOf(asked)?.map(made => {
        const items = this.#flow?.itemsOf(made, "formats"), names = [...items?.consts ?? []];
        return items?.hasOnlyKnownPrimitives && !items.objects?.size && names.every(name => typeof name === "string") ? names as string[] : undefined;
      }) : undefined;
      found.push({ ...this.#placeOf(node), formats: formats?.every(names => names) ? (formats as string[][]).flat() : undefined });
    });
    return found;
  }

  /** The expressions that make whatever another can be, also when a component keeps it in the slots of the React Compiler. */
  #madeOf(node: Node, depth = 0): Node[] | undefined {
    const every = (nodes: Node[]): Node[] | undefined => {
      const made = nodes.map(each => this.#madeOf(each, depth + 1));
      return made.every(each => each) ? (made as Node[][]).flat() : undefined;
    };
    if (depth > 8) return undefined;
    switch (node.type) {
      case "ObjectExpression": return [node];
      case "ConditionalExpression": return every([node.consequent, node.alternate]);
      case "MemberExpression": {
        const given = this.#keptIn(node);
        return given?.length ? this.#asked.has(node) ? [] : this.#asking(node, () => every(given)) : undefined;
      }
      case "Identifier": {
        const binding = this.reads.get(node);
        if (!binding || binding.checked) return undefined;
        if (this.#asked.has(binding)) return [];
        const initial = this.#initial(node);
        if (initial) return this.#madeOf(initial, depth + 1);
        const given: Node[] = [];
        for (const { node: use, declares, write } of binding.uses) {
          const parent = this.parents.get(use);
          if (declares && parent.type === "VariableDeclarator" && parent.id === use && !parent.init) continue;
          if (!write || declares) { if (declares) return undefined; continue; }
          if (parent.type !== "AssignmentExpression" || parent.operator !== "=" || parent.left !== use) return undefined;
          given.push(parent.right);
        }
        // It has none of those until it is set, which the compiler does on both sides of an `if`.
        return given.length && this.#isSetBefore(binding, node) ? this.#asking(binding, () => every(given)) : undefined;
      }
      default: return undefined;
    }
  }

  #asking<T>(key: Node | Binding, ask: () => T): T {
    this.#asked.add(key);
    const answer = ask();
    this.#asked.delete(key);
    return answer;
  }

  /** Whether an `if` before the statement of a use sets a name whichever way it goes. */
  #isSetBefore(binding: Binding, use: Node): boolean {
    const sets = (node?: Node): boolean => {
      switch (node?.type) {
        case "BlockStatement": return node.body.some(sets);
        case "ExpressionStatement": return sets(node.expression);
        case "SequenceExpression": return node.expressions.some(sets);
        case "AssignmentExpression": return node.left.type === "Identifier" && this.names.bindingOf.get(node.left) === binding;
        case "IfStatement": return sets(node.consequent) && sets(node.alternate);
        default: return false;
      }
    };
    for (let at = use, parent = this.parents.get(at); parent && !functionTypes.has(at.type); at = parent, parent = this.parents.get(at)) {
      if (parent.type === "BlockStatement" && parent.body.slice(0, parent.body.indexOf(at)).some(sets)) return true;
    }
    return false;
  }

  /** All that a component puts in one place of the slots that the React Compiler has it keep. */
  #keptIn(node: Node): Node[] | undefined {
    const binding = node.object.type === "Identifier" && node.computed && node.property.type === "Literal" ? this.reads.get(node.object) : undefined;
    const slots = binding && this.#initial(node.object), maker = slots?.type === "CallExpression" && slots.callee.type === "Identifier" ? this.#plain(slots.callee) : undefined;
    if (!binding || !maker || !/\/compiler-runtime\.ts$/.test(this.moduleAt(maker.node.start))) return undefined;
    const given: Node[] = [];
    for (const { node: use, declares } of binding.uses) {
      const place = this.parents.get(use), parent = this.parents.get(place);
      if (declares) continue;
      if (place.type !== "MemberExpression" || place.object !== use || place.property.type !== "Literal") return undefined;
      if (place.property.value !== node.property.value || !this.#isTarget(place)) continue;
      if (parent.type !== "AssignmentExpression" || parent.operator !== "=") return undefined;
      given.push(parent.right);
    }
    return given;
  }

  /** The texts that an expression can be, if it can be nothing else. */
  #textsOf(node: Node): string[] | undefined {
    const value = this.evaluate(node);
    if (isKnown(value)) return typeof value.is === "string" ? [value.is] : undefined;
    const followed = this.#flow?.valueOf(node), texts = followed?.hasOnlyKnownPrimitives && !followed.objects?.size ? [...followed.consts ?? []] : [];
    return texts.length && texts.every(text => typeof text === "string") ? texts as string[] : undefined;
  }

  /** The values that a property of an object can have, if they are known. */
  #valuesOf(node: Node, name: string): Primitive[] | undefined {
    if (!node || node.type === "SpreadElement") return undefined;
    const shape = shapeOf(this.evaluate(node)), found = shape?.get(name);
    if (shape && !found) return [undefined];
    if (found && !found.maybe && isKnown(found.value)) return [found.value.is];
    const value = this.#flow?.propertyOf(node, name);
    return value?.hasOnlyKnownPrimitives && !value.isEmpty && !value.objects?.size ? [...value.consts!] : undefined;
  }

  unnamed(): Place[] {
    const found: Place[] = [], makes = /^(jsxs?|createElement|cloneElement)$/;
    for (const statement of this.body) if (this.live.has(statement)) {
      const own = this.sources.own(this.moduleAt(statement.start));
      visit(statement, node => {
        if (node.type === "CallExpression") {
          const { callee, arguments: [type, config] } = node, name = callee.type === "MemberExpression" && !callee.computed && keyText(callee.property);
          const maker = this.#maker(callee) ?? this.#likelyMaker(callee) ?? (name === "cloneElement" ? name : undefined);
          if (maker && maker !== "memo" && type && (type.type === "SpreadElement" || config && !this.#isNamed(config))) found.push(this.#placeOf(node));
        } else if (own) return;
        else if (node.type === "ObjectExpression" || node.type === "ObjectPattern") {
          // An element that is written out, or another name for what makes them.
          if (node.properties.some((each: Node) => each.key && !each.computed && (keyText(each.key) === "$$typeof" || node.type === "ObjectPattern" && makes.test(keyText(each.key) ?? "")))) found.push(this.#placeOf(node));
        } else if (node.type === "MemberExpression" ? !node.computed && makes.test(keyText(node.property) ?? "") : node.type === "Identifier" && this.reads.has(node) && this.#maker(node) && this.#maker(node) !== "memo") {
          const parent = this.parents.get(node);
          if (parent.type !== "CallExpression" || parent.callee !== node) found.push(this.#placeOf(node));
        }
      });
    }
    return found;
  }

  /** Whether every property that an object can have is written somewhere in the program, or was given to an element. */
  #isNamed(node: Node, depth = 0): boolean {
    if (!node || depth > 8 || node.type === "SpreadElement") return false;
    const value = this.evaluate(node);
    if (isKnown(value) || shapeOf(value)) return true;
    switch (node.type) {
      case "Literal": case "UnaryExpression": case "BinaryExpression": case "TemplateLiteral": return true;
      case "ChainExpression": return this.#isNamed(node.expression, depth);
      case "SequenceExpression": return this.#isNamed(node.expressions.at(-1), depth);
      case "ConditionalExpression": return this.#isNamed(node.consequent, depth + 1) && this.#isNamed(node.alternate, depth + 1);
      case "LogicalExpression": return (node.operator === "&&" || this.#isNamed(node.left, depth + 1)) && this.#isNamed(node.right, depth + 1);
      case "ObjectExpression": return node.properties.every((each: Node) => each.type === "SpreadElement" ? this.#isNamed(each.argument, depth + 1) : !each.computed || isKnown(this.evaluate(each.key)));
      case "MemberExpression":
        if (node.object.type === "ThisExpression") return !node.computed && keyText(node.property) === "props";
        return this.#isKept(node, depth);
      case "CallExpression": {
        const func = this.#plain(node.callee);
        if (!func || func.async || func.generator) return false;
        if (func.node.body.type !== "BlockStatement") return this.#isNamed(func.node.body, depth + 1);
        const search = (each: Node): boolean => functionTypes.has(each.type) || (each.type === "ReturnStatement" ? !each.argument || this.#isNamed(each.argument, depth + 1) : children(each).every(search));
        return search(func.node.body);
      }
      case "Identifier": {
        const binding = this.reads.get(node);
        return !!binding && this.#everGiven(binding, () => this.#keepsNames(binding) && binding.uses.every(({ node, declares, write }) => !declares && !write || this.#givesNames(node, depth)));
      }
      default: return false;
    }
  }

  /** Asks something of all that a name or place is ever given, which can be what it already holds. */
  #everGiven(key: Node | Binding, ask: () => boolean): boolean {
    return this.#asked.has(key) || this.#asking(key, ask);
  }

  /** Whether what a name for a whole object, or for the rest of one, is given here has only names that are written somewhere. */
  #givesNames(node: Node, depth: number): boolean {
    let pattern = node, parent = this.parents.get(node);
    if (parent.type === "RestElement") {
      pattern = this.parents.get(parent);
      parent = this.parents.get(pattern);
      if (pattern.type !== "ObjectPattern") return false;
    }
    if (parent.type === "AssignmentExpression" && parent.left === pattern) return parent.operator === "=" && this.#isNamed(parent.right, depth + 1);
    if (parent.type === "VariableDeclarator" && parent.id === pattern) return !/^For(In|Of)Statement$/.test(this.parents.get(this.parents.get(parent)).type) && (!parent.init || this.#isNamed(parent.init, depth + 1));
    return functionTypes.has(parent.type) && parent.params[0] === pattern && this.#isGivenNames(this.names.funcOf.get(parent)!, depth);
  }

  /** Whether that is so of all that a component keeps in one place of an array between its runs, as the React Compiler has it do. */
  #isKept(node: Node, depth: number): boolean {
    return !!this.#keptIn(node)?.every(given => this.#everGiven(given, () => this.#isNamed(given, depth + 1)));
  }

  /** Whether nothing can give an object a property through this name for it whose own name is not written there. */
  #keepsNames(binding: Binding): boolean {
    return binding.uses.every(({ node, declares }) => {
      if (declares || this.#isProps(binding)) return true;
      const parent = this.parents.get(node);
      switch (parent.type) {
        case "RestElement": case "SpreadElement": case "BinaryExpression": return true;
        case "VariableDeclarator": return parent.id.type === "ObjectPattern";
        case "AssignmentExpression": return parent.left === node || parent.left.type === "ObjectPattern" || parent.left.type === "MemberExpression" && parent.left.object.type === "Identifier" && parent.left.property.type === "Literal";
        case "MemberExpression": return parent.object !== node || !this.#isTarget(parent) || this.parents.get(parent).type === "AssignmentExpression" && (!parent.computed || isKnown(this.evaluate(parent.property)));
        case "CallExpression": return parent.arguments[1] === node && !!(this.#maker(parent.callee) ?? this.#likelyMaker(parent.callee));
        default: return false;
      }
    });
  }

  /** Whether the object that a function is given first has only names that are written somewhere, as the properties of elements do. */
  #isGivenNames(func: Func, depth: number): boolean {
    const { open, sites } = this.#usesOf(func);
    // Only an element is made of a component that is passed on.
    if (open && ![...this.#holders.get(func) ?? []].some(({ name }) => /^[A-Z]/.test(name)) && !/^[A-Z]/.test(func.node.id?.name ?? "")) return false;
    return sites.every(({ call, element }) => element || call.arguments.length > 0 && this.#isNamed(call.arguments[0], depth + 1));
  }

  /** What makes an element by its name alone: `node` is for a row of a list that the host fills in, and packages reach React's functions through an object. */
  #likelyMaker(callee: Node): "jsx" | "createElement" | undefined {
    if (callee.type === "Identifier") return /^node\d*$/.test(callee.name) ? "createElement" : undefined;
    const name = callee.type === "MemberExpression" && !callee.computed ? keyText(callee.property) : undefined;
    return name === "createElement" ? name : name === "jsx" || name === "jsxs" ? "jsx" : undefined;
  }

  /** The types of the host's own elements that this can be, with `undefined` for one that is not known. */
  #typesOf(node: Node): (string | undefined)[] {
    const type = this.evaluate(node);
    if (isKnown(type)) return [String(type.is)];
    const value = this.#flow?.valueOf(node);
    if (value && value.hasOnlyKnownPrimitives) return [...value.consts ?? []].map(String);
    // An object is a component or one of React's own types.
    return type && type !== falsy ? [] : [undefined];
  }
}

/** Whether an expression is always `true` or `false`. */
const isBoolean = (node: Node): boolean => node.type === "UnaryExpression" ? node.operator === "!" : node.type === "BinaryExpression" ? /^([!=]==?|[<>]=?|in|instanceof)$/.test(node.operator)
  : node.type === "LogicalExpression" && isBoolean(node.left) && isBoolean(node.right);

const childrenOf = new WeakMap<Node, Node[]>();
/** The nodes that a node holds. A tree stays as it was read, and is walked many times. */
function children(node: Node): readonly Node[] {
  const known = childrenOf.get(node);
  if (known) return known;
  const found: Node[] = [];
  for (const key in node) {
    const value = node[key];
    if (key === "type" || !value || typeof value !== "object") continue;
    if (Array.isArray(value)) { for (const each of value) if (each?.type) found.push(each); }
    else if (value.type) found.push(value);
  }
  childrenOf.set(node, found);
  return found;
}

function visit(node: Node, each: (node: Node) => void) {
  each(node);
  for (const child of children(node)) visit(child, each);
}

const hasRest = (pattern: Node): boolean => pattern.properties.some((each: Node) => each.type === "RestElement" || each.computed);

/** Whether leaving a block runs what these variables hold. */
const isUsing = (node: Node): boolean => /using$/.test(node.kind);
/** Whether there is a `?.` before the end of what is a part of a chain. */
const isChained = (node: Node): boolean => (node.type === "MemberExpression" || node.type === "CallExpression") && (node.optional || isChained(node.object ?? node.callee));
/** Whether setting a property of an object or class can run code. */
const hasSetter = (node: Node): boolean => (node.properties ?? (/^Class/.test(node.type) ? node.body.body : [])).some((each: Node) => each.kind === "set" || each.computed || !each.static && each.key && keyText(each.key) === "__proto__");

function declaresVar(node: Node): boolean {
  if (functionTypes.has(node.type)) return node.type === "FunctionDeclaration";
  return node.type === "VariableDeclaration" && node.kind === "var" || children(node).some(declaresVar);
}
