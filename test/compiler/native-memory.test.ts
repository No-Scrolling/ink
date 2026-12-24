import { test } from "bun:test";
import { expectPosts, minute } from "./native-program";

const compiled = test.skipIf(process.arch !== "arm64");

// A program may have 128 MB. Bun has far more, so what is expected is written here.
compiled("a program can catch that one thing does not fit, and go on", () => {
  const attempts: [name: string, code: string][] = [
    ["repeat", `"x".repeat(2 ** 28).length`],
    ["pad", `"x".padStart(2 ** 28).length`],
    ["wide", `"\\u2603".repeat(2 ** 26).length`],
    ["concat", `{ let text = "ab"; for (;;) text += text; }`],
    ["prepend", `{ let text = "ab".repeat(1000); for (;;) text = "cd".repeat(500000) + text; }`],
    ["join", `Array(2 ** 16).fill("x".repeat(2 ** 12)).join("")`],
    ["replace", `"a".repeat(2 ** 16).replace(/a/g, "b".repeat(2 ** 12))`],
    ["upper", `half.toUpperCase().repeat(2)`],
    ["buffer", `new ArrayBuffer(2 ** 27)`],
    ["resize", `new ArrayBuffer(8, { maxByteLength: 2 ** 27 }).resize(2 ** 27)`],
    ["typed", `new Float64Array(2 ** 24)`],
    ["typed from", `Uint8Array.from({ length: 2 ** 27 })`],
    ["fill", `new Array(2 ** 25).fill(0)`],
    ["push", `{ const list = []; for (;;) list.push(0); }`],
    ["far", `{ const list = []; list[2 ** 25] = 1; }`],
    ["length", `{ const list = [1]; list.length = 2 ** 25; }`],
    ["unshift", `{ const list = Array(2 ** 20).fill(1); for (;;) list.unshift(...Array(2 ** 16).fill(2)); }`],
    ["spread", `{ let list = [1]; for (;;) list = [...list, ...list]; }`],
    ["flat", `Array(2 ** 10).fill(Array(2 ** 15).fill(0)).flat()`],
    ["map", `{ const map = new Map(); for (let i = 0; ; i++) map.set(i, i); }`],
    ["set", `{ const set = new Set(); for (let i = 0; ; i++) set.add(i); }`],
    ["stringify", `JSON.stringify(Array(2 ** 10).fill("x".repeat(2 ** 18)))`],
    ["parse", `JSON.parse("[" + "1,".repeat(2 ** 24) + "1]")`],
    ["split", `"a,".repeat(2 ** 24).split(",")`],
    ["buffers", `{ const all = []; for (;;) all.push(new Uint8Array(2 ** 20)); }`],
    ["small buffers", `{ const all = []; for (;;) all.push(new Uint8Array(2 ** 14)); }`],
  ];
  return expectPosts(`
    const kept = { list: Array.from({ length: 1000 }, (_, i) => ({ i })), text: "kept".repeat(100), map: new Map([["a", { b: 1 }]]) };
    const outcomes = [];
    const attempt = (name, action) => {
      let outcome = "nothing thrown";
      try { action(); } catch (error) { outcome = error instanceof RangeError ? "RangeError" : String(error); }
      // What follows needs memory too.
      const after = Array.from({ length: 20000 }, (_, i) => ({ i, text: "t" + i }));
      const whole = kept.list.every((each, i) => each.i === i) && kept.text === "kept".repeat(100) && kept.map.get("a").b === 1 && after[19999].text === "t19999";
      outcomes.push(name + ": " + outcome + (whole ? "" : ", and something else is lost"));
    };
    const half = "x".repeat(2 ** 25);
    ${attempts.map(([name, code]) => `attempt(${JSON.stringify(name)}, () => { ${code} });`).join("\n")}
    post(outcomes.join("\\n"));
  `, attempts.map(([name]) => `${name}: RangeError`).join("\n"));
}, minute);

compiled("a list, a map and an object are whole after they could not grow", () => expectPosts(`
  const out = [];
  const list = [], map = new Map(), record = {};
  const hold = [];
  const fill = add => {
    let count = 0;
    try { for (;;) { add(count); count++; } } catch (error) { if (!(error instanceof RangeError)) throw error; }
    return count;
  };
  const pushed = fill(i => list.push(i));
  out.push(list.length === pushed, list.every((each, i) => each === i));
  list.length = 0;
  const added = fill(i => map.set(i, -i));
  let sum = 0;
  for (const [key, value] of map) sum += key === -value ? 1 : 0;
  out.push(map.size === added, sum === added, map.has(added));
  map.clear();
  // Names take memory of their own, so most of it goes to something else.
  const held = [];
  fill(() => held.push(new Uint8Array(2 ** 20)));
  const named = fill(i => record["n" + i] = i);
  held.length = 0;
  let right = 0;
  for (let i = 0; i < named; i++) if (record["n" + i] === i) right++;
  out.push(Object.keys(record).length === named, right === named, "n" + named in record);
  record["n" + named] = "more";
  out.push(record["n" + named], Object.keys(record).length === named + 1);
  post(out.join());
`, "true,true,true,true,false,true,true,false,more,true"), minute);

// Taking the place of what is there needs room for both, but only for a moment.
compiled("one text or list can take most of the memory", () => expectPosts(`
  let text = "";
  while (text.length < 45_000_000) text += "0123456789".repeat(1000);
  const length = text.length;
  text = "";
  const list = [];
  while (list.length < 8_000_000) list.push(list.length);
  post([length, list.length, list[7_999_999]].join());
`, "45000000,8000000,7999999"), minute);

compiled("a program ends with a reason when small things use all its memory", async () => {
  const outcome = expectPosts(`let last; for (;;) last = { last };`, "");
  await outcome.then(() => { throw new Error("The program went on."); }, error => {
    if (!String(error).includes("the app ran out of memory")) throw error;
  });
}, minute);

// The host answers call 1 with a text, sends the same as a message with bytes for call 2, and then sends news.
compiled("an answer that does not fit fails its call, and other messages are left out", () => expectPosts(`
  const got = [], held = [];
  globalThis.__inkResolveNativeResult = (id, value, kind, message) => got.push([id, value?.length, kind, typeof message].join("/"));
  globalThis.__inkReceive = message => {
    got.push([message.type, message.id, message.value?.length, message.kind].join("/"));
    if (message.type !== "end") return;
    held.length = 0;
    post(got.join());
  };
  try { for (;;) held.push(new Uint8Array(2 ** 20)); } catch {}
`, "1//memory/string,result/2//memory,end///", [], ["8000000"]), minute);

compiled("an answer that fits arrives", () => expectPosts(`
  const got = [];
  globalThis.__inkResolveNativeResult = (id, value, kind) => got.push([id, value.length, kind].join("/"));
  globalThis.__inkReceive = message => {
    got.push([message.type, message.id, message.value?.length].join("/"));
    if (message.type === "end") post(got.join());
  };
`, "1/8000000/,result/2/8000000,news//8000000,end//", [], ["8000000"]), minute);
