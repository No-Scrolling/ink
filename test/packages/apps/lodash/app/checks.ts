import _ from "lodash";

export const checks = {
  collections: () => [
    _.chunk([1, 2, 3, 4, 5], 2),
    _.groupBy(["one", "two", "three"], "length"),
    _.orderBy([{ a: 1, b: "x" }, { a: 2, b: "y" }, { a: 1, b: "z" }], ["a", "b"], ["asc", "desc"]).map(item => item.b),
    _.uniqBy([2.1, 1.2, 2.3], Math.floor),
    _.zipObject(["a", "b"], [1, 2]),
    _.chain([1, 2, 3, 4]).map(n => n * 2).filter(n => n > 2).take(2).value(),
  ],
  objects: () => {
    const source: Record<string, unknown> = { date: new Date(0), pattern: /a/gi, map: new Map([["k", [1]]]), set: new Set([1]), bytes: new Uint8Array([1, 2]) };
    source.self = source;
    const copy = _.cloneDeep(source);
    return [
      copy !== source && copy.self === copy,
      _.isEqual(copy, source),
      (copy.map as Map<string, number[]>).get("k") !== (source.map as Map<string, number[]>).get("k"),
      _.merge({ a: { b: 1, c: [1, 2] } }, { a: { c: [3] } }),
      _.get({ a: [{ b: 2 }] }, "a[0].b"),
      _.set({}, "x[0].y", 1),
      _.pick({ a: 1, b: 2 }, ["a"]),
      _.isPlainObject(new (class A {})()),
    ];
  },
  strings: () => [
    _.camelCase("Foo Bar-baz_qux"),
    _.kebabCase("fooBARBaz"),
    _.words("déjà vu 😀 XMLHttp2Request"),
    _.deburr("Crème Brûlée"),
    _.startCase("__foo_bar__"),
    _.escape("<a href='x'>&</a>"),
  ],
  timers: async () => {
    const calls: string[] = [];
    const debounced = _.debounce((value: string) => calls.push(`debounce ${value}`), 10);
    const throttled = _.throttle((value: string) => calls.push(`throttle ${value}`), 10);
    debounced("a");
    debounced("b");
    throttled("c");
    throttled("d");
    throttled("e");
    await new Promise(resolve => setTimeout(resolve, 60));
    return calls.sort();
  },
  once: () => {
    let count = 0;
    const once = _.once(() => ++count);
    const add = _.memoize((n: number) => n + ++count);
    return [once(), once(), add(1), add(1), _.curry((a: number, b: number, c: number) => a + b + c)(1)(2)(3)];
  },
};
