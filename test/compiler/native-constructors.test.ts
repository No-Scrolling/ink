import { expect, test } from "bun:test";
import { mkdtemp, rm, writeFile } from "node:fs/promises";
import { tmpdir } from "node:os";
import { join } from "node:path";
import { compile } from "../../crates/ink-runtime/native/compile";
import { expectSameAsBun } from "./native-program";

const compiled = test.skipIf(process.arch !== "arm64");

// Values of many kinds, whose constructors none of the programs below names.
const values = `
  const bytes = new TextEncoder().encode("ab");
  const caught = run => { try { run(); } catch (error) { return error; } };
  const values = [{}, [1, 2], () => 1, async () => 1, "text", 5, true, /a(b)/g, bytes, bytes.buffer, caught(() => null.x), caught(() => missing), (async () => 1)(), Symbol.iterator];
`;

compiled("a program can recognise what something was made by", () => expectSameAsBun(`${values}
  const seen = values.map(value => {
    const made = value.constructor, prototype = Object.getPrototypeOf(value);
    const own = Object.getOwnPropertyDescriptor(prototype, "constructor");
    let other;
    other = value?.constructor;
    switch (other) { case Object: return "an object"; }
    if (made === undefined) return "nothing";
    return [made.name, typeof made, made === values[0].constructor, other === made, made.prototype === prototype, !!own && "value" in own && own.value === made, "constructor" in prototype, own?.enumerable].join();
  });
  post(seen.join("\\n"));
`));

compiled("the prototypes of recognised constructors are whole", () => expectSameAsBun(`${values}
  const { decodeURI: decode } = { decodeURI };
  delete decode.length;
  const prototype = values[2].constructor.prototype;
  post([values[2].constructor.name, decode.length, typeof prototype, prototype.length, String(prototype(1))].join());
`));

const calls: Record<string, string> = {
  "at once": `new (values[1].constructor)(3).length + "," + values[5].constructor("12")`,
  "through a variable": `(() => { let made; made = values[1].constructor; const other = made; return new other(3).length; })()`,
  "through a parameter": `((made, count) => new made(count).length)(values[1].constructor, 3)`,
  "through a property": `(() => { const kept = { made: values[1].constructor }; return new kept.made(3).length; })()`,
  "through a pattern": `(({ constructor: made }) => new made(3).length)(values[1])`,
  "through a descriptor": `(() => { const own = Object.getOwnPropertyDescriptor(Object.getPrototypeOf(values[1]), "constructor"); return new own.value(3).length; })()`,
  "through all descriptors": `(() => { const own = Object.getOwnPropertyDescriptors(Object.getPrototypeOf(values[1])); return new own["constructor"].value(3).length; })()`,
  "after a condition": `new (values[1].constructor || values[0].constructor)(3).length`,
  "by a name in a variable": `(() => { const key = ["constructor", "length"][values.length > 1 ? 0 : 1]; return new values[1][key](3).length; })()`,
  "by a name put together": `(() => { const part = values.length ? "tor" : ""; return values[1].constructor.name + new values[1]["construc" + part](3).length; })()`,
  "for a function of its own": `values[1].constructor.from("abc").join("-") + values[4].constructor.fromCharCode(65)`,
  "for a class to extend": `(() => { class More extends values[1].constructor { twice() { return this.length * 2; } } return new More(3).twice(); })()`,
};
for (const [how, call] of Object.entries(calls)) compiled(`a program can call a constructor that it finds ${how}`, () => expectSameAsBun(`${values}\npost(String(${call}));`));

test("a constructor that a program only recognises has no code in it", async () => {
  const directory = await mkdtemp(join(tmpdir(), "ink-constructors-"));
  const has = async (source: string) => {
    await writeFile(join(directory, "app.js"), source);
    return /^static Value array_construct\(.*\{/m.test(compile(join(directory, "app.js"), [join(directory, "app.js")], "test"));
  };
  try {
    expect(await has(`__inkPost([].constructor.name);`)).toBe(false);
    expect(await has(`__inkPost(String(new [].constructor(3).length));`)).toBe(true);
  } finally { await rm(directory, { recursive: true }); }
});
