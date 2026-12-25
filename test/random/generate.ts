// Writes random TypeScript programs which end, use no clock or chance, and give one right answer.
//
// Every decision is a number from `Choices`, and 0 always asks for the simplest thing. A failure
// shrinks by deleting and lowering numbers, because any list of numbers gives a valid program.

export class Choices {
  readonly made: number[] = [];
  private state: number;

  constructor(seed: number, private readonly given?: number[]) {
    this.state = seed >>> 0;
  }

  /** A whole number from 0 up to, but not including, `count`. */
  next(count: number): number {
    let value: number;
    if (this.given) {
      value = Math.min(this.given[this.made.length] ?? 0, count - 1);
    } else {
      this.state = (this.state + 0x6d2b79f5) | 0;
      let mixed = Math.imul(this.state ^ (this.state >>> 15), 1 | this.state);
      mixed = (mixed + Math.imul(mixed ^ (mixed >>> 7), 61 | mixed)) ^ mixed;
      value = Math.floor((((mixed ^ (mixed >>> 14)) >>> 0) / 4294967296) * count);
    }
    this.made.push(value);
    return value;
  }

  pick<T>(options: readonly T[]): T {
    return options[this.next(options.length)];
  }

  /** True once in `count` times. */
  chance(count: number): boolean {
    return this.next(count) === count - 1;
  }
}

/** Smaller lists of choices to try: without a run of them, or with one or a run of them lowered. */
export function* smaller(choices: number[]): Iterable<number[]> {
  for (let size = choices.length >> 1; size >= 1; size >>= 1) {
    for (let start = 0; start < choices.length; start += size) {
      yield [...choices.slice(0, start), ...choices.slice(start + size)];
      if (choices.slice(start, start + size).some(Boolean)) yield choices.map((choice, index) => index >= start && index < start + size ? 0 : choice);
    }
  }
  for (const [index, choice] of choices.entries()) if (choice > 1) for (const lower of new Set([1, choice >> 1, choice - 1])) yield choices.with(index, lower);
}

type Type =
  | { kind: "number" | "string" | "boolean" | "bigint" | "date" | "any" | "hidden" }
  | { kind: "array" | "set" | "optional" | "record"; of: Type }
  | { kind: "map"; key: Type; of: Type }
  | { kind: "object"; fields: { name: string; type: Type }[] }
  | { kind: "function"; parameters: Type[]; returns: Type }
  | { kind: "class"; class: Class };

type Class = { name: string; parameters: Type[]; fields: { name: string; type: Type }[]; methods: { name: string; type: Type & { kind: "function" } }[] };
type Variable = { name: string; type: Type; mutable: boolean };
type Body = { returns?: Type; loops: string[]; async: boolean; yields?: Type };

const number: Type = { kind: "number" };
const string: Type = { kind: "string" };
const boolean: Type = { kind: "boolean" };
const bigint: Type = { kind: "bigint" };
const date: Type = { kind: "date" };
const any: Type = { kind: "any" };
/** A plain function has no `this` of its own to read, and one of an outer method is out of its reach. */
const noThis: Variable = { name: "this", type: { kind: "hidden" }, mutable: false };
const array = (of: Type): Type => ({ kind: "array", of });

const numbers = ["0", "1", "2", "3", "-1", "10", "0.5", "-0", "7", "255", "-2.5", "1e3", "0.1", "2147483647", "-2147483648", "4294967296", "1e21", "1e-7", "9007199254740991", "NaN", "Infinity", "-Infinity"];
const strings = ["", "a", "b", "abc", "10", " 7 ", "0", "Hello, world", "a,b,,c", "-1.5e2", "true", "é", "ß", "日本", "😀!", "x\ny\t", "0x1f", "\"q\"", "aXbX", "\ud83d", "z".repeat(17)];
const patterns = ["/a/", "/b+/g", "/[a-c]+/gi", "/\\d+/g", "/(\\w)(\\w)/", "/^\\s*|\\s*$/g", "/(?<first>.)(?:X|,)/g", "/é|日/gu", "/(a|ab)(c|bcd)?$/", "/\\bw\\w+/y", "/[^\\w\\s]/u", "/(?<=l)l?o/g", "/a(?!b)/g"];
const replacements = ["", "_", "$&$&", "[$1]", "$$", "$`-$'"];
const keys = ["a", "b", "2", "10", "key", "-1", "", "01", "é", "length"];
const fieldNames = ["id", "name", "value", "items", "next", "size", "done", "2", "k v"];

function name(type: Type): string {
  switch (type.kind) {
    case "array": return `Array<${name(type.of)}>`;
    case "set": return `Set<${name(type.of)}>`;
    case "optional": return `${name(type.of)} | undefined`;
    case "record": return `Record<string, ${name(type.of)}>`;
    case "map": return `Map<${name(type.key)}, ${name(type.of)}>`;
    case "object": return `{ ${type.fields.map(field => `${property(field.name)}: ${name(field.type)}`).join("; ")} }`;
    case "function": return `((${type.parameters.map((parameter, index) => `p${index}: ${name(parameter)}`).join(", ")}) => ${name(type.returns)})`;
    case "class": return type.class.name;
    case "date": return "Date";
    default: return type.kind;
  }
}

const property = (key: string) => /^[A-Za-z]\w*$/.test(key) ? key : JSON.stringify(key);
const member = (key: string) => /^[A-Za-z]\w*$/.test(key) ? `.${key}` : `[${JSON.stringify(key)}]`;
const same = (a: Type, b: Type) => name(a) === name(b);

/** Whether a value can be turned into text without printing a function's source or a local time. */
const printable = (type: Type): boolean =>
  type.kind === "date" || type.kind === "function" ? false
    : type.kind === "map" ? printable(type.key) && printable(type.of)
    : type.kind === "object" ? type.fields.every(field => printable(field.type))
    : type.kind === "class" ? type.class.fields.every(field => printable(field.type))
    : "of" in type ? printable(type.of) : true;

class Generator {
  private lines: string[] = [];
  private indent = 1;
  private names = 0;
  private scopes: Variable[][] = [[]];
  private classes: Class[] = [];
  private bodies: Body[] = [];
  private statementsLeft = 24;

  constructor(private readonly choices: Choices) {}

  program(id: string): string {
    const async = this.choices.chance(4);
    this.bodies.push({ loops: [], async });
    this.block(3 + this.choices.next(10), 3);
    for (const variable of this.scopes[0]) this.line(`log(${variable.name});`);
    return `${async ? "async " : ""}function ${id}(log: (value: unknown) => void)${async ? ": Promise<void>" : ": void"} {\n${this.lines.join("\n")}\n}\n`;
  }

  private line(text: string) { this.lines.push("  ".repeat(this.indent) + text); }
  private fresh(prefix: string) { return `${prefix}${this.names++}`; }
  private get body() { return this.bodies.at(-1)!; }

  private declare(variable: Variable) { this.scopes.at(-1)!.push(variable); }

  /** Variables in reach, nearest first, without those a nearer one of the same name hides. */
  private visible(): Variable[] {
    const seen = new Set<string>();
    return this.scopes.toReversed().flatMap(scope => scope.toReversed())
      .filter(variable => !seen.has(variable.name) && seen.add(variable.name));
  }

  private variables(test: (type: Type) => boolean, mutable = false) {
    return this.visible().filter(variable => (!mutable || variable.mutable) && test(variable.type));
  }

  private scoped<T>(variables: Variable[], write: () => T): T {
    const classes = this.classes;
    this.classes = [...classes];
    this.scopes.push([...variables]);
    const result = write();
    this.scopes.pop();
    this.classes = classes;
    return result;
  }

  private within(open: string, close: string, variables: Variable[], write: () => void) {
    this.line(open);
    this.indent++;
    this.scoped(variables, write);
    this.indent--;
    this.line(close);
  }

  // Types

  private type(depth: number): Type {
    const simple = [number, string, boolean, number, string, any, bigint, date];
    if (depth <= 0) return this.choices.pick(simple);
    switch (this.choices.next(14)) {
      case 7: case 8: return array(this.type(depth - 1));
      case 9: return this.object(depth - 1);
      case 10: return { kind: "map", key: this.choices.pick([string, number]), of: this.type(depth - 1) };
      case 11: return { kind: "set", of: this.choices.pick([string, number, boolean]) };
      case 12: return { kind: "record", of: this.type(depth - 1) };
      case 13: {
        const of = this.type(depth - 1);
        return of.kind === "any" || of.kind === "optional" ? of : { kind: "optional", of };
      }
      default: return this.choices.pick(simple);
    }
  }

  private object(depth: number): Type {
    const fields = Array.from({ length: 1 + this.choices.next(4) }, () => ({ name: this.choices.pick(fieldNames), type: this.type(depth) }));
    return { kind: "object", fields: fields.filter((field, index) => fields.findIndex(other => other.name === field.name) === index) };
  }

  private functionType(): Type & { kind: "function" } {
    return { kind: "function", parameters: Array.from({ length: this.choices.next(4) }, () => this.type(1)), returns: this.type(1) };
  }

  // Expressions

  private literal(type: Type, depth: number): string {
    switch (type.kind) {
      case "number": return this.choices.pick(numbers);
      case "string": return JSON.stringify(this.choices.pick(strings));
      case "boolean": return this.choices.pick(["false", "true"]);
      case "bigint": return this.choices.pick(["0n", "1n", "-1n", "7n", "255n", "-128n", "9223372036854775807n", "123456789012345678901234567890n"]);
      case "date": return this.choices.pick(["new Date(0)", "new Date(Date.UTC(2024, 1, 29, 23, 59, 58, 7))", "new Date(-1)", "new Date(\"2021-12-31T23:59:59.999Z\")", "new Date(NaN)"]);
      case "any": return `(${this.choices.pick(["null", "undefined", "0", "\"\"", "\"5\"", "true", "NaN", "[]", "[3]", "{}", "[1, [2, null]]", "{ a: 1 }", "-3", "2n"])} as any)`;
      case "optional": return this.choices.chance(3) ? this.expression(type.of, depth) : "undefined";
      case "array": {
        const items = this.list(type.of, 4, depth);
        return items ? `[${items}]` : `([] as ${name(type)})`;
      }
      case "set": return `new Set<${name(type.of)}>([${this.list(type.of, 4, depth)}])`;
      case "map": return `new Map<${name(type.key)}, ${name(type.of)}>([${Array.from({ length: this.choices.next(4) }, () => `[${this.expression(type.key, 0)}, ${this.expression(type.of, depth)}]`).join(", ")}])`;
      case "record": {
        const entries = Array.from({ length: this.choices.next(4) }, () => this.choices.pick(keys));
        return `({ ${[...new Set(entries)].map(key => `${property(key)}: ${this.expression(type.of, depth)}`).join(", ")} } as ${name(type)})`;
      }
      case "object": return `({ ${type.fields.map(field => `${property(field.name)}: ${this.expression(field.type, depth)}`).join(", ")} })`;
      case "class": return `new ${type.class.name}(${type.class.parameters.map(parameter => this.expression(parameter, depth)).join(", ")})`;
      case "function": return this.arrow(type, depth);
    }
  }

  private list(type: Type, most: number, depth: number) {
    return Array.from({ length: this.choices.next(most) }, () => {
      const arrays = this.variables(other => other.kind === "array" && same(other.of, type));
      return arrays.length && this.choices.chance(6) ? `...${this.choices.pick(arrays).name}` : this.expression(type, depth);
    }).join(", ");
  }

  /** An arrow function whose parameters are in reach of its body. */
  private callback(parameters: Type[], returns: Type, depth: number): string {
    const variables = parameters.map(type => ({ name: this.fresh("p"), type, mutable: false }));
    const value = this.scoped(variables, () => this.expression(returns, depth));
    return `(${variables.map(variable => `${variable.name}: ${name(variable.type)}`).join(", ")}): ${name(returns)} => ${value.startsWith("{") ? `(${value})` : value}`;
  }

  /** A function value. Its body counts towards the program's fuel, because loops may call it. */
  private arrow(type: Type & { kind: "function" }, depth: number): string {
    const variables = type.parameters.map(type => ({ name: this.fresh("p"), type, mutable: this.choices.chance(3) }));
    const outer = this.lines, indent = this.indent;
    this.lines = [];
    this.indent = indent + 1;
    this.bodies.push({ returns: type.returns, loops: [], async: false });
    this.scoped(variables, () => {
      this.line("tick();");
      if (depth > 0) this.block(this.choices.next(3), depth - 1);
      this.line(`return ${this.expression(type.returns, depth)};`);
    });
    this.bodies.pop();
    const body = this.lines.join("\n");
    this.lines = outer;
    this.indent = indent;
    return `((${variables.map(variable => `${variable.name}: ${name(variable.type)}`).join(", ")}): ${name(type.returns)} => {\n${body}\n${"  ".repeat(indent)}})`;
  }

  expression(type: Type, depth: number): string {
    const variables = this.variables(other => same(other, type));
    const leaves = [() => this.literal(type, depth - 1), ...(variables.length ? [1, 2, 3].map(() => () => this.choices.pick(variables).name) : [])];
    if (depth <= 0) return this.choices.pick(leaves)();
    const inner = (of: Type) => this.expression(of, depth - 1);
    return this.choices.pick([...leaves, ...this.reads(type, inner), ...this.operations(type, inner, depth - 1)])();
  }

  /** Ways to read a value of a type out of the variables in reach. */
  private reads(type: Type, inner: (type: Type) => string): (() => string)[] {
    return this.visible().flatMap(({ name: from, type: source }): (() => string)[] => {
      switch (source.kind) {
        case "object": return source.fields.filter(field => same(field.type, type)).map(field => () => from + member(field.name));
        case "class": return [
          ...source.class.fields.filter(field => same(field.type, type)).map(field => () => from + member(field.name)),
          ...source.class.methods.filter(method => same(method.type.returns, type)).map(method => () => `${from}.${method.name}(${method.type.parameters.map(inner).join(", ")})`),
        ];
        case "function": return same(source.returns, type) ? [() => `${from}(${source.parameters.map(inner).join(", ")})`] : [];
        case "array": return same(source.of, type) ? [() => `(${from}[${this.choices.next(4)}] ?? ${inner(type)})`] : [];
        case "map": return same(source.of, type) ? [() => `(${from}.get(${inner(source.key)}) ?? ${inner(type)})`] : [];
        case "record": return same(source.of, type) ? [() => `(${from}[${JSON.stringify(this.choices.pick(keys.slice(0, 9)))}] ?? ${inner(type)})`] : [];
        case "optional": return same(source.of, type) ? [() => `(${from} ?? ${inner(type)})`] : [];
        default: return [];
      }
    });
  }

  private primitive() { return this.choices.pick([number, string, boolean, number, string]); }
  private small() { return this.choices.pick(["0", "1", "2", "3", "5", "-1", "-2"]); }

  private operations(type: Type, inner: (type: Type) => string, depth: number): (() => string)[] {
    const choose = () => `(${inner(boolean)} ? ${inner(type)} : ${inner(type)})`;
    switch (type.kind) {
      case "number": return [
        ...[1, 2, 3].map(() => () => `(${inner(number)} ${this.choices.pick(["+", "-", "*", "/", "%"])} ${inner(number)})`),
        // TypeScript reads `<< (` as the start of type arguments, so the right side starts with a sign.
        () => `(${inner(number)} ${this.choices.pick(["|", "&", "^", "<<", ">>", ">>>"])} +${inner(number).replace(/^(?=[+-])/, " ")})`,
        () => `${this.choices.pick(["(-", "(~", "(+", "(~~"])}(${inner(number)}))`,
        () => `Math.${this.choices.pick(["floor", "ceil", "round", "trunc", "abs", "sign", "sqrt", "clz32", "fround"])}(${inner(number)})`,
        () => `Math.${this.choices.pick(["min", "max", "imul"])}(${inner(number)}, ${inner(number)})`,
        () => `${inner(string)}.length`,
        () => `${inner(string)}.${this.choices.pick(["indexOf", "lastIndexOf"])}(${inner(string)})`,
        () => `${inner(string)}.charCodeAt(${this.small()})`,
        () => `(${inner(string)}.codePointAt(${this.small()}) ?? -1)`,
        () => `${inner(string)}.search(${this.choices.pick(patterns)})`,
        () => `${this.choices.pick(["Number", "parseFloat", "parseInt"])}(${inner(string)})`,
        // ten digits of base 36 are still exact
        () => `parseInt((${inner(string)}).slice(0, 10), ${this.choices.pick(["2", "10", "16", "36"])})`,
        () => `Number(${inner(this.choices.pick([boolean, bigint, date]))})`,
        () => `(${inner(date)} as any)["getUTC" + (${inner(boolean)} ? "Hours" : ${this.choices.pick(["\"Month\"", "\"FullYear\"", "\"Milli\" + \"seconds\""])})]()`,
        () => { const of = this.type(0); return `${inner(array(of))}.length`; },
        () => { const of = this.primitive(); return `${inner(array(of))}.${this.choices.pick(["indexOf", "lastIndexOf"])}(${inner(of)})`; },
        () => { const of = this.type(0); return `${inner(array(of))}.${this.choices.pick(["findIndex", "findLastIndex"])}(${this.callback([of], boolean, depth)})`; },
        () => { const of = this.type(0); return `${inner(array(of))}.${this.choices.pick(["reduce", "reduceRight"])}(${this.callback([number, of], number, depth)}, ${inner(number)})`; },
        () => `new Date(${inner(number)}).${this.choices.pick(["getTime", "getUTCDay", "getUTCMonth", "getUTCDate", "getUTCHours", "getUTCFullYear"])}()`,
        () => `(${inner(type)}, ${inner(type)})`,
        choose,
        ...this.variables(other => other.kind === "number", true).slice(0, 2).map(({ name }) => () => this.choices.pick([`${name}++`, `--${name}`, `(${name} += ${inner(number)})`])),
      ];
      case "string": return [
        ...[1, 2].map(() => () => `(${inner(string)} + ${inner(this.primitive())})`),
        () => `(${inner(number)} + ${inner(string)})`,
        () => `\`${this.choices.pick(["", "<", "\\u00e9 "])}\${${inner(this.primitive())}}${this.choices.pick(["", "-", ">"])}\${${inner(this.primitive())}}\``,
        () => `${inner(string)}.${this.choices.pick(["slice", "substring"])}(${this.small()}${this.choices.chance(2) ? `, ${this.small()}` : ""})`,
        () => `${inner(string)}.${this.choices.pick(["trim", "trimStart", "trimEnd", "toUpperCase", "toLowerCase", "normalize"])}()`,
        () => `${inner(string)}.${this.choices.pick(["padStart", "padEnd"])}(${this.choices.next(12)}, ${inner(string)})`,
        () => `${inner(string)}.repeat(${this.choices.pick(["0", "1", "2", "3", "-1"])})`,
        () => `${inner(string)}.charAt(${this.small()})`,
        () => `(${inner(string)}.at(${this.small()}) ?? ${inner(string)})`,
        () => `${inner(string)}.replace(${this.choices.pick([this.choices.pick(patterns), JSON.stringify(this.choices.pick(strings))])}, ${JSON.stringify(this.choices.pick(replacements))})`,
        () => `${inner(string)}.replaceAll(${this.choices.pick(patterns.filter(pattern => /\/\w*g\w*$/.test(pattern)))}, ${this.callback([string], string, depth)})`,
        () => `${inner(string)}.split(${this.choices.pick(["\"\"", "\",\"", "/[aX]/", "/(b)/"])}).join(${inner(string)})`,
        () => `(${inner(string)}.match(${this.choices.pick(patterns)})?.join("|") ?? ${inner(string)})`,
        () => `String(${inner(this.choices.pick([number, boolean, bigint, any]))})`,
        // past 2^53, engines may differ in the digits
        () => `Math.trunc((${inner(number)}) % 4294967296).toString(${this.choices.pick(["2", "16", "36"])})`,
        () => `(${inner(number)}).${this.choices.pick(["toFixed(2)", "toFixed(0)", "toString()", "toFixed(101)"])}`,
        () => `(typeof ${inner(any)})`,
        () => { const of = this.printableType(); return `(JSON.stringify(${inner(of)}) ?? "none")`; },
        () => `${inner(array(this.primitive()))}.join(${inner(string)})`,
        () => `[...${inner(string)}].${this.choices.pick(["reverse", "sort"])}().join("")`,
        () => `(${inner(string)} as any)[\`${this.choices.pick(["pad", "trim"])}\${${inner(boolean)} ? "Start" : "End"}\`](${this.choices.next(12)}, "-")`,
        () => `Object.${this.choices.pick(["keys", "entries"])}(${inner({ kind: "record", of: this.primitive() })}).join()`,
        () => `${inner(date)}.${this.choices.pick(["toISOString()", "toJSON()"])}`,
        () => `encodeURIComponent(${inner(string)})`,
        choose,
      ];
      case "boolean": return [
        ...[1, 2].map(() => () => { const of = this.choices.pick([number, string, bigint]); return `(${inner(of)} ${this.choices.pick(["===", "!==", "<", "<=", ">", ">="])} ${inner(of)})`; }),
        () => `(${inner(any)} ${this.choices.pick(["==", "!=", "===", "<", ">="])} ${inner(any)})`,
        () => `!${inner(this.choices.pick([boolean, number, string, any]))}`,
        () => `(typeof ${inner(this.type(1))} ${this.choices.pick(["===", "!==", "=="])} ${this.choices.pick(["\"object\"", "\"function\"", "\"undefined\"", "\"string\"", "\"number\""])})`,
        () => `(${inner(this.type(1))} ${this.choices.pick(["===", "!==", "==", "!="])} ${this.choices.pick(["null", "undefined"])})`,
        () => `(${inner(boolean)} ${this.choices.pick(["&&", "||"])} ${inner(boolean)})`,
        () => `${inner(string)}.${this.choices.pick(["includes", "startsWith", "endsWith"])}(${inner(string)})`,
        () => `${this.choices.pick(patterns)}.test(${inner(string)})`,
        () => { const of = this.type(0); return `${inner(array(of))}.${this.choices.pick(["some", "every"])}(${this.callback([of], boolean, depth)})`; },
        () => { const of = this.primitive(); return `${inner(array(of))}.includes(${inner(of)})`; },
        () => { const of = this.choices.pick([string, number]); return `${inner({ kind: "set", of })}.has(${inner(of)})`; },
        () => `(${JSON.stringify(this.choices.pick(keys))} in ${inner({ kind: "record", of: this.primitive() })})`,
        () => `Number.${this.choices.pick(["isInteger", "isSafeInteger", "isNaN", "isFinite"])}(${inner(number)})`,
        () => `Array.isArray(${inner(any)})`,
        () => `Object.is(${inner(number)}, ${inner(number)})`,
        choose,
      ];
      case "bigint": return [
        ...[1, 2].map(() => () => `(${inner(bigint)} ${this.choices.pick(["+", "-", "*", "/", "%", "&", "|", "^"])} ${inner(bigint)})`),
        () => `BigInt.${this.choices.pick(["asIntN", "asUintN"])}(${this.choices.pick(["8", "32", "64"])}, ${inner(bigint)})`,
        () => `BigInt(${inner(this.choices.pick([number, boolean]))})`,
        () => `(-${inner(bigint).replace(/^-/, "")})`,
        () => `(${inner(bigint)} ${this.choices.pick(["<<", ">>"])} ${this.choices.pick(["1n", "7n", "70n"])})`,
        choose,
      ];
      case "date": return [() => `new Date(${inner(number)})`, () => `new Date(${inner(date)}.getTime() + ${inner(number)})`, choose];
      case "any": return [
        () => `(${inner(this.printableType())} as any)`,
        () => `(${inner(this.printableType())} as any)`,
        () => `(${inner(any)} ${this.choices.pick(["+", "-", "*", "&&", "||", "??", "|"])} ${inner(any)} as any)`,
        () => `(${inner(any)}?.${this.choices.pick(["length", "a", "id", "[0]", "size"])} as any)`,
        () => `JSON.parse(JSON.stringify(${inner(this.printableType())}) ?? "null")`,
        choose,
      ];
      case "optional": return [
        () => inner(type.of),
        () => `${inner(array(type.of))}.${this.choices.pick([`at(${this.small()})`, "pop()", "shift()"])}`,
        () => `${inner(array(type.of))}.${this.choices.pick(["find", "findLast"])}(${this.callback([type.of], boolean, depth)})`,
        choose,
      ];
      case "array": return this.arrays(type, inner, depth, choose);
      case "object": return [
        ...this.variables(other => same(other, type)).slice(0, 2).map(({ name }) => () => {
          const field = this.choices.pick(type.fields);
          return this.choices.pick([`({ ...${name}, `, `Object.assign({}, ${name}, { `]).concat(`${property(field.name)}: ${inner(field.type)} }`, ")");
        }),
        choose,
      ];
      case "map": return [() => `new Map(${inner(type)})`, choose];
      case "set": return [() => `new Set<${name(type.of)}>(${inner(array(type.of))})`, choose];
      case "record": return [() => `(Object.fromEntries(Object.entries(${inner(type)}).${this.choices.pick(["reverse()", "slice(1)"])}) as ${name(type)})`, choose];
      case "function": return [() => `(${inner(type)}).bind(null)`, choose];
      default: return [choose];
    }
  }

  private printableType() {
    const type = this.type(1);
    return printable(type) ? type : number;
  }

  private arrays(type: Type & { of: Type }, inner: (type: Type) => string, depth: number, choose: () => string): (() => string)[] {
    const of = type.of;
    const order = of.kind === "number" ? "(a, b) => (a || 0) - (b || 0)" : of.kind === "string" ? "(a, b) => a.length - b.length" : undefined;
    return [
      () => { const from = this.type(0); return `${inner(array(from))}.map(${this.callback([from, number], of, depth)})`; },
      () => `${inner(type)}.filter(${this.callback([of], boolean, depth)})`,
      () => `${inner(type)}.slice(${this.small()}${this.choices.chance(2) ? `, ${this.small()}` : ""})`,
      () => `${inner(type)}.concat(${inner(type)})`,
      () => `(Array.prototype.concat(${inner(type)}, ${inner(type)}) as ${name(type)})`,
      () => `[...${inner(type)}, ...${inner(type)}]`,
      () => `Array.from({ length: ${this.choices.next(5)} }, (_: unknown, ${this.callback([number], of, depth).slice(1)})`,
      () => `new Array<${name(of)}>(${this.choices.next(4)}).fill(${inner(of)})`,
      () => `${inner(type)}.${this.choices.pick(["reverse()", "toReversed()", `toSpliced(${this.small()}, 1)`, `splice(${this.small()}, 2)`, `splice(1, 0, ${inner(of)})`])}`,
      () => { const from = this.type(0); return `${inner(array(from))}.flatMap(${this.callback([from], type, depth)})`; },
      ...(order ? [() => `${inner(type)}.${this.choices.pick(["sort", "toSorted"])}(${this.choices.pick(["", order])})`] : []),
      ...(of.kind === "string" ? [() => `${inner(string)}.split(${this.choices.pick(["\"\"", "\",\"", "/[aX]/", "/(b)/"])})`, () => `Object.keys(${inner({ kind: "record", of: number })})`] : []),
      ...(of.kind === "number" || of.kind === "string" ? [() => `[...${inner({ kind: "set", of })}]`, () => `[...${inner({ kind: "map", key: of, of: number })}.keys()]`] : []),
      choose,
    ];
  }

  // Statements

  private block(count: number, depth: number) {
    for (let index = 0; index < count && this.statementsLeft > 0; index++) this.statement(depth);
  }

  /** Stops a program whose text or lists keep growing. */
  private limit(variable: string, type: Type) {
    if (type.kind === "string" || type.kind === "array") this.line(`fits(${variable}.length);`);
    else if (type.kind === "bigint") this.line(`fits(Number(BigInt.asUintN(1, ${variable} >> 400n)) * 1000);`);
  }

  private statement(depth: number) {
    this.statementsLeft--;
    const simple = [
      () => this.declaration(), () => this.declaration(), () => this.declaration(),
      () => this.line(`log(${this.expression(this.type(1), 2)});`),
      () => this.assignment(), () => this.assignment(), () => this.mutation(), () => this.mutation(),
      () => this.destructuring(),
    ];
    const nested = [
      () => this.condition(depth), () => this.condition(depth),
      () => this.loop(depth), () => this.loop(depth), () => this.loop(depth),
      () => this.choice(depth), () => this.attempt(depth), () => this.exit(),
      () => this.functionDeclaration(depth), () => this.closures(), () => this.component(), () => this.generator(depth), () => this.classDeclaration(depth),
      ...(this.body.async ? [() => this.waiting(depth), () => this.waiting(depth)] : []),
      () => this.within("{", "}", [], () => this.block(1 + this.choices.next(3), depth - 1)),
    ];
    this.choices.pick(depth > 0 ? [...simple, ...nested] : simple)();
  }

  private declaration() {
    const type = this.choices.chance(8) ? this.functionType() : this.classes.length && this.choices.chance(3) ? { kind: "class", class: this.choices.pick(this.classes) } as const : this.type(2);
    const value = this.expression(type, 3);
    const mutable = type.kind !== "function" && this.choices.chance(2);
    // A name can hide one of an outer block.
    const outer = this.scopes.length > 1 ? this.scopes.slice(0, -1).flat().filter(variable => variable.name !== "this" && !this.scopes.at(-1)!.some(other => other.name === variable.name) && !new RegExp(`\\b${variable.name}\\b`).test(value)) : [];
    const variable = outer.length && this.choices.chance(8) && !this.lines.slice(this.blockStart()).some(line => outer.some(other => new RegExp(`\\b${other.name}\\b`).test(line))) ? this.choices.pick(outer).name : this.fresh("v");
    this.line(`${mutable ? "let" : "const"} ${variable}: ${name(type)} = ${value};`);
    this.declare({ name: variable, type, mutable });
    this.limit(variable, type);
  }

  private blockStart() {
    const indent = "  ".repeat(this.indent);
    const start = this.lines.findLastIndex(line => !line.startsWith(indent));
    return start < 0 ? 0 : start;
  }

  private assignment() {
    const variables = this.variables(type => type.kind !== "function", true);
    if (!variables.length) return this.declaration();
    const { name: target, type } = this.choices.pick(variables);
    const operators = type.kind === "number" ? ["=", "+=", "-=", "*=", "/=", "%=", "|=", "<<=", ">>>=", "&&=", "||="]
      : type.kind === "string" ? ["=", "+=", "||=", "&&="] : type.kind === "bigint" ? ["=", "+=", "-=", "*="]
      : type.kind === "boolean" ? ["=", "&&=", "||="] : type.kind === "optional" || type.kind === "any" ? ["=", "??="] : ["="];
    this.line(`${target} ${this.choices.pick(operators)} ${this.expression(type, 2)};`);
    this.limit(target, type);
  }

  private mutation() {
    const variables = this.variables(type => ["array", "map", "set", "record", "object", "class"].includes(type.kind));
    if (!variables.length) return this.declaration();
    const { name: target, type } = this.choices.pick(variables);
    switch (type.kind) {
      case "array":
        this.line(this.choices.pick([
          () => `${target}.push(${this.expression(type.of, 2)});`,
          () => `${target}.unshift(${this.expression(type.of, 2)});`,
          () => `if (${target}.length > 1) ${target}[1] = ${this.expression(type.of, 2)};`,
          () => `${target}[${target}.length] = ${this.expression(type.of, 2)};`,
          () => `${target}.length = Math.min(${target}.length, 2);`,
          () => `log(${target}.pop());`,
          () => `${target}.reverse();`,
        ])());
        return this.limit(target, type);
      case "map": return this.line(this.choices.pick([
        () => `${target}.set(${this.expression(type.key, 1)}, ${this.expression(type.of, 2)});`,
        () => `log(${target}.delete(${this.expression(type.key, 1)}));`,
        () => `${target}.forEach((value, key) => log([key, value]));`,
      ])());
      case "set": return this.line(this.choices.pick([
        () => `${target}.add(${this.expression(type.of, 1)});`,
        () => `log(${target}.delete(${this.expression(type.of, 1)}));`,
      ])());
      case "record": return this.line(this.choices.pick([
        () => `${target}[${JSON.stringify(this.choices.pick(keys))}] = ${this.expression(type.of, 2)};`,
        () => `delete ${target}[${JSON.stringify(this.choices.pick(keys))}];`,
      ])());
      case "object": case "class": {
        const fields = type.kind === "object" ? type.fields : type.class.fields;
        if (!fields.length) return this.declaration();
        const field = this.choices.pick(fields);
        const place = target + member(field.name);
        this.line(field.type.kind === "number" && this.choices.chance(2) ? `${place}${this.choices.pick(["++", " += 2", " *= -1"])};` : `${place} = ${this.expression(field.type, 2)};`);
        return this.limit(place, field.type);
      }
    }
  }

  private destructuring() {
    const type = this.choices.chance(2) ? this.object(1) : array(this.type(0));
    const value = this.expression(type, 2);
    if (type.kind === "object") {
      const rest = type.fields.length > 1 && this.choices.chance(2);
      const taken = type.fields.slice(0, rest ? 1 : undefined).map(field => ({ field, name: this.fresh("v") }));
      const other = this.fresh("v");
      this.line(`const { ${[...taken.map(({ field, name }) => `${property(field.name)}: ${name}`), ...(rest ? [`...${other}`] : [])].join(", ")} }: ${name(type)} = ${value};`);
      for (const { field, name } of taken) this.declare({ name, type: field.type, mutable: false });
      if (rest) this.declare({ name: other, type: { kind: "object", fields: type.fields.slice(1) }, mutable: false });
    } else if (type.kind === "array") {
      const [first, second, rest] = [this.fresh("v"), this.fresh("v"), this.fresh("v")];
      const fallback = this.expression(type.of, 1);
      this.line(`let [${first} = ${fallback}, ${this.choices.chance(3) ? ", " : ""}${second}, ...${rest}]: ${name(type)} = ${value};`);
      this.declare({ name: first, type: type.of, mutable: true });
      this.declare({ name: second, type: type.of.kind === "any" ? any : { kind: "optional", of: type.of }, mutable: false });
      this.declare({ name: rest, type, mutable: true });
    }
  }

  private condition(depth: number) {
    const test = this.expression(this.choices.pick([boolean, boolean, number, string, any]), 2);
    this.within(`if (${test}) {`, this.choices.chance(2) ? "} else {" : "}", [], () => this.block(1 + this.choices.next(3), depth - 1));
    if (this.lines.at(-1)!.endsWith("else {")) {
      this.lines.pop();
      this.within("} else {", "}", [], () => this.block(1 + this.choices.next(2), depth - 1));
    }
  }

  private loop(depth: number) {
    const index = this.fresh("i");
    const body = (label: string) => () => {
      this.line("tick();");
      this.body.loops.push(label);
      this.block(1 + this.choices.next(3), depth - 1);
      this.body.loops.pop();
    };
    const label = this.fresh("loop");
    switch (this.choices.next(6)) {
      case 0: return this.within(`${label}: for (let ${index} = 0; ${index} < ${1 + this.choices.next(5)}; ${index}++) {`, "}", [{ name: index, type: number, mutable: false }], body(label));
      case 1: {
        const type = this.type(1);
        return this.within(`${label}: for (const ${index} of [...${this.expression(array(type), 2)}]) {`, "}", [{ name: index, type, mutable: false }], body(label));
      }
      case 2: return this.within(`${label}: for (const ${index} in ${this.expression({ kind: "record", of: number }, 2)}) {`, "}", [{ name: index, type: string, mutable: false }], body(label));
      case 3: {
        const type = this.type(0), key = this.choices.pick([string, number]), value = this.fresh("i");
        return this.within(`${label}: for (const [${index}, ${value}] of new Map(${this.expression({ kind: "map", key, of: type }, 2)})) {`, "}", [{ name: index, type: key, mutable: false }, { name: value, type, mutable: false }], body(label));
      }
      case 4:
        this.line(`let ${index}: number = ${this.choices.next(6)};`);
        this.within(`${label}: while (${index}-- > 0) {`, "}", [], body(label));
        return this.declare({ name: index, type: number, mutable: false });
      default:
        this.line(`let ${index}: number = 0;`);
        this.within(`${label}: do {`, `} while (++${index} < ${this.choices.next(5)});`, [], body(label));
        return this.declare({ name: index, type: number, mutable: false });
    }
  }

  private choice(depth: number) {
    const type = this.choices.pick([number, string]);
    const cases = [...new Set(Array.from({ length: 1 + this.choices.next(3) }, () => this.literal(type, 0)))];
    this.within(`switch (${this.expression(type, 2)}) {`, "}", [], () => {
      for (const value of [...cases, "default"]) {
        this.within(value === "default" ? "default: {" : `case ${value}: {`, "}", [], () => this.block(1 + this.choices.next(2), depth - 1));
        if (!this.choices.chance(3)) this.line("break;");
      }
    });
  }

  private attempt(depth: number) {
    const error = this.fresh("e");
    const kind = this.choices.next(3);
    this.within("try {", kind === 1 ? "} finally {" : "} catch (" + error + ": any) {", [], () => this.block(1 + this.choices.next(3), depth - 1));
    this.lines.pop();
    if (kind !== 1) this.within(`} catch (${error}: any) {`, "}", [], () => {
      this.line(`log(${error}?.name ?? ${error});`);
      this.block(this.choices.next(2), depth - 1);
    });
    if (kind === 0) return;
    if (kind === 2) this.lines.pop();
    this.within("} finally {", "}", [], () => this.block(1 + this.choices.next(2), depth - 1));
  }

  private exit() {
    const { loops, returns, yields } = this.body;
    const test = this.expression(boolean, 2);
    const thrown = () => `throw ${this.choices.pick(["new Error(\"stop\")", "new TypeError(\"wrong\")", "\"text\"", "42"])};`;
    const options = [
      ...loops.flatMap((label, index) => index === loops.length - 1 ? [`break;`, `continue;`] : [`break ${label};`, `continue ${label};`]).map(text => () => text),
      ...(returns ? [() => `return ${this.expression(returns, 2)};`] : []),
      ...(yields ? [() => `yield ${this.expression(yields, 2)};`] : []),
      thrown,
    ];
    this.line(`if (${test}) ${this.choices.pick(options)()}`);
  }

  private functionBody(type: Type & { kind: "function" }, parameters: Variable[], depth: number, async = false) {
    this.indent++;
    this.bodies.push({ returns: type.returns, loops: [], async });
    this.scoped([noThis, ...parameters], () => {
      this.line("tick();");
      this.block(1 + this.choices.next(3), depth - 1);
      this.line(`return ${this.expression(type.returns, 2)};`);
    });
    this.bodies.pop();
    this.indent--;
  }

  private parameters(type: Type & { kind: "function" }) {
    const variables = type.parameters.map(type => ({ name: this.fresh("p"), type, mutable: this.choices.chance(3) }));
    const last = variables.at(-1);
    return { variables, text: variables.map(variable => `${variable.name}: ${name(variable.type)}${variable === last && this.choices.chance(3) ? ` = ${this.literal(variable.type, 0)}` : ""}`).join(", ") };
  }

  private functionDeclaration(depth: number) {
    const type = this.functionType(), id = this.fresh("f");
    const { variables, text } = this.parameters(type);
    this.line(`${this.choices.chance(3) ? `const ${id} = function` : `function ${id}`}(${text}): ${name(type.returns)} {`);
    this.functionBody(type, variables, depth);
    this.line("}");
    this.declare({ name: id, type, mutable: false });
    if (this.choices.chance(3)) this.recursion();
  }

  private recursion() {
    const id = this.fresh("f"), type = this.choices.pick([number, string, array(number)]);
    const [count, value] = [this.fresh("p"), this.fresh("p")];
    this.line(`function ${id}(${count}: number, ${value}: ${name(type)}): ${name(type)} {`);
    this.indent++;
    this.scoped([noThis, { name: count, type: number, mutable: false }, { name: value, type, mutable: false }], () => {
      this.line("tick();");
      this.limit(value, type);
      this.line(`if (${count} <= 0) return ${this.expression(type, 1)};`);
      this.line(`return ${id}(${count} - 1, ${this.expression(type, 2)});`);
    });
    this.indent--;
    this.line("}");
    this.line(`log(${id}(${1 + this.choices.next(5)}, ${this.expression(type, 1)}));`);
  }

  /** Functions which outlive the turn of the loop that made them. */
  private closures() {
    const list = this.fresh("v"), index = this.fresh("i"), type = this.type(0);
    this.line(`const ${list}: Array<() => ${name(type)}> = [];`);
    this.within(`for (let ${index} = 0; ${index} < ${1 + this.choices.next(4)}; ${index}++) {`, "}", [{ name: index, type: number, mutable: false }], () => {
      if (this.choices.chance(2)) this.declaration();
      if (this.choices.chance(3)) this.early(index);
      this.line(`${list}.push(${this.callback([], type, 2)});`);
    });
    this.line(`for (const each of ${list}) log(each());`);
  }

  /**
   * What React Compiler makes of a component: it does its work again only when what it read has changed.
   * It reads nothing that may be NaN, which the compiled engine takes for unchanged.
   */
  private component() {
    const id = this.fresh("f"), store = this.fresh("v"), slots = this.fresh("s");
    const parameters = Array.from({ length: 1 + this.choices.next(2) }, () => ({ name: this.fresh("p"), type: this.choices.pick([string, boolean, bigint, date, array(number)]), mutable: false }));
    const results = Array.from({ length: 1 + this.choices.next(3) }, () => ({ name: this.fresh("r"), type: this.type(1), mutable: false }));
    const type = `[${results.map(result => name(result.type)).join(", ")}]`;
    let count = 0;
    const lines = this.lines;
    this.lines = [];
    this.indent++;
    this.scoped([noThis, ...parameters], () => {
      this.line("tick();");
      for (const result of results) {
        const read = this.choices.chance(4) ? [] : this.visible().filter(({ name, type }) => /^[pr]/.test(name) && !["number", "any", "optional"].includes(type.kind) && this.choices.chance(2));
        const first = count, last = count += Math.max(read.length, 1);
        const changed = read.map(({ name }, index) => `${slots}[${first + index}] !== ${name}`).join(" || ") || `${slots}[${first}] === Symbol.for("empty")`;
        this.line(`let ${result.name}: ${name(result.type)};`);
        this.within(`if (${changed}) {`, "}", [], () => {
          this.line(`${result.name} = ${this.expression(result.type, 2)};`);
          read.forEach(({ name }, index) => this.line(`${slots}[${first + index}] = ${name};`));
          this.line(`${slots}[${read.length ? last : first}] = ${result.name};`);
        });
        this.lines[this.lines.length - 1] += ` else ${result.name} = ${slots}[${read.length ? last : first}];`;
        if (read.length) count++;
        this.declare(result);
      }
      this.line(`return [${results.map(result => result.name).join(", ")}];`);
    });
    this.indent--;
    const body = this.lines;
    this.lines = lines;
    this.line(`const ${store}: Store = {};`);
    this.line(`function ${id}(${parameters.map(({ name: id, type }) => `${id}: ${name(type)}`).join(", ")}): ${type} {`);
    this.line(`  const ${slots} = remember(${store}, ${count});`);
    this.lines.push(...body);
    this.line("}");
    for (let calls = 2 + this.choices.next(3); calls > 0; calls--) this.line(`log(${id}(${parameters.map(({ type }) => this.expression(type, 1)).join(", ")}));`);
  }

  /** A closure made before the bindings it reads, one destructured and written afterwards. */
  private early(index: string) {
    const [read, value, other, made] = [this.fresh("f"), this.fresh("v"), this.fresh("v"), this.fresh("C")];
    this.line(`const ${read} = (): string => [${value}, ${other}, ${made}.name].join();`);
    this.line(`let { a: ${value} = 1 } = { a: ${index} };`);
    this.line(`class ${made} { static count = 0; #next(): number { return ++${made}.count; } constructor() { this.#next(); } }`);
    this.line(`const ${other}: number = ${this.expression(number, 1)};`);
    this.line(`log([${read}(), new ${made}() instanceof ${made}, ${made}.count]);`);
    this.line(`${value} += 10;`);
    this.line(`log(${read}());`);
  }

  private generator(depth: number) {
    const id = this.fresh("g"), type = this.type(0), index = this.fresh("i");
    this.within(`function* ${id}(): Generator<${name(type)}, void> {`, "}", [noThis], () => {
      this.bodies.push({ loops: [], async: false, yields: type });
      this.within(`for (let ${index} = 0; ${index} < ${1 + this.choices.next(4)}; ${index}++) {`, "}", [{ name: index, type: number, mutable: false }], () => {
        this.line("tick();");
        this.block(this.choices.next(2), depth - 1);
        this.line(`yield ${this.expression(type, 2)};`);
      });
      this.bodies.pop();
    });
    if (this.choices.chance(2)) this.line(`for (const each of ${id}()) { log(each); ${this.choices.pick(["", "break;"])} }`);
    else {
      const values = this.fresh("v");
      this.line(`const ${values}: ${name(array(type))} = [...${id}()];`);
      this.declare({ name: values, type: array(type), mutable: false });
    }
  }

  private classDeclaration(depth: number) {
    const parent = this.classes.length && this.choices.chance(2) ? this.choices.pick(this.classes) : undefined;
    const id = this.fresh("C");
    const fields = Array.from({ length: 1 + this.choices.next(3) }, () => ({ name: this.fresh("m"), type: this.type(1) }));
    const made: Class = { name: id, parameters: [this.type(0)], fields: [...parent?.fields ?? [], ...fields], methods: [...parent?.methods ?? []] };
    const parameter = { name: this.fresh("p"), type: made.parameters[0], mutable: false };
    this.within(`class ${id}${parent ? ` extends ${parent.name}` : ""} {`, "}", [noThis], () => {
      for (const field of fields) this.line(`${field.name}: ${name(field.type)} = ${this.expression(field.type, 1)};`);
      this.line(`#hidden: number = ${this.choices.next(5)};`);
      this.line(`static made: number = 0;`);
      this.within(`constructor(${parameter.name}: ${name(parameter.type)}) {`, "}", [parameter], () => {
        if (parent) this.line(`super(${parent.parameters.map(type => this.expression(type, 1)).join(", ")});`);
        this.line(`${id}.made++;`);
        const field = this.choices.pick(fields);
        this.line(`this.${field.name} = ${this.expression(field.type, 1)};`);
      });
      this.line(`get hidden(): number { return this.#hidden++; }`);
      const replaced = parent?.methods.length && this.choices.chance(2) ? this.choices.pick(parent.methods) : undefined;
      const type = replaced?.type ?? this.functionType(), method = replaced?.name ?? this.fresh("m");
      const { variables, text } = this.parameters(replaced ? { ...type, parameters: type.parameters } : type);
      this.line(`${method}(${text}): ${name(type.returns)} {`);
      // `this` is in reach as a variable, without the method itself, which could call itself for ever.
      this.functionBody(type, [...variables, { name: "this", type: { kind: "class", class: { ...made, methods: [] } }, mutable: false }], depth);
      this.line("}");
      if (!replaced) made.methods.push({ name: method, type });
    });
    this.classes.push(made);
    const value = this.fresh("v");
    this.line(`const ${value}: ${id} = ${this.literal({ kind: "class", class: made }, 1)};`);
    this.declare({ name: value, type: { kind: "class", class: made }, mutable: false });
    this.line(`log([${value}.hidden, ${value}.hidden, ${id}.made, ${value} instanceof ${parent?.name ?? id}]);`);
  }

  private waiting(depth: number) {
    const type = this.type(1), value = this.fresh("v");
    switch (this.choices.next(3)) {
      case 0:
        this.line(`const ${value}: ${name(type)} = await ${this.expression(type, 2)};`);
        break;
      case 1: {
        const id = this.fresh("f"), made = { kind: "function", parameters: [this.type(0)], returns: type } as const;
        const { variables, text } = this.parameters(made);
        this.line(`async function ${id}(${text}): Promise<${name(type)}> {`);
        this.functionBody(made, variables, depth, true);
        this.line("}");
        this.line(`const ${value}: ${name(type)} = await ${id}(${this.expression(made.parameters[0], 1)});`);
        break;
      }
      default: {
        const all = this.fresh("v");
        this.line(`const ${all}: ${name(array(type))} = await Promise.all([${this.expression(type, 1)}, Promise.resolve(${this.expression(type, 1)})]);`);
        this.declare({ name: all, type: array(type), mutable: false });
        return;
      }
    }
    this.declare({ name: value, type, mutable: false });
  }
}

export const program = (choices: Choices, id: string) => new Generator(choices).program(id);

/** Runs programs one after another and posts what they logged. */
export function script(programs: { id: string; source: string }[]): string {
  return `${prelude}
${programs.map(program => program.source).join("\n")}
(async () => {
  const output: string[][] = [];
  for (const program of [${programs.map(program => program.id).join(", ")}] as ((log: (value: unknown) => void) => unknown)[]) {
    const lines: string[] = [];
    fuel = 20000;
    try {
      await program(value => { if (lines.length < 500) lines.push(show(value, 0)); });
      lines.push("end");
    } catch (error: any) {
      lines.push("throws " + show(error?.name ?? error, 0));
    }
    output.push(lines);
  }
  __inkPost(JSON.stringify(output));
})();
`;
}

const prelude = `declare function __inkPost(text: string): void;
declare function __inkSlots(slots: any[]): any[];
interface Store { slots?: any[] }
function remember(store: Store, size: number): any[] {
  const slots = store.slots ??= Array.from({ length: size }, () => Symbol.for("empty"));
  return typeof __inkSlots === "function" ? __inkSlots(slots) : slots;
}
let fuel = 0;
function tick(): void { if (--fuel < 0) throw new Error("fuel"); }
function fits(size: number): void { if (size > 500) { fuel = 0; throw new Error("size"); } }
function show(value: any, depth: number): string {
  if (value === null) return "null";
  switch (typeof value) {
    case "number": return Object.is(value, -0) ? "-0" : String(value);
    case "string": return JSON.stringify(value);
    case "bigint": return String(value) + "n";
    case "object": break;
    case "function": return "function";
    default: return String(value);
  }
  if (depth > 5) return "deep";
  const each = (item: any) => show(item, depth + 1);
  if (Array.isArray(value)) return "[" + Array.from(value, (item, index) => index in value ? each(item) : "hole").join(", ") + "]";
  if (value instanceof Map) return "Map{" + [...value].map(([key, item]) => each(key) + " => " + each(item)).join(", ") + "}";
  if (value instanceof Set) return "Set{" + [...value].map(each).join(", ") + "}";
  if (value instanceof Date) return "Date(" + String(value.getTime()) + ")";
  if (value instanceof Error) return value.name + "(" + value.message + ")";
  return "{" + Object.keys(value).map(key => JSON.stringify(key) + ": " + each(value[key])).join(", ") + "}";
}
`;
