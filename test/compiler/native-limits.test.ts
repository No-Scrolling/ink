import { expect, test } from "bun:test";
import { expectPosts, expectSameAsBun, minute } from "./native-program";

const compiled = test.skipIf(process.arch !== "arm64");

// On both sides of what 16 bits count. Each way to make something out of many parts is asked for the first, the
// last and the ones around that border, and for how many there are.
compiled("anything can be made of any number of parts", () => expectSameAsBun(`
  const out = [];
  const others = [];
  for (const count of [65535, 65536, 70000]) {
    const list = Array.from({ length: count }, (_, i) => i), names = list.map(i => "k" + i), symbol = Symbol("last");
    const entries = names.map((name, i) => [name, i]), record = JSON.parse("{" + names.map((name, i) => '"' + name + '":' + i).join() + "}");
    const keyed = (what, o) => out.push([what, Object.keys(o).length, o.k0, o.k65534, o.k65535, o.k65536, o["k" + (count - 1)]].join(" "));
    const listed = (what, a) => out.push([what, a.length, a[0], a[65534], a[65535], a[65536], a[count - 1]].join(" "));
    keyed("parse", record);
    keyed("spread", { ...record });
    keyed("spread after", { first: 1, ...record });
    const { k0, ...rest } = record;
    keyed("rest", rest);
    keyed("assign", Object.assign({}, record));
    keyed("entries", Object.fromEntries(entries));
    keyed("group", Object.groupBy(list, i => "k" + i));
    keyed("descriptors", Object.create(null, Object.getOwnPropertyDescriptors(record)));
    keyed("child", Object.setPrototypeOf({ ...record, [symbol]: 1 }, { inherited: 1 }));
    keyed("proxy", { ...new Proxy(record, {}) });
    keyed("frozen", Object.freeze({ ...record }));
    keyed("revived", JSON.parse(JSON.stringify(record), (key, value) => value));
    class Wide { constructor() { for (const name of names) this[name] = name.length; } }
    keyed("constructed", new Wide());
    const called = Object.assign(function () {}, record);
    keyed("function", called);
    keyed("array", Object.assign([], record));
    listed("array literal", [...list]);
    listed("parsed array", JSON.parse(JSON.stringify(list)));
    listed("of", Array.of(...list));
    listed("new", new Array(...list));
    listed("sized", new Array(count).fill(3));
    listed("concat", [].concat(list, list));
    listed("map", [...new Map(entries).values()]);
    listed("grouped map", [...Map.groupBy(list, i => i).keys()]);
    listed("set", [...new Set(list)]);
    listed("split", names.join("-").split("-"));
    listed("matches", names.join("-").match(/k\\d+/g));
    listed("values", Object.values(record));
    function all() { return arguments; }
    const collect = (...rest) => rest;
    class Kept { constructor(...rest) { this.rest = rest; } }
    class Keeper extends Kept { constructor(...rest) { super(...rest); } }
    listed("arguments", all(...list));
    listed("apply", collect.apply(null, all.apply(null, list)));
    listed("call", collect.call(null, ...list));
    listed("bound", collect.bind(null, ...list)(1));
    listed("bound with more", collect.bind(null, 1)(...list));
    listed("bound again", collect.bind(null, 1).bind(null, 2)(...list));
    listed("bound constructor", new (Keeper.bind(null, ...list))(1).rest);
    listed("reflect", Reflect.construct(Keeper, list).rest);
    listed("through a proxy", new Proxy(collect, {})(...list));
    listed("generator", [...(function* () { yield* arguments; })(...list)]);
    out.push(Math.max(...list), String.fromCharCode(...list).length);
    others.push(Array.from({ length: 1000 }, (_, i) => ({ i, list: [i] })));
  }
  out.push(others.every(each => each.every((other, i) => other.i === i && other.list[0] === i)));
  post(out.join("\\n"));
`), minute);

compiled("a function can have any number of parameters", () => {
  const names = Array.from({ length: 300 }, (_, i) => `p${i}`).join();
  return expectSameAsBun(`
    const shown = values => values.map(String).join();
    const made = [
      function (${names}) { return shown([p0, p43, p255, p256, p299]); },
      class { constructor(${names}) { this.shown = shown([p0, p44, p299]); } },
      function* (${names}) { yield p0; yield p299; },
    ];
    const [plain, Class, generator] = made, many = Array.from({ length: 400 }, (_, i) => i);
    post([plain(1), plain(...many), plain.apply(null, [5]), plain.bind(null, 1, 2)(3), new Class(7).shown, shown([...generator(3)]), made.map(each => each.length)].join("|"));
  `);
}, minute);

compiled("arguments can say that there are more or fewer than there are", () => expectSameAsBun(`
  function given() { return Array.from(arguments, value => typeof value + String(value)).slice(0, 4).join() + arguments.length; }
  function pass(length) { arguments.length = length; return given.apply(null, arguments) + Reflect.apply(given, null, arguments); }
  post([pass(20000, "a"), pass(1, "a", "b"), pass(0, 1), pass(5, 1, 2, 3)].join("|"));
`), minute);

// Takes parts away in every way and in turns with adding others, while the collector runs. The same numbers
// choose the same steps in both engines.
compiled("what is left is right however parts come and go", () => expectSameAsBun(`
  let seed = 7;
  const random = below => (seed = (seed * 1103515245 + 12345) % 2147483648) % below;
  const out = [];
  const record = {}, list = [], map = new Map(), set = new Set(), walks = [];
  let text = "", next = 0;
  for (let step = 0; step < 6000; step++) {
    const grows = step % 2000 < 1000;
    for (let i = 0; i < (grows ? 2 : 1); i++) {
      const name = "n" + next++;
      record[name] = { step }; map.set(name, step); set.add(next / 2);
      list.push({ next });
      if (random(97) === 0) list.length++;
    }
    for (let i = 0; i < (grows ? 1 : 2); i++) {
      const names = random(8) ? undefined : Object.keys(record), name = names ? names[random(names.length)] : "n" + random(next);
      delete record[name];
      if (random(4)) map.delete(map.keys().next().value); else map.delete(name);
      for (const first of set) { set.delete(first); break; }
      const which = random(12);
      if (which < 8) list.shift();
      else if (which === 8) list.splice(0, random(5), { which });
      else if (which === 9) list.unshift({ which });
      else if (which === 10) list.reverse();
      else list.splice(random(list.length + 1), 2);
    }
    text = random(3) ? text + String.fromCharCode(97 + step % 26) : (step % 1500 ? "<" : "\\u2603") + text;
    if (random(50) === 0) text = text.slice(random(40), text.length - random(20));
    if (step % 500 === 0) walks.push(map.entries(), set.values());
    if (step % 250 === 0) {
      out.push(Object.keys(record).join(), JSON.stringify({ ...record }), [...map].join(), [...set].join(), JSON.stringify(list), text);
      for (const name in record) if (random(30) === 0) delete record[name];
      const some = Object.keys(record)[3], had = record[some];
      delete record[some];
      record[some] = had;
      out.push(Object.values(record).length, Object.getOwnPropertyNames(Object.freeze({ ...record })).at(-1), Object.hasOwn(record, "n" + (next - 1)));
      for (const walk of walks) out.push(String(walk.next().value));
    }
  }
  // A hole shows what the prototype has.
  const holes = [0, , ...Array(80).keys(), , 1];
  holes.shift();
  out.push(0 in holes, holes.length);
  Array.prototype[81] = "inherited";
  holes.shift();
  out.push(80 in holes, holes[80], holes[81], holes.length);
  delete Array.prototype[81];
  let hash = 0;
  for (const part of out.join("\\n")) hash = (hash * 31 + part.codePointAt(0)) % 4294967291;
  post([hash, out.length, out.slice(-40).join("|").slice(0, 3000)].join("\\n"));
`, ["-DCOLLECT_EVERY=211"]), minute);

// Were the work for each step to grow with what is there, each of these would take from minutes to hours.
compiled("a long queue, text or dictionary costs no more for each step", () => expectPosts(`
  const count = 400000, out = [];
  const record = {}, list = [], map = new Map(), set = new Set();
  for (let i = 0; i < count; i++) { record["k" + i] = i; list.push(i); map.set(i, i); set.add(i * 65536); }
  let sum = 0;
  for (let i = 0; i < count; i++) {
    sum += record["k" + i]; delete record["k" + i];
    sum += list.shift();
    const oldest = map.keys().next().value; map.delete(oldest); sum += oldest;
    if (set.has(i * 65536) && !set.has(i + 0.5)) sum++;
  }
  out.push(sum, Object.keys(record).length, list.length, map.size);
  let text = "";
  for (let i = 0; i < 3000000; i++) text = "a" + text;
  let rest = text, steps = 0;
  while (rest.length) { rest = rest.slice(7); steps++; }
  for (let at = 0; at < text.length; at += 7) if (text.slice(at).length === text.length - at) steps++;
  out.push(text.length, steps);
  const waiting = [];
  const later = async i => { await new Promise(done => waiting.push(done)); return i; };
  const all = Array.from({ length: 100000 }, (_, i) => later(i));
  for (const done of waiting) done();
  Promise.all(all).then(each => post(out.concat(each.length).join()));
`, [3 * (400000 * 399999 / 2) + 400000, 0, 0, 0, 3000000, 2 * Math.ceil(3000000 / 7), 100000].join()), minute);

// Kept whole, what these parts come from would be 200 MB or more each time, which is more than a program may have.
compiled("a part of a text does not keep the rest", () => expectSameAsBun(`
  const filler = "lorem ipsum ".repeat(90000), url = i => "https://example.com/" + String(i).padStart(80, "0"), kept = [];
  const ways = [
    i => JSON.parse('{"url":"' + url(i) + '","body":"' + filler + '"}').url,
    i => ("one\\n" + url(i) + "\\n" + filler).split("\\n")[1],
    i => (filler + "<a>" + url(i) + "</a>").match(/<a>([^<]*)</)[1],
    i => (url(i) + filler).slice(0, 100),
    i => (" ".repeat(1000000) + url(i)).trim(),
    i => (filler + "=" + url(i)).split(/=/)[1],
    i => ("\\u2603" + filler + url(i)).substring(filler.length + 1),
    i => (url(i) + filler + filler).slice(0, 5000),
  ];
  for (const way of ways) for (let i = 0; i < 200; i++) kept.push(way(i));
  post(kept.map(each => each.slice(0, 100)).join());
`), minute);

compiled("a program can catch that it nests async functions without end", () => expectSameAsBun(`
  let depth = 0;
  const walk = async n => { depth = n; return walk(n + 1); };
  const deep = async n => n ? 1 + await deep(n - 1) : 0;
  function* chain(n) { if (n) yield* chain(n - 1); yield n; }
  let thrown = "";
  try { chain(1e9).next(); } catch (error) { thrown = error.name; }
  walk(0).catch(error => error.name).then(async name => post([name, depth > 1000, thrown, await deep(1000), [...chain(500)].length].join()));
`), minute);

// Every one has a stack until it ends, and these never do.
compiled("generators and async functions that nothing can go on with give their memory back", async () => {
  const memory = await expectSameAsBun(`
    function* count(i) { yield i; yield i + 1; }
    const never = async i => { await new Promise(() => {}); return i; };
    let sum = 0;
    for (let i = 0; i < 100000; i++) { sum += count(i).next().value; never(i); }
    post(String(sum));
  `);
  expect(memory).toBeLessThan(100 << 20);
}, minute);

// Background work and overlays each start and stop a program in the process of the app.
compiled("a program that stops gives back the stacks of its async functions and generators", async () => {
  const memory = await expectPosts(`
    function* waiting() { yield 1; yield 2; }
    const kept = Array.from({ length: 100 }, () => { const each = waiting(); each.next(); return each; });
    (async () => { await null; post("stopped with " + kept.length); await new Promise(() => {}); })();
  `, "stopped with 100", [], ["0", "200"]);
  expect(memory).toBeLessThan(200 << 20);
}, minute);

// Finding the match would do as well.
compiled("a program can catch that a pattern needs too much memory", () => expectPosts(`
  const text = '"' + "ab\\\\n ".repeat(400000) + '"';
  let outcome;
  try { outcome = text.match(/"(?:[^"\\\\]|\\\\.)*"/)[0].length === text.length; } catch (error) { outcome = error instanceof RangeError; }
  post([outcome, "after".replace(/(?:[a-f])+/, "")].join());
`, "true,ter"), minute);

// 64 times 2 ** 26 is as many as 32 bits count, which leaves room for the last three only.
compiled("a program can catch that a template is too long", () => {
  const parts = "${part}".repeat(64);
  return expectPosts(`
    const part = "x".repeat(2 ** 26);
    let outcome;
    try { outcome = \`${parts}abc\`.length; } catch (error) { outcome = error instanceof RangeError; }
    post(String(outcome));
  `, "true");
}, minute);
