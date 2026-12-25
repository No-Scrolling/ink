import { test } from "bun:test";
import { expectPosts, expectSameAsBun, minute } from "./native-program";

const compiled = test.skipIf(process.arch !== "arm64");

// More keys than 16 bits count, with other objects made in between that must stay as they are.
compiled("objects can have any number of keys", () => expectSameAsBun(`
  const count = 200000, record = {}, others = [];
  for (let i = 0; i < count; i++) {
    record["key" + i] = i;
    if (i % 1000 === 0) others.push(new Array(100).fill(i));
  }
  let wrong = 0;
  for (let i = 0; i < count; i++) if (record["key" + i] !== i) wrong++;
  others.forEach((each, index) => { if (each.some(item => item !== index * 1000)) wrong++; });
  const child = Object.create(record), copy = { ...record };
  delete record.key70000;
  post([wrong, Object.keys(record).length, Object.keys(copy).length, child.key199999, child.key66000, child.key66000, copy.key70000, "key70000" in record].join());
`), minute);

// Were each name kept, these would need more memory than a program may have. Were each looked for among all
// that came before, it would take hours.
compiled("a program can go through millions of names", () => expectPosts(`
  let total = 0;
  for (let i = 0; i < 4000000; i++) {
    const made = {};
    made["message-with-a-long-name-" + i] = i;
    total += made["message-with-a-long-name-" + i];
  }
  post(String(total));
`, String(4000000 * 3999999 / 2)), minute);

// Every way to hold on to a name while others come and go and take the numbers of those that are free.
compiled("a name stays for as long as anything has it", () => expectSameAsBun(`
  const out = [];
  const churn = seed => { let sum = 0; for (let i = 0; i < 40; i++) { const o = {}; o["gone" + seed + "-" + i] = i; sum += Object.keys(o)[0].length; } return sum; };
  const name = (text, i) => text + i;
  function* steps(i) {
    const key = name("held", i), o = { [key]: i };
    for (const each in o) { yield each; churn(i); yield o[each]; }
  }
  async function later(i) {
    const { [name("left", i)]: left, ...rest } = { [name("left", i)]: i, [name("right", i)]: i + 1 };
    await null;
    churn(i);
    return left + JSON.stringify(rest);
  }
  const classes = [], records = [], texts = [], unfinished = [];
  for (let i = 0; i < 12; i++) {
    classes.push(class { [name("field", i)] = i; static [name("fixed", i)] = i; get [name("got", i)]() { return i; } });
    records.push(JSON.parse('{"' + name("parsed", i) + '":{"' + name("inner", i) + '":[1]},"' + name("again", i) + '":2}'));
    const text = name("text", i);
    records.push({ [text]: churn(i) });
    texts.push(text);
    const step = steps(i);
    step.next();
    unfinished.push(step);
  }
  for (let i = 0; i < 12; i++) churn(100 + i);
  out.push(JSON.stringify(classes.map(each => [new each(), Object.keys(each), Object.getOwnPropertyNames(each.prototype)])));
  out.push(JSON.stringify(records), texts.map((text, i) => records[i * 2 + 1][text]).join());
  out.push(unfinished.map(step => [...step].join()).join());
  const symbol = Symbol("kept"), marked = { [symbol]: 1, ["last" + out.length]: 2 };
  churn(200);
  out.push(marked[symbol], symbol.description, JSON.stringify(Object.entries(marked)));
  let message = "";
  try { const missing = null; missing["absent" + churn(300)]; } catch (error) { message = error.constructor.name; }
  out.push(message);
  Promise.all([later(1), later(2), later(3)]).then(all => post(out.concat(all).join("|")));
`, ["-DCOLLECT_EVERY=7"]), minute);

// Objects of the same names in the same order share a shape however many others there are.
compiled("objects of many different shapes keep to their own", () => expectSameAsBun(`
  const rows = [], prototypes = [], bare = [];
  for (let turn = 0; turn < 3; turn++) for (let i = 0; i < 500; i++) {
    const row = {};
    row["first" + i] = i; row["second" + i % 7] = turn; row.last = i + turn;
    rows.push(row);
    prototypes[i] ??= { label: "p" + i };
    const child = Object.create(prototypes[i]);
    child.own = turn;
    bare.push(child.label + child.own);
  }
  post(rows.map(row => Object.entries(row).join()).join(";") + bare.join());
`), minute);

// Prototypes with room for five to twenty properties, which an object without a prototype must not come to have.
compiled("a hidden property of an object without a prototype is its own", () => expectSameAsBun(`
  const names = ["type", "value", "id", "text", "style", "width", "height", "color", "children", "onPress", "size", "gap", "padding", "margin", "align", "flex"];
  const made = [];
  for (let count = 5; count < 21; count++) {
    class Wide { constructor() { for (let i = 0; i < count; i++) this["p" + i] = i; } }
    made.push(new Wide(), new Wide());
  }
  post(names.map(name => {
    const bare = Object.create(null);
    Object.defineProperty(bare, name, { value: name });
    return [bare[name], Object.getPrototypeOf(bare) === null].join();
  }).join(";"));
`), minute);

// More different strings than 16 bits count. Without optimisation, because C takes minutes over a list this long.
compiled("a very large program keeps its names apart", () => {
  const texts = Array.from({ length: 66000 }, (_, i) => `"text number ${i}"`);
  return expectSameAsBun(`
    const all = [${texts.join()}];
    const late = { lateOne: 1, lateTwo: 2 };
    function lateName() {}
    post([all.length, all[65999], JSON.stringify(late), lateName.name, late.lateTwo].join());
  `, ["-O0"]);
}, minute);
