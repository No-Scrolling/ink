// What a package's `ink-native.json` says each of its native calls needs.
//
// `calls` holds, by native module and then by operation, a list of capabilities. An item of it can also ask about a
// property of the payload, as in `{ "exact": { "false": [], "*": ["notifications-exact"] } }`. `*` is anything that is not listed.

const isObject = value => typeof value === "object" && value !== null && !Array.isArray(value);

/** Every capability that calls can need, or `undefined` if what declares them is malformed. */
export function namesIn(calls) {
  const names = new Set();
  const list = items => Array.isArray(items) && items.every(item => typeof item === "string" ? names.add(item)
    : isObject(item) && Object.values(item).every(values => isObject(values) && Object.values(values).every(list)));
  return isObject(calls) && Object.values(calls).every(operations => isObject(operations) && Object.values(operations).every(list)) ? names : undefined;
}

/** The capabilities that a call needs, or `undefined` if it can be a call that nothing is said of. */
export function callsOf(calls, { target, operation, values }) {
  if (!target) return;
  const names = new Set();
  const take = items => {
    for (const item of items) {
      if (typeof item === "string") { names.add(item); continue; }
      for (const [property, needs] of Object.entries(item)) {
        const given = values(property);
        for (const list of given ? given.map(value => needs[String(value)] ?? needs["*"] ?? []) : Object.values(needs)) take(list);
      }
    }
  };
  for (const module of target) {
    const operations = Object.hasOwn(calls, module) ? calls[module] : undefined;
    // Only modules that are listed need more than the package itself does.
    if (!operations) continue;
    if (!operation) return;
    for (const name of operation) {
      const items = Object.hasOwn(operations, name) ? operations[name] : operations["*"];
      if (!items) return;
      take(items);
    }
  }
  return names;
}
