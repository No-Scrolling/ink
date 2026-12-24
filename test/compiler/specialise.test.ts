import { expect, test } from "bun:test";
import { specialise } from "../../crates/ink-runtime/native/specialise";

/** What a bundle returns once it is specialised, as releases are. */
const run = (source: string) => new Function(`${specialise(source, { modules: new Set(), own: () => false }).text}\nreturn result;`)();

test("a function that is bound again and again keeps its answers", () => {
  // As the classes of io-ts bind their methods, and the wrappers of fp-ts replace themselves.
  expect(run(`// app.js
    function add(a, b) { return this.base + a + b; }
    let call = add.bind({ base: 100 });
    for (let i = 0; i < 3; i++) call = call.bind(null, ...(i ? [] : [20]));
    class Codec { constructor(base) { this.base = base; this.decode = this.decode.bind(this); this.decode = this.decode.bind(this); } decode(value) { return this.base + value; } }
    var result = [call(3), new Codec(5).decode(6)];
  `)).toEqual([123, 11]);
});

test("functions that all call each other are specialised in reasonable time", () => {
  // Each function can return what any other one does, as in a recursive descent, and there are 12! orders to follow them in.
  const names = Array.from({ length: 12 }, (_, index) => `f${index}`);
  const functions = names.map((name, index) => `function ${name}(n) { ${names.map((each, other) => `if (n === ${other}) return ${each}(n - 1);`).join(" ")} return { made: ${index} }; }`);
  const started = performance.now();
  // f0(3) calls f3(2), then f2(1), f1(0) and f0(-1).
  expect(run(`// app.js\n${functions.join("\n")}\nvar result = f0(3);`)).toEqual({ made: 0 });
  expect(performance.now() - started).toBeLessThan(20_000);
}, 60_000);

test("a number's format runs the getters of its options", () => {
  // Nothing in the program reads them.
  expect(run(`// app.js
    const format = (value, options) => value.toLocaleString("en-GB", options), of = style => ({ get style() { return style; } });
    var result = [format(0.5, of("percent")), format(3, { style: "currency", get currency() { return "GBP"; } })];
  `)).toEqual(["50%", "£3.00"]);
});

test("a generator gets nothing from a loop, and goes on after that", () => {
  expect(run(`// app.js
    function* steps() { const sent = yield "first"; if (sent === undefined) yield "second"; yield "third"; }
    var result = [];
    for (const step of steps()) result.push(step === "first" ? 1 : step === "second" ? 2 : 3);
  `)).toEqual([1, 2, 3]);
});

test("a group that did not match is undefined in what split gives", () => {
  expect(run(`// app.js\nvar result = "a1b".split(/(x)|1/).map(part => part === undefined ? "none" : part);`)).toEqual(["a", "none", "b"]);
});

test("objects get the characters of text that is copied into them", () => {
  expect(run(`// app.js
    const assigned = Object.assign({}, "ab"), { 0: first, ...rest } = "abc";
    var result = [assigned[1] ? "assigned" : "", rest[2] ? "rest" : ""];
  `)).toEqual(["assigned", "rest"]);
});

test("a property that is defined without a value is there", () => {
  expect(run(`// app.js\nconst made = {};\nObject.defineProperty(made, "x", { enumerable: true });\nvar result = ["x" in made, made.x === undefined];`)).toEqual([true, true]);
});

test("a generator function says what it is", () => {
  expect(run(`// app.js\nfunction* steps() {}\nvar result = [steps[Symbol.toStringTag] === "GeneratorFunction"];`)).toEqual([true]);
});

test("a function that is also handed to others keeps the parameter it does not use", () => {
  // Naming the result of a call at the top of a module asked about the uses before it was known which there are.
  expect(run(`// app.js
    const label = (_, index) => index === 0 ? "first" : "other";
    const heading = label(null, 0);
    var result = [heading, ...["x", "y"].map(label)];
  `)).toEqual(["first", "first", "other"]);
});

test("a loop gives undefined for places of an array that nothing was put in", () => {
  expect(run(`// app.js
    const skipped = [, 1], later = [], longer = [1];
    later[2] = 1;
    longer.length = 2;
    var result = [];
    for (const each of skipped) if (each === undefined) result.push("skipped");
    for (const each of later) if (each === undefined) result.push("later");
    for (const each of longer) if (each === undefined) result.push("longer");
  `)).toEqual(["skipped", "later", "later", "longer"]);
});

test("a place of an array that nothing filled stays empty through what makes another array", () => {
  expect(run(`// app.js
    const ones = [1, , 2].map(() => 1), kept = [1, , 2].slice(1);
    var result = [];
    for (const each of ones) result.push(each === undefined ? "none" : each);
    for (const each of kept) result.push(each === undefined ? "none" : each);
  `)).toEqual([1, "none", 1, "none", 2]);
});

test("a promise goes past what is not a function", async () => {
  expect(await run(`// app.js
    function three() { return ["three"].join(); }
    var result = Promise.resolve(3).then(0).then(value => value === 3 ? three() : "nothing");
  `)).toBe("three");
});

test("a list made without a function to map it has what it was made from", () => {
  expect(run(`// app.js
    function first() { return ["first"].join(); }
    function second() { return ["second"].join(); }
    var result = [];
    for (const each of Array.from("ab", undefined)) if (each === "a") result.push(first());
    for (const each of Object.values("cd")) if (each === "d") result.push(second());
  `)).toEqual(["first", "second"]);
});

test("a method that only the runtime has is not taken for one that is missing", () => {
  // Bun runs the compiler, and an older one lacks some of what the runtime has.
  const name = "getOrInsert", had = Object.getOwnPropertyDescriptor(Map.prototype, name);
  Reflect.deleteProperty(Map.prototype, name);
  try {
    const { text } = specialise(`// app.js\nfunction count() { return "counted"; }\nif (new Map().${name} !== undefined) console.log(count());`, { modules: new Set(), own: () => false });
    expect(text).toContain("counted");
  } finally { if (had) Object.defineProperty(Map.prototype, name, had); }
});
