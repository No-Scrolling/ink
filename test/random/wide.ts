// Writes random JavaScript programs from the parts of the language and its library that `generate.ts`, whose
// programs have types, leaves out: generators, async functions, private members, accessors, destructuring,
// labels, `finally`, tagged templates, symbols, proxies, typed arrays, regular expressions, JSON and names that
// are worked out. Values are of any kind, so much of what a program does throws, and each step catches that.
//
// A function never becomes text, because engines show its source differently: `fix` replaces one before it does.
import { type Choices } from "./generate";

const numbers = ["0", "1", "2", "3", "-1", "-0", "0.5", "7", "NaN", "Infinity", "255", "2147483648", "-2147483649", "1e21", "4294967295"];
const strings = ["", "a", "ab", "b", "length", "0", "1", "-1", "constructor", "a,b,,c", " 12 ", "é", "😀!", "\ud83d", "aXbXc", "2021-01-02", "x".repeat(20)];
const keys = ["a", "b", "c", "0", "1", "2", "length", "x", "toString", "valueOf", "y", "__proto__", "constructor"];
// Not `name`, because a function that a condition gives gets one when the condition goes, and not `then`, which something could wait for.
const names = ["a", "b", "c", "x", "y", "value"];
const patterns = ["/a/", "/b+/g", "/([a-c])(X)?/g", "/(?<l>[a-z])(?<d>\\d)?/g", "/^|$/g", "/(?:)/g", "/a|(b)/y", "/\\s*(,)\\s*/", "/(\\d+)-(\\d+)/", "/[^]/gu", "/(?=(a))/g", "/(a*)*/", "/\\bx*/", "/(.)\\1/", "/\\p{L}/gu", "/[a-z]+?/dg", "/(?<!a)b/", "/A/i", "/(?<y>a)|(?<y>b)/g", "/[\\w--[a]]/v"];
const jsons = ['{"a":1,"b":[1,2,{"c":null}]}', '[1,"2",true,null]', '{"__proto__":{"x":1},"a":2}', '{"a":1,"a":2}', ' "\\u0041\\n" ', "-0", "1e1000", "[1,]", "{a:1}", '"\t"', "01", "", '{"1":1,"0":0,"b":{},"a":[]}', "[[[[]]]]", "nul", '"\\ud83d"', "1 2", '{"length":3,"0":"q"}', '{"constructor":1,"toString":2}'];
const typed = ["Uint8Array", "Int8Array", "Uint8ClampedArray", "Int16Array", "Uint16Array", "Int32Array", "Uint32Array", "Float32Array", "Float64Array", "BigInt64Array", "BigUint64Array"];
const binary = ["+", "-", "*", "/", "%", "**", "&", "|", "^", "<<", ">>", ">>>", "<", ">", "<=", ">=", "==", "!=", "===", "!=="];

interface Place { /** Names in reach. */ scope: string[]; loops: string[]; returns: boolean; async: boolean; yields: boolean; /** Private names of the class it is in. */ hidden: string[]; method: boolean }

class Writer {
  #lines: string[] = [];
  #indent = 1;
  #count = 0;
  #left = 40;
  #at: Place = { scope: [], loops: [], returns: false, async: false, yields: false, hidden: [], method: false };
  constructor(private readonly choices: Choices) {}

  program(id: string): string {
    const { choices } = this, module = Array.from({ length: choices.next(4) }, (_, index) => this.#moduleLevel(`${id}_${index}`)), async = choices.chance(3);
    this.#at.async = async;
    for (let step = 0; step < 8 && (!step || choices.next(6)); step++) {
      // What is in a step is out of reach of the next, except the variable that it sets.
      const kept = `k${step}`;
      this.#line(`${choices.pick(["let", "let", "var"])} ${kept};`);
      this.#open("try {");
      this.#within({}, () => {
        for (let count = 1 + choices.next(3); count > 0; count--) this.#statement(2);
        this.#line(`${kept} = ${this.#any(1)};`);
      });
      this.#close(`} catch (e) { log("threw"); log(kindOf(e)); }`);
      this.#line(`log(${kept});`);
      this.#at.scope.push(kept);
    }
    return `${module.map(each => `${each}\n`).join("")}${async ? "async " : ""}function ${id}(log) {\n${this.#lines.join("\n")}\n}\n`;
  }

  /** A function, class or constant beside the program, which the compiler can know every use of. */
  #moduleLevel(name: string): string {
    const { choices } = this, { scope } = this.#at, before = [...scope], constant = () => choices.pick(["undefined", "null", "0", "1", '"a"', "true", "[1, 2]", "{ a: 1 }", "() => 1"]);
    scope.push(name);
    if (before.length && choices.chance(2)) {
      const other = choices.pick(before), given = this.#list(3, constant).replaceAll("null", "0");
      return choices.pick([`const ${name} = call(${other}, ${given || 0});`, `const ${name} = typeof ${other} === "function" ? ${other}(${given}) : ${other};`, `const ${name} = typeof ${other} === "function" ? [${given}].map(${other}) : 0;`, `const ${name} = { a: ${other}, b: ${constant()} };`, `let ${name} = ${constant()}; if (${other}) ${name} = ${constant()};`]);
    }
    const [a, b, c] = ["p", "q", "r"], test = choices.pick([`${b} === undefined`, `${b} === 0`, `!${b}`, `typeof ${b} === "number"`, `${b} == null`, `${a} && ${b}`, `${c} === undefined`]);
    return choices.pick([`const ${name} = (${a}, ${b}, ${c}) => ${test} ? ${constant().replace(/^\{.*\}$/, "($&)")} : ${choices.pick([a, b, c])};`, `function ${name}(${a}, ${b} = ${constant()}, ${c}) { if (${test}) return ${constant()}; return [${b}]; }`, `const ${name} = ({ ${a}, a: ${b} = ${constant()} } = {}, ${c}) => ${test} ? ${b} : ${c};`]);
  }

  #line(text: string) { this.#lines.push("  ".repeat(this.#indent) + text); }
  #open(text: string) { this.#line(text); this.#indent++; }
  #close(text = "}") { this.#indent--; this.#line(text); }
  #fresh(prefix = "v") { return `${prefix}${this.#count++}`; }
  #within(place: Partial<Place>, write: () => void) {
    const before = this.#at;
    this.#at = { ...before, ...place, scope: [...place.scope ?? before.scope] };
    write();
    this.#at = before;
  }
  /** What `write` writes, on one line. */
  #inline(write: () => void): string {
    const lines = this.#lines, indent = this.#indent;
    this.#lines = [];
    this.#indent = 0;
    write();
    const text = this.#lines.join(" ");
    this.#lines = lines;
    this.#indent = indent;
    return text;
  }
  #new(value: string, kind = "const") { const name = this.#fresh(); this.#line(`${kind} ${name} = ${value};`); this.#at.scope.push(name); return name; }
  #list(most: number, write: () => string) { return Array.from({ length: this.choices.next(most + 1) }, write).join(", "); }

  // Expressions

  /** Anything, a function too. */
  #any(depth: number): string {
    const { choices } = this, { scope } = this.#at;
    if (depth <= 0) return scope.length && !choices.chance(3) ? choices.pick(scope) : this.#plain(0);
    switch (choices.next(14)) {
      case 0: return this.#plain(depth);
      case 1: case 2: case 3: return scope.length ? choices.pick(scope) : this.#plain(depth);
      case 4: return this.#array(depth);
      case 5: return this.#object(depth);
      case 6: return this.#function(depth);
      case 7: return `${this.#any(depth - 1)}?.${choices.pick(names)}`;
      case 8: return `${this.#any(depth - 1)}?.[${this.#key(depth - 1)}]`;
      case 9: return `(${this.#any(depth - 1)} ${choices.pick(["&&", "||", "??"])} ${this.#any(depth - 1)})`.replace(/^\((.*)\)$/s, "($1)");
      case 10: return `(${this.#any(depth - 1)} ? ${this.#any(depth - 1)} : ${this.#any(depth - 1)})`;
      case 11: return `call(${this.#any(depth - 1)}, ${this.#list(3, () => this.#any(depth - 1)) || "0"})`;
      case 12: return this.#at.yields ? `(yield${this.#at.async || !choices.chance(4) ? "" : "*"} ${this.#at.async ? this.#any(depth - 1) : this.#any(depth - 1)})` : this.#at.async ? `(await ${this.#any(depth - 1)})` : this.#made(depth);
      default: return this.#made(depth);
    }
  }

  #function(depth: number): string {
    const { choices } = this, parameter = this.#fresh("p"), other = this.#fresh("p");
    let text = "";
    this.#within({ loops: [], async: false, yields: false }, () => {
      this.#at.scope.push(parameter, other);
      switch (choices.next(5)) {
        case 0: case 1: text = `((${parameter}, ${other}) => (tick(), ${this.#any(depth - 1)}))`; break;
        case 2: text = `((${parameter}, { a: ${other} = ${this.#plain(0)} } = {}) => (tick(), ${this.#any(depth - 1)}))`; break;
        case 3: text = `(function (${parameter}, ...${other}) { tick(); return ${choices.pick(["this", "arguments.length", "new.target === undefined", "[...arguments].length"])} === ${this.#any(depth - 1)} || ${this.#any(depth - 1)}; })`; break;
        default: this.#at.async = true; text = `(async (${parameter}, ${other} = ${parameter}) => { tick(); return ${this.#any(depth - 1)}; })`;
      }
    });
    return text;
  }

  #key(depth: number): string {
    const { choices } = this;
    return choices.chance(3) ? `keyOf(${this.#any(depth)})` : choices.chance(8) ? choices.pick(["Symbol.iterator", "Symbol.toPrimitive", 'Symbol.for("s")', "Symbol.toStringTag"]) : JSON.stringify(choices.pick(keys));
  }

  #array(depth: number): string {
    const { choices } = this;
    return choices.pick([
      () => `[${this.#list(4, () => choices.chance(8) ? "" : this.#any(depth - 1))}]`,
      () => `[${this.#any(depth - 1)}, ...items(${this.#any(depth - 1)}), ${this.#any(depth - 1)}]`,
      () => `Array.from({ length: ${choices.next(5)} }, (q, i) => ${choices.pick(["i", "q", "i * 2", "[i, q]", "String(i)"])})`,
      () => `Object.${choices.pick(["keys", "values", "entries", "getOwnPropertyNames"])}(${this.#any(depth - 1)} ?? "ab")`,
      () => `items(${this.#any(depth - 1)})`,
      () => `new Array(${this.#list(3, () => choices.pick(["1", "2", '"a"']))})`,
      () => `Reflect.ownKeys(Object(${this.#any(depth - 1)}))`,
    ])();
  }

  #object(depth: number): string {
    const { choices } = this, parts = Array.from({ length: choices.next(5) }, () => {
      const key = choices.chance(4) ? `[${this.#key(0)}]` : choices.pick(names);
      switch (choices.next(9)) {
        case 0: case 1: case 2: return `${key}: ${this.#any(depth - 1)}`;
        case 3: { let text = ""; this.#within({ async: false, yields: false }, () => { text = `get ${key}() { tick(); return ${this.#any(depth - 1)}; }`; }); return text; }
        case 4: return `set ${key}(to) { log("set"); log(to); }`;
        case 5: return `...${this.#any(depth - 1)}`;
        case 6: return `*[Symbol.iterator]() { yield ${this.#plain(0)}; ${choices.pick(["", "try { yield 2; } finally { log('end'); }"])} }`;
        case 7: return choices.pick([`toString() { return ${this.#text(0)}; }`, `valueOf() { return ${this.#number(0)}; }`, `[Symbol.toPrimitive](hint) { log(hint); return ${this.#plain(0)}; }`, `toJSON(key) { return [key, ${this.#plain(0)}]; }`]);
        default: { let text = ""; this.#within({ async: false, yields: false }, () => { text = `${key}(m, n = ${this.#plain(0)}) { tick(); return ${choices.pick(["this", "m", "n", "[m, n]", "super.toString === Object.prototype.toString", "arguments.length"])}; }`; }); return text; }
      }
    });
    return `({ ${parts.join(", ")} })`;
  }

  /** What is made by some part of the library. */
  #made(depth: number): string {
    const { choices } = this, any = () => this.#any(depth - 1), calm = () => { let text = ""; this.#within({ async: false, yields: false }, () => { text = any(); }); return text; }, list = () => `items(${any()})`, call = () => this.#function(depth - 1), text = () => this.#text(depth - 1);
    return choices.pick([
      () => `new Map(${list()}.map((q, i) => [${choices.pick(["q", "i", "String(i % 2)"])}, ${calm()}]))`,
      () => `new Set(${list()})`,
      () => `${list()}.${choices.pick(["map", "filter", "find", "findLast", "findIndex", "some", "every", "flatMap", "forEach", "findLastIndex"])}(${call()})`,
      () => `${list()}.${choices.pick(["reduce", "reduceRight"])}((p, q) => [p, q].length${choices.pick(["", " + 1", " && q"])}, ${any()})`,
      () => `${list()}.${choices.pick(["slice", "at", "with", "toSpliced", "splice", "copyWithin", "fill", "flat"])}(${this.#list(3, () => this.#number(0))})`,
      () => `${list()}.${choices.pick(["reverse", "toReversed", "pop", "shift", "entries", "keys", "values", "flat"])}()`,
      () => `${list()}.${choices.pick(["push", "unshift", "concat", "includes", "indexOf", "lastIndexOf"])}(${this.#list(2, any)})`,
      () => `${list()}.map(fix).${choices.pick(["join(\"-\")", "sort()", "toSorted()", "toString()", "sort((p, q) => String(p) < String(q) ? -1 : 1)"])}`,
      () => `Object.assign({}, ${any()}, ${any()})`,
      () => `Object.fromEntries(${list()}.map((q, i) => [${choices.pick(["i", "keyOf(q)", '"a"'])}, q]))`,
      () => `Object.create(${choices.pick(["null", "{ a: 1 }", "{ get a() { return this; } }"])}, ${choices.pick(["undefined", "{ b: { value: 2 } }", "{ b: { value: 2, enumerable: true }, c: { get() { return this.b; }, enumerable: true } }"])})`,
      () => `Object.${choices.pick(["freeze", "seal", "preventExtensions", "isFrozen", "getPrototypeOf", "getOwnPropertySymbols", "isExtensible"])}(${any()} ?? {})`,
      () => `Object.getOwnPropertyDescriptor(Object(${any()}), ${this.#key(0)})`,
      () => `Object.groupBy(${list()}, q => ${choices.pick(["typeof q", "keyOf(q)"])})`,
      () => `${text()}.${choices.pick(["split", "match", "replace", "search", "matchAll", "replaceAll"])}(${choices.pick(patterns)}${choices.pick(["", ', "[$1$&]"', `, (...q) => (log(q.length), String(q[1]))`, ', "$<l>$2"'])})`,
      () => `items(${text()}.matchAll(${choices.pick(patterns.filter(each => /\/\w*g\w*$/.test(each)))}))`,
      () => `${choices.pick(patterns)}.${choices.pick(["exec", "test"])}(${text()})`,
      () => `JSON.parse(${JSON.stringify(choices.pick(jsons))}${choices.pick(["", ", (key, value) => (log(key), value)", ", function (key, value) { return key === \"a\" ? undefined : value; }"])})`,
      () => `JSON.parse(JSON.stringify(${any()}) ?? "null")`,
      () => `JSON.stringify(${any()}${choices.pick(["", ", null, 2", ', ["a", "b", 0]', ", (key, value) => typeof value === \"bigint\" ? 1 : value", ', null, "--"'])})`,
      () => `new ${choices.pick(typed)}(${choices.pick([() => String(choices.next(5)), () => `items(${any()}).map(fix)`, () => `[1, -1, 300, 2.5, NaN]`, () => `[1n, -1n]`, () => "new ArrayBuffer(16), 8", () => "new ArrayBuffer(16), 8, 1"])()})`,
      () => `new ${choices.pick(typed)}([${choices.pick(["3, 1, 2", "1n, 2n, 3n", "-1, 70000, 0.5"])}]).${choices.pick(["subarray(1)", "slice(-2)", "map(q => q)", "sort()", "fill(7)", "reverse()", "set([1], 1)", "at(-1)", "toSorted()", "with(0, 9)", 'join("+")', "copyWithin(0, 1)", "indexOf(2)", "entries()", "buffer.byteLength", "findLast(q => q)", "toReversed()"])}`,
      () => `new DataView(new Uint8Array([1, 2, 128, 255, 5, 6, 7, 240, 9]).buffer).${choices.pick(["getInt8(3)", "getUint16(1)", "getInt16(2, true)", "getUint32(1)", "getInt32(4, true)", "getFloat32(2)", "getFloat64(1, true)", "getBigInt64(0)", "getBigUint64(1, true)", "getUint8(9)"])}`,
      () => `new Proxy(${choices.pick([() => this.#object(depth - 1), () => this.#array(depth - 1)])()}, { ${this.#list(3, () => choices.pick(["get(t, k, r) { log(typeof k); return Reflect.get(t, k, r); }", "has(t, k) { log(\"has\"); return k in t; }", "ownKeys(t) { log(\"keys\"); return Reflect.ownKeys(t); }", "set(t, k, v) { log(\"put\"); t[k] = v; return true; }", "deleteProperty(t, k) { return delete t[k]; }", "getOwnPropertyDescriptor(t, k) { return Reflect.getOwnPropertyDescriptor(t, k); }"]))} })`,
      () => `${call()}.${choices.pick(["bind", "call", "apply"])}(${any()}${choices.pick(["", ", [1, 2]"])})`,
      () => `new (class { constructor() { this.a = new.target.name; this.x = ${calm()}; } })()`,
      () => `new ${choices.pick(["Error", "TypeError", "RangeError"])}(${this.#text(0)}, { cause: ${any()} }).${choices.pick(["cause", "message", "name"])}`,
      () => `Reflect.${choices.pick([`get(Object(${any()}), ${this.#key(0)})`, `has(Object(${any()}), ${this.#key(0)})`, `set({ a: 1 }, ${this.#key(0)}, ${any()})`, `construct(function () { this.a = new.target === Array; }, [], Array)`, `apply(${call()}, null, items(${any()}))`])}`,
      () => `iteratorOf(${any()}).${choices.pick(["map(q => [q])", "filter(q => q)", "take(2)", "drop(1)", "flatMap(q => [q, q])", "take(1).toArray()", "drop(1).map((q, i) => i)", "some(q => q)", "find(q => !q)"])}`,
      () => `tag\`${choices.pick(["", "a", "\\n", "\\u0041"])}\${${any()}}b\${${any()}}${choices.pick(["", "c", "\\\\"])}\``,
      () => `new Set([1, 2, 3, "a"]).${choices.pick(["union", "intersection", "difference", "symmetricDifference", "isSubsetOf", "isSupersetOf", "isDisjointFrom"])}(new Set(${list()}))`,
      () => `structuredClone(JSON.parse(${JSON.stringify(jsons[0])}))`,
      () => `Promise.${choices.pick(["resolve", "all", "allSettled", "race", "any"])}([${this.#list(3, any)}])`,
    ])();
  }

  /** Something that is not an object. */
  #plain(depth: number): string {
    const { choices } = this;
    switch (choices.next(depth > 0 ? 9 : 6)) {
      case 0: case 1: return choices.pick(numbers);
      case 2: case 3: return JSON.stringify(choices.pick(strings));
      case 4: return choices.pick(["undefined", "null", "true", "false"]);
      case 5: return choices.pick(["0n", "1n", "-5n", "18446744073709551616n", "true", "undefined"]);
      case 6: return this.#number(depth);
      case 7: return this.#text(depth);
      default: return choices.pick([
        () => `(fix(${this.#any(depth - 1)}) ${choices.pick(binary)} fix(${this.#any(depth - 1)}))`,
        () => `(typeof ${this.#any(depth - 1)})`,
        () => `(!${this.#any(depth - 1)})`,
        () => `(${this.#key(depth - 1)} in Object(${this.#any(depth - 1)}))`,
        () => `(${this.#any(depth - 1)} instanceof ${choices.pick(["Object", "Array", "Map", "Error", "Function", "Promise"])})`,
        () => `(${this.#any(depth - 1)} === ${this.#any(depth - 1)})`,
        () => `Array.isArray(${this.#any(depth - 1)})`,
        () => `(delete Object(${this.#any(depth - 1)})[${this.#key(0)}])`,
        () => `Object.is(${this.#any(depth - 1)}, ${this.#any(depth - 1)})`,
        () => `Object.hasOwn(Object(${this.#any(depth - 1)}), ${this.#key(0)})`,
      ])();
    }
  }

  #number(depth: number): string {
    const { choices } = this;
    if (depth <= 0) return choices.pick(numbers);
    return choices.pick([
      () => `(+fix(${this.#any(depth - 1)}))`,
      () => `(-fix(${this.#any(depth - 1)}))`,
      () => `(~fix(${this.#any(depth - 1)}))`,
      () => `Math.${choices.pick(["max", "min", "floor", "round", "sign", "trunc", "abs", "ceil", "clz32", "fround"])}(fix(${this.#any(depth - 1)})${choices.pick(["", ", 1"])})`,
      () => `Number(fix(${this.#any(depth - 1)}))`,
      () => `parseInt(fix(${this.#any(depth - 1)})${choices.pick(["", ", 16", ", 2", ", 1"])})`,
      () => `parseFloat(fix(${this.#any(depth - 1)}))`,
      () => `${this.#text(depth - 1)}.${choices.pick(["length", "charCodeAt(1)", "codePointAt(0)", 'indexOf("b")', 'lastIndexOf("")'])}`,
      () => `items(${this.#any(depth - 1)}).length`,
    ])();
  }

  #text(depth: number): string {
    const { choices } = this;
    if (depth <= 0) return JSON.stringify(choices.pick(strings));
    return choices.pick([
      () => `String(fix(${this.#any(depth - 1)}))`,
      () => `\`\${fix(${this.#any(depth - 1)})}-\${fix(${this.#any(depth - 1)})}\``,
      () => `${this.#text(depth - 1)}.${choices.pick(["slice", "substring", "at", "padStart", "charAt", "repeat"])}(${choices.pick(["0", "1", "-1", "3"])})`,
      () => `${this.#text(depth - 1)}.${choices.pick(["trim", "toUpperCase", "toLowerCase", "normalize", "isWellFormed", "toWellFormed"])}()`,
      () => `Object.prototype.toString.call(${this.#any(depth - 1)})`,
      () => `(typeof ${this.#any(depth - 1)})`,
      () => `encodeURIComponent(${this.#text(depth - 1)})`,
      () => `Number(fix(${this.#any(depth - 1)})).toString(${choices.pick(["", "2", "16", "36"])})`,
    ])();
  }

  /** A pattern that takes a value apart, whose names are then in reach. */
  #pattern(depth: number, declared: string[]): string {
    const { choices } = this;
    const target = (): string => {
      const inner = depth > 0 && choices.chance(4) ? this.#pattern(depth - 1, declared) : (declared.push(this.#fresh()), declared.at(-1)!);
      return choices.chance(3) || inner[0] === "{" || inner[0] === "[" ? `${inner} = ${inner[0] === "[" ? "[]" : inner[0] === "{" ? "{}" : this.#any(1)}` : inner;
    };
    const rest = () => choices.chance(3) ? [`...${(declared.push(this.#fresh()), declared.at(-1)!)}`] : [];
    const parts = Array.from({ length: 1 + choices.next(3) }, () => choices.chance(9) ? undefined : target());
    if (choices.chance(2)) return `[${[...parts.map(part => part ?? ""), ...rest()].join(", ")}]`;
    return `{ ${[...parts.filter(part => part !== undefined).map(part => `${choices.chance(4) ? `[${this.#key(0)}]` : choices.pick(names)}: ${part}`), ...rest()].join(", ")} }`;
  }

  // Statements

  #body(depth: number, place: Partial<Place> = {}, most = 3) {
    this.#within(place, () => { for (let count = this.choices.next(most + 1); count > 0; count--) this.#statement(depth - 1); });
  }

  #statement(depth: number) {
    const { choices } = this, { scope } = this.#at;
    if (this.#left-- <= 0 || depth <= 0) { this.#line(`log(${this.#any(1)});`); return; }
    switch (choices.next(22)) {
      case 0: this.#line(`log(${this.#any(3)});`); return;
      case 1: case 2: { const value = this.#any(3); this.#new(value, choices.pick(["const", "let", "let"])); return; }
      case 3: {
        const declared: string[] = [], pattern = this.#pattern(2, declared);
        this.#line(`const ${pattern} = ${pattern[0] === "[" ? `items(${this.#any(2)})` : `Object(${this.#any(2)})`};`);
        scope.push(...declared);
        return;
      }
      case 4: {
        const into = this.#new("{ a: 1 }"), other = this.#fresh();
        this.#line(`let ${other};`);
        this.#line(choices.pick([`[${into}.b, ${into}[${this.#key(0)}] = ${this.#any(1)}, ${other}] = items(${this.#any(1)});`, `({ a: ${into}.c = ${this.#any(1)}, ...${other} } = Object(${this.#any(1)}));`, `[${other} = 1, ...${into}.rest] = items(${this.#any(1)});`]));
        scope.push(other);
        return;
      }
      case 5: if (scope.length) { this.#line(`setOn(${choices.pick(scope)}, ${this.#key(1)}, ${this.#any(2)});`); return; } break;
      case 6: { const made = this.#new(this.#object(2)); this.#line(`${made}${choices.pick([".a", ".b", `[${this.#key(0)}]`])} ${choices.pick(["=", "??=", "||=", "&&="])} ${this.#any(2)};`); this.#line(`log(${made});`); return; }
      case 7: { const count = this.#new(this.#number(1), "let"); this.#line(`${count} ${choices.pick(["+=", "-=", "*=", "<<=", ">>>=", "|=", "%=", "**="])} ${this.#number(1)};`); this.#line(`log([${count}++, --${count}]);`); return; }
      case 8: this.#open(`if (${this.#any(2)}) {`); this.#body(depth); if (choices.chance(2)) { this.#indent--; this.#open("} else {"); this.#body(depth); } this.#close(); return;
      case 9: this.#loop(depth); return;
      case 10: this.#loop(depth); return;
      case 11: this.#try(depth); return;
      case 12: {
        this.#open(`switch (${this.#any(1)}) {`);
        for (let count = choices.next(4); count >= 0; count--) {
          this.#open(count === 1 ? "default: {" : `case ${this.#any(1)}: {`);
          this.#body(depth, {}, 1);
          this.#close(choices.chance(2) ? "}" : "} break;");
        }
        this.#close();
        return;
      }
      case 13: case 14: this.#generator(depth); return;
      case 15: case 16: this.#class(depth); return;
      case 17: this.#functionStatement(depth); return;
      case 18: if (this.#at.async) { this.#async(depth); return; } break;
      case 19: if (this.#at.returns && choices.chance(2)) { this.#line(`${choices.chance(3) ? `if (${this.#any(1)}) ` : ""}return ${this.#any(2)};`); return; } break;
      case 20: if (this.#at.loops.length) { this.#line(`if (${this.#any(1)}) ${choices.pick(["break", "continue"])}${choices.pick(["", ` ${choices.pick(this.#at.loops)}`])};`); return; } break;
      case 21: if (choices.chance(3)) { this.#line(`${choices.chance(2) ? "" : `if (${this.#any(1)}) `}throw ${this.#any(1)};`); return; } break;
    }
    this.#line(`log(${this.#any(2)});`);
  }

  #loop(depth: number) {
    const { choices } = this, label = this.#fresh("l"), item = this.#fresh(), marked = choices.chance(2);
    const loops = marked ? [...this.#at.loops, label] : this.#at.loops.length ? this.#at.loops : [];
    const head = marked ? `${label}: ` : "", declared: string[] = [];
    const place = (names: string[]) => ({ scope: [...this.#at.scope, ...names], loops: loops.length ? loops : [] });
    // An unnamed loop still takes a plain `break`.
    const inside = (names: string[]) => { this.#line("tick();"); this.#body(depth, place(names)); if (choices.chance(3)) this.#line(`if (${this.#any(1)}) ${choices.pick(["break", "continue"])};`); };
    switch (choices.next(7)) {
      case 0: this.#open(`${head}for (let ${item} = 0; ${item} < ${1 + choices.next(4)}; ${item}++) {`); inside([item]); break;
      case 1: {
        const calls = this.#fresh("c");
        this.#line(`const ${calls} = [];`);
        this.#open(`${head}for (let ${item} = 0; ${item} < 3; ${item}++) {`);
        this.#line(`${calls}.push(() => ${item}++);`);
        inside([item]);
        this.#close();
        this.#line(`log(${calls}.map(q => q() + q()));`);
        return;
      }
      case 2: this.#open(`${head}for (${choices.pick(["const", "let", "var"])} ${item} of items(${this.#any(2)})) {`); inside([item]); break;
      case 3: { const pattern = this.#pattern(1, declared); this.#open(`${head}for (const ${pattern} of items(${this.#any(2)}).map(q => ${pattern[0] === "[" ? "items(q)" : "Object(q)"})) {`); inside(declared); break; }
      case 4: this.#open(`${head}for (const ${item} in Object(${this.#any(2)})) {`); inside([item]); break;
      case 5: this.#line(`let ${item} = ${choices.next(4)};`); this.#open(`${head}while (${item}-- > 0) {`); inside([item]); break;
      default: this.#line(`let ${item} = ${choices.next(3)};`); this.#open(`${head}do {`); inside([item]); this.#close(`} while (--${item} > 0);`); return;
    }
    this.#close();
  }

  #try(depth: number) {
    const { choices } = this, error = this.#fresh("e"), form = choices.next(3);
    this.#open("try {");
    this.#body(depth);
    if (choices.chance(2)) this.#line(choices.pick([`throw ${this.#any(1)};`, "null.x;", "undefined();", 'throw new RangeError("r");']));
    if (form !== 1) { this.#indent--; this.#open(choices.chance(5) ? "} catch {" : `} catch (${error}) {`); this.#line(`log("caught");`); this.#body(depth, this.#lines.at(-2)!.includes("(") ? { scope: [...this.#at.scope, error] } : {}); }
    if (form !== 0) { this.#indent--; this.#open("} finally {"); this.#line(`log("finally");`); this.#body(depth, {}, 2); }
    this.#close();
  }

  #generator(depth: number) {
    const { choices } = this, name = this.#fresh("g"), parameter = this.#fresh("p"), async = this.#at.async && choices.chance(3);
    this.#open(`${async ? "async " : ""}function* ${name}(${parameter}) {`);
    this.#line("tick();");
    this.#within({ loops: [], returns: true, yields: true, async, scope: [...this.#at.scope, parameter] }, () => {
      const got = this.#fresh();
      this.#line(`const ${got} = yield ${this.#any(1)};`);
      this.#at.scope.push(got);
      this.#body(depth);
      this.#line(choices.pick([`yield ${this.#any(1)};`, `return ${this.#any(1)};`, `try { yield 1; yield ${this.#any(1)}; } finally { log("closed"); }`, `log(yield* items(${this.#any(1)}));`]));
    });
    this.#close();
    const made = this.#fresh(), given = this.#any(1);
    if (async) {
      this.#line(choices.pick([`for await (const q of ${name}(${given})) { tick(); log(q); ${choices.pick(["", "break;"])} }`, `{ const q = ${name}(${given}); log(await q.next(1)); log(await q.${choices.pick(["return", "next"])}(2)); log(await q.next()); }`]));
      return;
    }
    this.#line(choices.pick([
      () => `for (const q of ${name}(${given})) { tick(); log(q); }`,
      () => `for (const q of ${name}(${given})) { log(q); break; }`,
      () => `log(items(${name}(${given})));`,
      () => `const [${made}, ...${made}r] = items(${name}(${given})); log([${made}, ${made}r]);`,
      () => `{ const q = ${name}(${given}); log([q.next(1), q.next(${this.#any(0)}), q.${choices.pick(["return(5)", "next(3)", "return()"])}, q.next()]); }`,
      () => `{ const q = ${name}(${given}); q.next(); try { log(q.throw(new TypeError("t"))); } catch (e) { log(kindOf(e)); } log(q.next()); }`,
      () => `log(${name}(${given}).${choices.pick(["map(q => [q]).toArray()", "take(1).toArray()", "drop(1).next()", "filter(q => q).toArray()"])});`,
      () => `log(Math.max(...[...${name}(${given})].map(q => typeof q)));`,
    ])());
    this.#at.scope.push(name);
  }

  #functionStatement(depth: number) {
    const { choices } = this, name = this.#fresh("f"), declared: string[] = [], parameters: string[] = [];
    this.#within({ async: false, yields: false }, () => { for (let count = choices.next(4); count > 0; count--) {
      if (choices.chance(3)) parameters.push(`${this.#pattern(1, declared)} = ${choices.pick(["[]", '"ab"'])}`.replace(/^(\{.*) = \[\]$/s, "$1 = {}"));
      else { const each = this.#fresh("p"); parameters.push(choices.chance(3) ? `${each} = ${this.#any(1)}` : each); declared.push(each); }
    } });
    this.#open(`function ${name}(${parameters.join(", ")}) {`);
    this.#line("tick();");
    this.#within({ loops: [], returns: true, async: false, yields: false, scope: [...this.#at.scope, ...declared, name] }, () => { this.#body(depth, {}, 4); if (!choices.chance(3)) this.#line(`return ${this.#any(2)};`); });
    this.#close();
    this.#line(`log(call(${name}, ${this.#list(3, () => this.#any(1)) || "undefined"}));`);
    this.#at.scope.push(name);
  }

  #class(depth: number) {
    const { choices } = this, name = this.#fresh("C"), base = choices.pick(["", "", "Map", "Array", "Error", "Set", ...this.#at.scope.filter(each => each.startsWith("C"))]);
    const outer = this.#at;
    this.#open(`class ${name}${base ? ` extends ${base}` : ""} {`);
    const hidden = [`#a${name}`, `#b${name}`];
    this.#within({ loops: [], returns: true, async: false, yields: false }, () => {
      this.#line(`${hidden[0]} = ${this.#any(1)};`);
      if (choices.chance(2)) this.#line(`static ${choices.pick(names)} = ${choices.pick(["this.name", "1", "[]", `(() => this === ${name})()`])};`);
      if (choices.chance(2)) this.#line(`${choices.pick(names)} = ${choices.pick([this.#any(1), `this.${hidden[0]}`, "() => this.b"])};`);
      if (choices.chance(3)) this.#line(`[${this.#key(0).replace('"constructor"', '"made"')}] = ${this.#any(1)};`);
      if (choices.chance(2)) { this.#open(`constructor(p = ${this.#any(0)}) {`); if (base) this.#line("super();"); this.#line(`log(new.target.name); this.${choices.pick(["x", hidden[0], "value"])} = p;`); if (choices.chance(4)) this.#line(`return ${choices.pick(["{}", "this", "undefined"])};`); this.#close(); }
      this.#line(`get ${hidden[1]}() { return this.${hidden[0]}; }`);
      this.#line(`set ${hidden[1]}(to) { log("private"); this.${hidden[0]} = to; }`);
      // Engines disagree about the place of a member that a class defines twice.
      const defined = new Set<string>();
      for (let count = 1 + choices.next(4); count > 0; count--) {
        const key = choices.pick([...names, '["x" + 1]', "[Symbol.iterator]", "toString"]), isStatic = choices.chance(5) ? "static " : "", kind = choices.next(5);
        const member = `${isStatic}${key}`, other = [`get ${member}`, `set ${member}`][1 - kind];
        if (defined.has(member) && !(other && defined.has(other) && !defined.has(`${kind ? "set" : "get"} ${member}`))) continue;
        defined.add(member).add(kind < 2 ? `${kind ? "set" : "get"} ${member}` : member);
        switch (kind) {
          case 0: this.#line(`${isStatic}get ${key}() { tick(); return ${choices.pick([`this.${hidden[1]}`, "super.x", "super.hasOwnProperty", this.#any(1)])}; }`); break;
          case 1: this.#line(`${isStatic}set ${key}(to) { log("set"); this.${hidden[1]} ${choices.pick(["=", "??=", "+="])} fix(to); }`); break;
          case 2: this.#line(`${isStatic}*${key}() { yield* items(this.${hidden[0]}); yield ${this.#any(1)}; }`); break;
          case 3: this.#line(`${isStatic}${key}(o) { return ${hidden[0]} in Object(o ?? this); }`); break;
          default: this.#open(`${isStatic}${key}(p, ...r) {`); this.#line("tick();"); this.#within({ scope: [...outer.scope, "p", "r", "this"], method: true }, () => this.#body(depth, {}, 2)); this.#line(`return ${choices.pick([`this.${hidden[0]}`, "super.toString?.length", "super.x", `[this.${hidden[1]}, p]`, "r"])};`); this.#close();
        }
      }
      if (choices.chance(4)) this.#line(`static [Symbol.hasInstance](o) { return typeof o === "object"; }`);
      if (choices.chance(5)) this.#line(`static { log(this.name); log(typeof ${name}); }`);
    });
    this.#close();
    const made = this.#new(`new ${name}(${this.#list(1, () => this.#any(1))})`);
    this.#line(`probe(log, ${made}); probe(log, ${name});`);
    this.#line(`log([${made} instanceof ${name}, Object.getOwnPropertyNames(${name}.prototype), Object.keys(${made})]);`);
    this.#at.scope.push(name);
  }

  #async(depth: number) {
    const { choices } = this, name = this.#fresh("f"), parameter = this.#fresh("p");
    switch (choices.next(5)) {
      case 0: case 1:
        this.#open(`async function ${name}(${parameter}) {`);
        this.#line("tick();");
        this.#within({ loops: [], returns: true, async: true, yields: false, scope: [...this.#at.scope, parameter] }, () => this.#body(depth, {}, 4));
        this.#close();
        this.#line(choices.pick([`log(await call(${name}, ${this.#any(1)}));`, `await Promise.all([call(${name}, 1), call(${name}, 2), (async () => { log("a"); await 0; log("b"); await 0; log("c"); })()]);`, `call(${name}, ${this.#any(1)}).then(q => log(["then", q]), e => log(kindOf(e))).finally(() => log("done")); await null; log("on");`]));
        return;
      case 2: this.#new(`await Promise.${choices.pick(["all", "allSettled", "race", "any"])}([${this.#list(3, () => choices.pick([this.#any(1), "Promise.reject(1)", `Promise.resolve(${this.#any(1)})`, "{ then(yes) { log(\"thenable\"); yes(4); } }"]))}, 0])`); return;
      case 3: this.#line(`for await (const q of [${this.#list(3, () => choices.pick([this.#any(1), "Promise.resolve(2)"]))}]) { tick(); log(q); }`); return;
      default: this.#within({ async: false, yields: false }, () => this.#line(`await new Promise((yes, no) => { ${choices.pick(["yes", "no", "queueMicrotask(() => yes(1)); void"])}(${this.#any(1)}); }).then(q => { log(q); return ${this.#any(1)}; }).catch(e => log(kindOf(e)));`));
    }
  }
}

export const program = (choices: Choices, id: string): string => new Writer(choices).program(id);

/** Runs programs one after another and posts what they logged. */
export const script = (programs: { id: string; source: string }[]): string => `${prelude}
${programs.map(each => each.source).join("\n")}
(async () => {
  const output = [];
  for (const run of [${programs.map(each => each.id).join(", ")}]) {
    const lines = [];
    let size = 0;
    fuel = 300;
    try {
      await run(value => { if (size > 20000) return; const text = show(value, 0); size += text.length; lines.push(text); });
      lines.push("end");
    } catch (error) { lines.push("throws " + show(kindOf(error), 0)); }
    output.push(lines);
  }
  __inkPost(JSON.stringify(output));
})();
`;

const prelude = `let fuel = 5000;
function tick() { if (--fuel < 0) throw "fuel"; }
function kindOf(error) { return error instanceof Error ? "error " + error.name : error; }
function fix(value) { if (typeof value === "function") return "fn"; if (Array.isArray(value)) return value.length > 50 ? "long" : value.map(fix); return typeof value === "string" && value.length > 200 ? value.slice(0, 200) : value; }
function keyOf(value) { return typeof value === "symbol" || typeof value === "number" ? value : typeof value === "string" ? value.slice(0, 20) : typeof value; }
function call(target, ...args) { tick(); return typeof target === "function" && !/^class|^C\\d|Function$/.test(target.name) ? target(...args) : args[0]; }
function setOn(target, key, value) { if (Object(target) === target && !(typeof target === "function" && (key === "name" || key === "length"))) { try { target[key] = value; } catch (error) { return kindOf(error); } } }
function items(value) {
  const found = [];
  if (value == null) return found;
  if (typeof value !== "object" && typeof value !== "string" || typeof value[Symbol.iterator] !== "function") return [value];
  for (const each of value) { tick(); found.push(each); if (found.length > 20) break; }
  return found;
}
function iteratorOf(value) { return items(value).values(); }
function tag(texts, ...values) { return [texts.join("|"), texts.raw.join("|"), Object.isFrozen(texts), values]; }
function probe(log, value) {
  for (const key of ["a", "b", "c", "x", "value", "x1", ...typeof value === "function" ? [] : ["toString"]]) {
    try {
      const found = value[key];
      log(typeof found === "function" ? key === "toString" && !Object.hasOwn(Object.getPrototypeOf(value), key) ? "inherited" : value[key](value, 1) : found);
      value[key] = 5;
    } catch (error) { log(kindOf(error)); }
  }
}
function show(value, depth) {
  if (value === null) return "null";
  switch (typeof value) {
    case "number": return Object.is(value, -0) ? "-0" : String(value);
    case "string": return JSON.stringify(value.length > 200 ? value.slice(0, 200) : value);
    case "bigint": return String(value) + "n";
    case "object": break;
    case "function": return "function";
    default: return String(value);
  }
  if (depth > 3) return "deep";
  const each = item => show(item, depth + 1);
  // The compiled engine leaves out methods that a program does not use, which only a list of them shows.
  if (Object.hasOwn(value, "constructor") && value.constructor?.prototype === value && !/^C\\d/.test(value.constructor.name)) return "prototype";
  if (Array.isArray(value)) return "[" + Array.from({ length: Math.min(value.length, 12) }, (_, index) => index in value ? each(value[index]) : "hole").join(", ") + "]" + value.length;
  if (value instanceof Map) return "Map{" + [...Map.prototype.entries.call(value)].slice(0, 12).map(([key, item]) => each(key) + " => " + each(item)).join(", ") + "}";
  if (value instanceof Set) return "Set{" + [...Set.prototype.values.call(value)].slice(0, 12).map(each).join(", ") + "}";
  if (value instanceof Error) return "error " + value.name;
  if (value instanceof Promise) return "promise";
  return "{" + Reflect.ownKeys(value).slice(0, 12).map(key => {
    const found = Object.getOwnPropertyDescriptor(value, key);
    return String(key) + (found ? (found.enumerable ? "" : "~") + (found.writable ? "" : "!") + ": " + ("value" in found ? each(found.value) : "accessor") : "?");
  }).join(", ") + "}";
}
`;
