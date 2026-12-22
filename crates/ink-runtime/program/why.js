// Says why a function is in a program: for each name, the shortest chains of
// references from the top level to it. A trailing `*` matches a prefix.
// Usage: INK_WHY='__Porffor_regex*' bun compile.js <bundle.js> <output.c> <name>
import { K } from "../../../vendor/porffor/compiler/ir.js";

export function why({ funcs, usedTypes, entry }, names) {
  const byName = new Map(funcs.filter(Boolean).map(func => [func.name, func]));
  const references = func => {
    const found = new Set();
    const walk = node => {
      if (!Array.isArray(node)) return;
      const [kind, type, effects, a, b, c] = node;
      if (node.length === 6 && typeof kind === "number" && typeof type === "number" && typeof effects === "number") {
        if (kind === K.Call || kind === K.FuncIdx || kind === K.FuncRec) found.add(typeof a === "number" ? funcs[a] : byName.get(a));
        // The renderer leaves out the cases of types which nothing creates.
        if (kind === K.TypeSwitch) return [a, ...b.filter(([types]) => types.some(id => usedTypes.has(id))).map(([, body]) => body), c].forEach(walk);
        return [a, b, c].forEach(walk);
      }
      node.forEach(walk);
    };
    walk(func.body);
    found.delete(undefined);
    return found;
  };
  const from = new Map([[byName.get(entry), undefined]]);
  for (const func of from.keys()) for (const next of references(func)) if (!from.has(next)) from.set(next, func);
  for (const name of names) {
    const matches = [...from.keys()].filter(func => name.endsWith("*") ? func.name.startsWith(name.slice(0, -1)) : func.name === name);
    console.log(`${name}: ${matches.length} linked`);
    for (const match of matches) {
      const chain = [];
      for (let func = match; func; func = from.get(func)) chain.unshift(func.name);
      console.log(`  ${chain.join(" > ")}`);
    }
  }
}
