// The part of testharness.js which the vendored tests use, small enough to compile. It reports
// each failure, then `done`, through `__inkPost`.
// https://web-platform-tests.org/writing-tests/testharness-api.html
const data = globalThis.__wptData;

const limit = 2000;
const names = new Map();
let total = 0, asynchronous = 0;
let queue = Promise.resolve(), queued = 0;

const report = value => __inkPost(JSON.stringify(value));
function describe(value) {
  try {
    if (typeof value === "string") return JSON.stringify(value.length > 80 ? value.slice(0, 80) + "…" : value);
    if (Array.isArray(value)) return "[" + value.slice(0, 8).map(describe).join(", ") + "]";
    if (value instanceof Error) return value.name + ": " + value.message;
    return String(value);
  } catch { return "?"; }
}
function register(name = "test") {
  const count = names.get(name) ?? 0;
  names.set(name, count + 1);
  return count ? `${name} #${count + 1}` : name;
}
// Elements are a document's, which Ink does not have.
const skipped = name => /\(using <(a|area)>/.test(name);

function fail(message) { throw new Error(message); }
const check = (condition, message, description) => {
  if (!condition) fail(`${description ?? ""} ${message}`.trim());
};
const same = (a, b) => Object.is(a, b);

function arrays(actual, expected, description) {
  check(actual !== null && typeof actual === "object", `expected an array, got ${describe(actual)}`, description);
  check(actual.length === expected.length, `lengths ${actual.length} and ${expected.length}: ${describe(actual)} is not ${describe(expected)}`, description);
  for (let i = 0; i < expected.length; i++) check(same(actual[i], expected[i]), `at ${i}: ${describe(actual[i])} is not ${describe(expected[i])}`, description);
}
function objects(actual, expected, description, seen = []) {
  check(typeof actual === "object" && actual !== null, `expected an object, got ${describe(actual)}`, description);
  seen.push(actual);
  for (const key in actual) check(key in expected, `unexpected property ${key}`, description);
  for (const key in expected) {
    check(key in actual, `missing property ${key}`, description);
    const value = expected[key];
    if (typeof value === "object" && value !== null) { if (!seen.includes(actual[key])) objects(actual[key], value, description, seen); }
    else check(same(actual[key], value), `${key}: ${describe(actual[key])} is not ${describe(value)}`, description);
  }
}
function errorOf(constructor, error, description) {
  check(error !== null && typeof error === "object", `${describe(error)} was thrown`, description);
  check(error.constructor === constructor || error.name === constructor.name, `${describe(error)} was thrown, not ${constructor.name}`, description);
}
function thrown(run, description) {
  try { run(); } catch (error) { return { error }; }
  fail(`${description ?? ""} nothing was thrown`.trim());
}
const domException = (error, name, description) =>
  check(error?.name === name, `${describe(error)} was thrown, not ${name}`, description);
async function rejection(promise, description) {
  check(typeof promise?.then === "function", "not a promise", description);
  try { await promise; } catch (error) { return { error }; }
  fail(`${description ?? ""} the promise resolved`.trim());
}

const assertions = {
  assert_true: (value, description) => check(value === true, `${describe(value)} is not true`, description),
  assert_false: (value, description) => check(value === false, `${describe(value)} is not false`, description),
  assert_equals: (actual, expected, description) => check(same(actual, expected), `${describe(actual)} is not ${describe(expected)}`, description),
  assert_not_equals: (actual, expected, description) => check(!same(actual, expected), `got the value ${describe(expected)}`, description),
  assert_array_equals: arrays,
  assert_object_equals: (actual, expected, description) => objects(actual, expected, description),
  assert_greater_than: (actual, expected, description) => check(actual > expected, `${actual} is not above ${expected}`, description),
  assert_greater_than_equal: (actual, expected, description) => check(actual >= expected, `${actual} is below ${expected}`, description),
  assert_less_than_equal: (actual, expected, description) => check(actual <= expected, `${actual} is above ${expected}`, description),
  assert_unreached: description => fail(`${description ?? ""} reached unreachable code`.trim()),
  assert_throws_js: (constructor, run, description) => errorOf(constructor, thrown(run, description).error, description),
  assert_throws_exactly: (expected, run, description) => check(same(thrown(run, description).error, expected), "another value was thrown", description),
  assert_throws_dom: (name, run, description) => domException(thrown(run, description).error, name, description),
  promise_rejects_js: async (_, constructor, promise, description) => errorOf(constructor, (await rejection(promise, description)).error, description),
  promise_rejects_exactly: async (_, expected, promise, description) => {
    const { error } = await rejection(promise, description);
    check(same(error, expected), `rejected with ${describe(error)}`, description);
  },
  promise_rejects_dom: async (_, name, promise, description) => domException((await rejection(promise, description)).error, name, description),
};

function context(name, finish) {
  const cleanups = [];
  let finished = false;
  const t = {
    name,
    step(run, thisArg = t, ...args) {
      try { return run.apply(thisArg, args); } catch (error) { t.settle(error); }
    },
    step_func: (run, thisArg) => (...args) => t.step(run, thisArg ?? t, ...args),
    step_func_done: (run, thisArg) => (...args) => {
      if (run) t.step(run, thisArg ?? t, ...args);
      t.done();
    },
    unreached_func: description => t.step_func(() => assertions.assert_unreached(description)),
    step_timeout: (run, delay, ...args) => setTimeout(t.step_func(run), delay, ...args),
    add_cleanup: run => { cleanups.push(run); },
    done() { t.settle(); },
    settle(error) {
      if (finished) return;
      finished = true;
      for (const cleanup of cleanups) try { cleanup(); } catch {}
      finish(error);
    },
  };
  return t;
}
function result(name, error) {
  if (error !== undefined) report({ name, error: describe(error).slice(0, 200) });
}

function test(run, name) {
  name = register(name);
  if (skipped(name)) return;
  total++;
  const t = context(name, error => result(name, error));
  try { run.call(t, t); t.settle(); }
  catch (error) { t.settle(error); }
}

function promise_test(run, name) {
  name = register(name);
  total++;
  queued++;
  queue = queue.then(() => new Promise(resolve => {
    const timer = setTimeout(() => t.settle(new Error("timed out")), limit);
    const t = context(name, error => { clearTimeout(timer); result(name, error); resolve(); });
    try {
      const promise = run.call(t, t);
      if (typeof promise?.then !== "function") t.settle(new Error("promise_test must return a promise"));
      else promise.then(() => t.settle(), error => t.settle(error ?? new Error(String(error))));
    } catch (error) { t.settle(error); }
  }));
}

function async_test(run, name) {
  if (typeof run !== "function") { name = run; run = undefined; }
  name = register(name);
  total++;
  asynchronous++;
  const timer = setTimeout(() => t.settle(new Error("timed out")), limit);
  const t = context(name, error => { clearTimeout(timer); asynchronous--; result(name, error); });
  if (run) try { run.call(t, t); } catch (error) { t.settle(error); }
  return t;
}

function finish() {
  const settled = queued;
  queue.then(() => {
    if (queued !== settled || asynchronous) setTimeout(finish, 10);
    else report({ done: total });
  });
}

Object.assign(globalThis, assertions, {
  test,
  promise_test,
  async_test,
  promise_setup: run => { queue = queue.then(run); },
  setup: run => { if (typeof run === "function") run(); },
  done: () => {},
  format_value: describe,
  step_timeout: (run, delay, ...args) => setTimeout(run, delay, ...args),
  subsetTestByKey: (_, run, ...args) => run(...args),
  subsetTest: (run, ...args) => run(...args),
  // The data files are built into the script.
  fetch_json: name => Promise.resolve({ json: () => Promise.resolve(JSON.parse(data[name])) }),
});

export { finish };
