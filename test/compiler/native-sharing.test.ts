import { test } from "bun:test";
import { expectSameAsBun, minute } from "./native-program";

// The runtime saves work by letting values share memory, or change in place. No program may notice.

test("text that grows in place does not change the text it grew from", () => expectSameAsBun(`
  const start = "s".repeat(300), ends = [];
  let text = start;
  for (let i = 0; i < 200; i++) {
    const before = text;
    const left = \`\${before}<\${i}>\`, right = \`\${before}[\${i}]\`, wide = \`\${before}é→\${i}\`;
    text = i % 3 ? left : i % 2 ? right : wide;
    if (i % 40 === 0) ends.push(before.slice(-8), left.slice(-8), right.slice(-8), wide.slice(-8), String(before.length));
  }
  const doubled = \`\${text}\${text}\`;
  post(JSON.stringify([ends, start.length, text.slice(290), doubled === text + text, doubled.length]));
`), minute);

test("copies of arrays are apart, and keep holes only where they should", () => expectSameAsBun(`
  const from = [1, , 3, "four"], object = {};
  const copies = { slice: from.slice(), part: from.slice(1, 3), spread: [0, ...from], concat: from.concat(from, [object], 5), from: Array.from(from), itself: [] };
  copies.itself = copies.itself.concat(copies.itself, from);
  from[0] = "changed"; from.push("late");
  copies.slice.push("own"); copies.concat[1] = "filled";
  const holes = list => Array.from({ length: list.length }, (_, i) => i in list);
  // What an array inherits shows through its holes.
  Array.prototype[1] = "inherited";
  const inherited = [[, ,].slice(), [...[, ,]], [].concat([, ,])].map(list => [Object.hasOwn(list, 1), list[1]]);
  delete Array.prototype[1];
  class List extends Array {}
  const list = List.of(1, 2);
  const kinds = [list.slice() instanceof List, list.concat([3]) instanceof List, [...list] instanceof List];
  const spreadable = Object.assign([1, 2], { [Symbol.isConcatSpreadable]: false });
  post(JSON.stringify([from, copies, Object.values(copies).map(holes), copies.concat[8] === object, inherited, kinds, [0].concat(spreadable).length,
    [NaN, , undefined].includes(NaN), [NaN].indexOf(NaN), [, 1].includes(undefined), [, 1].indexOf(undefined), ["ab"].includes("a" + "b"), [1, 2, 1].indexOf(1, 1)]));
`), minute);

test("frozen and sealed objects that are alike stay apart from the rest", () => expectSameAsBun(`
  "use strict";
  const attempt = action => { try { action(); return "done"; } catch (error) { return error.name; } };
  const make = () => ({ x: 1, get y() { return this.x + 1; } });
  const open = make(), frozen = [make(), make()].map(Object.freeze), sealed = Object.seal(make());
  const results = [open, ...frozen, sealed].map(o => [
    attempt(() => { o.x = 5; }), attempt(() => { o.z = 1; }), attempt(() => { delete o.x; }), attempt(() => { Object.setPrototypeOf(o, null); }),
    Object.isFrozen(o), Object.isSealed(o), Object.isExtensible(o), o.x,
  ]);
  const list = Object.freeze([1, 2]), copy = list.slice();
  copy.push(3);
  // Freezing keeps out neither what a class adds in private nor what it inherits.
  class Given { constructor(o) { return o; } }
  class Marked extends Given { #mark = 7; static read(o) { return o.#mark; } }
  const marked = new Marked(Object.freeze({ a: 1 }));
  post(JSON.stringify([results, attempt(() => list.push(3)), attempt(() => { list[0] = 9; }), list, copy, Marked.read(marked), Object.isFrozen(marked)]));
`), minute);

test("giving a prototype or a class another value shows at once", () => expectSameAsBun(`
  class Counter { static made = 0; constructor() { Counter.made++; } read() { return this.kind; } }
  Counter.prototype.kind = "first";
  class Child extends Counter {}
  const one = new Child(), seen = [];
  for (let i = 0; i < 5; i++) {
    seen.push(one.read(), Child.made);
    Counter.prototype.kind = "kind " + i;
    if (i === 2) Child.prototype.kind = "nearer";
    if (i === 3) delete Child.prototype.kind;
    if (i === 4) Object.defineProperty(Counter.prototype, "kind", { get() { return "asked"; }, configurable: true });
    new Child();
  }
  seen.push(one.read());
  String.prototype.shout = function () { return this + "!"; };
  seen.push("a".shout());
  String.prototype.shout = function () { return this + "?"; };
  seen.push("a".shout());
  post(JSON.stringify(seen));
`), minute);

test("whole numbers come out of any double as the language says", () => expectSameAsBun(`
  const numbers = [0.9, -0.9, 2 ** 31, -(2 ** 31) - 1, 2 ** 32 + 5.5, 2 ** 53 + 2, -(2 ** 62), 2 ** 63, -(2 ** 63), 2 ** 63 + 2 ** 12, -(2 ** 63) - 2 ** 12, 2 ** 84 + 2 ** 40, 1e300, NaN, Infinity, -Infinity];
  post(JSON.stringify(numbers.map(n => [n | 0, n >>> 0, ~n, n << 3])));
`), minute);
