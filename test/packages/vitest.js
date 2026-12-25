// The parts of Vitest that the published test files use. Snapshots are formatted by
// pretty-format, as Vitest formats them.
import { format, plugins } from "pretty-format";

export const tests = [];
const prefix = [];
// Hooks apply to the tests declared after them.
let hooks = { before: [], after: [] };

export function test(name, body) {
  if (typeof body !== "function") return;
  const { before, after } = hooks;
  tests.push({
    name: [...prefix, name].join(" > "),
    async body() {
      for (const hook of before) await hook();
      try {
        await body();
      } finally {
        for (const hook of after) await hook();
      }
    },
  });
}
export const it = test;
test.skip = test.todo = () => {};
test.each = (rows) => (name, body) =>
  rows.forEach((row, index) => test(`${name} ${index}`, () => body(...(Array.isArray(row) ? row : [row]))));
export function describe(name, body) {
  const outer = hooks;
  prefix.push(name);
  body();
  prefix.pop();
  hooks = outer;
}
export const beforeEach = (hook) => (hooks = { ...hooks, before: [...hooks.before, hook] });
export const afterEach = (hook) => (hooks = { ...hooks, after: [...hooks.after, hook] });
describe.skip = () => {};

// Type assertions have no runtime effect.
const types = new Proxy(function () {}, {
  get: (_, key) => (key === "then" ? undefined : types),
  apply: () => types,
});
export const expectTypeOf = () => types;
export const assertType = () => {};
export const vi = {
  fn(implementation = () => {}) {
    const mock = (...args) => {
      mock.mock.calls.push(args);
      return implementation(...args);
    };
    mock.mock = { calls: [] };
    return mock;
  },
};

const keys = (value) =>
  [...Object.keys(value), ...Object.getOwnPropertySymbols(value)].filter((key) => value[key] !== undefined);
const tag = (value) => Object.prototype.toString.call(value);

function equals(a, b, strict, seen = new Map()) {
  if (b && b.asymmetric) return b.asymmetric(a);
  if (Object.is(a, b)) return true;
  if (typeof a !== "object" || typeof b !== "object" || !a || !b || tag(a) !== tag(b)) return false;
  if (seen.get(a) === b) return true;
  seen.set(a, b);
  if (strict && Object.getPrototypeOf(a) !== Object.getPrototypeOf(b)) return false;
  if (a instanceof Date) return Object.is(a.getTime(), b.getTime());
  if (a instanceof RegExp) return String(a) === String(b);
  if (a instanceof Error) return a.message === b.message && a.name === b.name;
  if (a instanceof Map) {
    return a.size === b.size && [...a].every(([key, value]) =>
      b.has(key)
        ? equals(value, b.get(key), strict, seen)
        : [...b].some(([other, expected]) => equals(key, other, strict, seen) && equals(value, expected, strict, seen)));
  }
  if (a instanceof Set) return a.size === b.size && [...a].every((value) => b.has(value) || [...b].some((other) => equals(value, other, strict, seen)));
  if (ArrayBuffer.isView(a)) return a.length === b.length && a.every((value, index) => Object.is(value, b[index]));
  if (Array.isArray(a) && a.length !== b.length) return false;
  const left = strict ? Object.keys(a) : keys(a);
  const right = strict ? Object.keys(b) : keys(b);
  return left.length === right.length && left.every((key) => right.includes(key) && equals(a[key], b[key], strict, seen));
}

function includes(object, subset) {
  if (typeof subset !== "object" || !subset || subset instanceof Date || subset instanceof RegExp) return equals(object, subset);
  if (typeof object !== "object" || !object) return false;
  if (Array.isArray(subset) && object.length !== subset.length) return false;
  return Object.keys(subset).every((key) => key in object && includes(object[key], subset[key]));
}

const serialise = (value) =>
  format(value, {
    escapeRegex: true,
    printFunctionName: false,
    printBasicPrototype: false,
    escapeString: false,
    plugins: [plugins.DOMElement, plugins.DOMCollection, plugins.Immutable, plugins.AsymmetricMatcher],
  });

function unindent(snapshot) {
  const lines = snapshot.split("\n");
  if (lines.length <= 2 || lines[0].trim() !== "" || lines.at(-1).trim() !== "") return snapshot.trim();
  const indentation = lines[1].match(/^[ \t]*/)[0];
  return lines.slice(1, -1).map((line) => line.slice(indentation.length)).join("\n");
}

class AssertionError extends Error {
  name = "AssertionError";
}

function thrownMatches(error, expected) {
  if (expected === undefined) return true;
  if (typeof expected === "string") return String(error?.message ?? error).includes(expected);
  if (expected instanceof RegExp) return expected.test(String(error?.message ?? error));
  if (typeof expected === "function") return error instanceof expected;
  return error?.message === expected.message;
}

const matchers = {
  toBe: (value, expected) => Object.is(value, expected),
  toEqual: (value, expected) => equals(value, expected, false),
  toStrictEqual: (value, expected) => equals(value, expected, true),
  toMatchObject: (value, expected) => includes(value, expected),
  toBeInstanceOf: (value, expected) => value instanceof expected,
  toBeUndefined: (value) => value === undefined,
  toBeDefined: (value) => value !== undefined,
  toBeFunction: (value) => typeof value === "function",
  toBeTypeOf: (value, expected) => typeof value === expected,
  toHaveLength: (value, length) => value?.length === length,
  toContain: (value, item) => value.includes(item),
  toMatch: (value, pattern) => (typeof pattern === "string" ? value.includes(pattern) : pattern.test(value)),
  toHaveProperty(value, path, ...expected) {
    let at = value;
    for (const key of Array.isArray(path) ? path : path.split(".")) {
      if (at === null || at === undefined || !(key in Object(at))) return false;
      at = at[key];
    }
    return !expected.length || equals(at, expected[0]);
  },
  toBeGreaterThan: (value, other) => value > other,
  toBeLessThan: (value, other) => value < other,
  toBeLessThanOrEqual: (value, other) => value <= other,
  toHaveBeenCalledOnce: (value) => value.mock.calls.length === 1,
  toMatchInlineSnapshot: (value, snapshot) => serialise(value).trim() === unindent(snapshot),
};

function assertion(value, negated) {
  const fail = (matcher, expected) => {
    let detail = "";
    try {
      detail = ` ${serialise(value).slice(0, 300)} / ${expected.map((e) => serialise(e).slice(0, 300))}`;
    } catch {}
    throw new AssertionError(`${negated ? "not." : ""}${matcher}${detail}`);
  };
  const check = (matcher, passed, expected) => {
    if (passed === negated) fail(matcher, expected);
  };
  const result = {};
  for (const [name, matches] of Object.entries(matchers)) {
    result[name] = (...expected) => check(name, matches(value, ...expected), expected);
  }
  const throwing = (name, matches) => (...expected) => {
    let threw = false;
    let error = value;
    if (typeof value === "function") {
      try {
        value();
      } catch (thrown) {
        threw = true;
        error = thrown;
      }
    } else threw = true;
    check(name, threw && matches(error, expected[0]), threw ? [error, ...expected] : expected);
  };
  result.toThrow = result.toThrowError = throwing("toThrow", thrownMatches);
  result.toThrowErrorMatchingInlineSnapshot = throwing(
    "toThrowErrorMatchingInlineSnapshot",
    (error, snapshot) => serialise(error).trim() === unindent(snapshot),
  );
  return result;
}

export function expect(value) {
  const result = assertion(value, false);
  result.not = assertion(value, true);
  const settled = (promise, rejected) => {
    const deferred = {};
    const build = (negated) =>
      new Proxy({}, {
        get: (_, name) => async (...args) => {
          let outcome;
          let failed = false;
          try {
            outcome = await (typeof promise === "function" ? promise() : promise);
          } catch (error) {
            outcome = error;
            failed = true;
          }
          if (failed !== rejected) throw new AssertionError(`expected the promise to be ${rejected ? "rejected" : "resolved"}: ${String(outcome).slice(0, 300)}`);
          // A rejection is already thrown, so `toThrow` inspects the reason itself.
          const target = rejected && name.startsWith("toThrow") ? () => { throw outcome; } : outcome;
          return assertion(target, negated)[name](...args);
        },
      });
    Object.assign(deferred, { not: build(true) });
    return new Proxy(deferred, { get: (target, name) => (name === "not" ? target.not : build(false)[name]) });
  };
  Object.defineProperty(result, "resolves", { get: () => settled(value, false) });
  Object.defineProperty(result, "rejects", { get: () => settled(value, true) });
  return result;
}
expect.any = (type) => ({ asymmetric: (value) => value instanceof type || typeof value === type.name.toLowerCase() });
