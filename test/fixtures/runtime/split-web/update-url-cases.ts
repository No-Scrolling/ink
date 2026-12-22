// Freeze URL behaviour using the independent, published whatwg-url/tr46 parser.
// Ink no longer depends on it: run `bun add whatwg-url@14.2.0` in an empty directory, then run this
// from the repository root with that directory as the argument. Native contracts consume the snapshots.
import { createRequire } from "node:module";
import { resolve } from "node:path";
const require = createRequire(resolve(process.argv[2], "package.json"));
const { URL } = require("whatwg-url");
const revision = "8c17bfeb3e66a2986be16b0e004f85ace68db647";
const base = `https://raw.githubusercontent.com/web-platform-tests/wpt/${revision}/url/resources/`;
const read = async (name: string) => {
  const response = await fetch(base + name);
  if (!response.ok) throw new Error(`${name}: HTTP ${response.status}`);
  return response.json();
};
const urls = (await read("urltestdata.json")).filter((test: unknown) => typeof test === "object");
const setters = await read("setters_tests.json");
const cases = [
  ...urls.map((test: { input: string; base: string | null }) => ({ input: test.input, base: test.base })),
  ...["host", "hostname"].flatMap(property => setters[property].map((test: { href: string; new_value: string }) => ({ input: test.href, property, value: test.new_value }))),
];
// whatwg-url 14.2.0 misreads a character outside the Basic Multilingual Plane before `@`, and takes
// the scheme `constructor` for a special one. The Web Platform Tests' own answers stand for those.
const misread = /[\u{10000}-\u{10ffff}][^/?#]*@|^constructor:/u;
const expected = cases.map((test, index) => {
  if (misread.test(test.input) && urls[index]?.href) return urls[index].href;
  try {
    const url = new URL(test.input, test.base ?? undefined);
    if (test.property) url[test.property] = test.value;
    return url.href;
  } catch { return null; }
});
await Bun.write(`${import.meta.dir}/url-cases.json`, JSON.stringify(cases) + "\n");
await Bun.write(`${import.meta.dir}/url-tr46-expected.json`, JSON.stringify(expected) + "\n");
console.log(`Froze ${cases.length} URL cases from WPT ${revision}`);
