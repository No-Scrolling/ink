import { fromJS, is, List, Map, OrderedMap, Range, Set } from "immutable";

export const checks = {
  sharing: () => {
    const before = Map({ a: 1, b: 2 }), after = before.set("b", 50);
    return [before.get("b"), after.get("b"), before.set("b", 2) === before, is(Map({ a: 1, b: 2 }), before), String(after)];
  },
  // Enough entries for nodes of every kind, with keys whose hashes collide.
  large: () => {
    let map = Map<string, number>().asMutable();
    for (let i = 0; i < 3000; i++) map.set(`k${i}`, i);
    map = map.set("Aa", -1).set("BB", -2).asImmutable();
    for (let i = 0; i < 3000; i += 2) map = map.delete(`k${i}`);
    return [map.size, map.get("k2999"), map.has("k2998"), map.get("Aa"), map.get("BB"), map.reduce((sum, each) => sum + each, 0)];
  },
  lists: () => [List([3, 1, 2]).sort().push(9).toArray(), List(Range(0, 5000)).slice(1000).get(33), List([1, 2]).equals(List([1, 2]))],
  nested: () => (fromJS({ a: { b: [1, 2] } }) as Map<string, unknown>).setIn(["a", "b", 0], 7).toJS(),
  lazy: () => {
    let calls = 0;
    const found = Range(1, Infinity).filter(each => (calls++, each % 3 === 0)).map(each => each * each).take(3).toArray();
    return [found, calls];
  },
  ordered: () => [OrderedMap([["z", 1], ["a", 2]]).set("z", 3).keySeq().toArray(), Set([1, 2]).union([2, 3]).size],
};
