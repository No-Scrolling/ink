import { expect, test } from "bun:test";
import { mkdtemp, rm, writeFile } from "node:fs/promises";
import { tmpdir } from "node:os";
import { resolve } from "node:path";
import { intlCapabilities } from "../../crates/ink-runtime/native/link";
import { programCompiler } from "../native/program";

async function withProgram<T>(source: string, use: (output: string) => T | Promise<T>) {
  const output = await mkdtemp(resolve(tmpdir(), "ink-intl-"));
  try {
    await writeFile(`${output}/app.js`, source);
    return await use(output);
  } finally { await rm(output, { recursive: true, force: true }); }
}

/** What the C of a program asks its host for. */
const calls = (source: string) => withProgram(source, async output => {
  const { stderr } = Bun.spawnSync([process.execPath, programCompiler, `${output}/app.js`, `${output}/app.c`, "test"]);
  expect(stderr.toString()).toBe("");
  const c = await Bun.file(`${output}/app.c`).text();
  return ["intl", "locale", "orders", "collator", "compare"].filter(name => c.includes(`HOST(${name},`));
});

// Sorting and formatting are separate for a program, and one which does neither has nothing of them.
test.concurrent.each([
  ["__inkPost(String(new Date(0).getTime() + 1.5));", []],
  ["__inkPost(['b', 'a'].sort((a, b) => a.localeCompare(b)).join());", ["compare"]],
  ["__inkPost(['b', 'a'].sort((a, b) => a.localeCompare(b, 'sv')).join());", ["locale", "orders", "collator", "compare"]],
  ["__inkPost(['b', 'a'].sort(new Intl.Collator('sv').compare).join());", ["locale", "orders", "collator", "compare"]],
  ["__inkPost(new Date(0).toLocaleTimeString('sv'));", ["intl", "locale"]],
  ["__inkPost(new Intl.NumberFormat('sv').format(1));", ["intl", "locale"]],
] as const)("%s asks the host only for what it does", async (source, expected) => {
  expect(await calls(source)).toEqual([...expected]);
});

test.each([
  ["nothing about a locale", "post(new Date(0).toISOString() + (1.5).toFixed(2));", []],
  ["only whether there is an Intl", "post(typeof Intl);", []],
  ["a number", "post((1.5).toLocaleString());", ["intl", "intl-numbers"]],
  ["a list, which could hold either", "post([new Date(0), 1.5].toLocaleString());", ["intl", "intl-dates", "intl-numbers"]],
  ["date formats", "post(new Intl.DateTimeFormat('en-GB').format(0));", ["intl", "intl-dates"]],
  ["plurals", "post(new globalThis.Intl.PluralRules('en').select(1));", ["intl", "intl-numbers"]],
  ["canonical locales", "const { getCanonicalLocales } = Intl; post(getCanonicalLocales('EN').join());", []],
  ["a sort for a language", "post('a'.localeCompare('b', 'sv'));", []],
  ["a method whose name is joined as it runs", "post(new Date(0)[`toLocale${Date.now() ? 'Date' : 'Time'}String`]());", ["intl", "intl-dates", "intl-numbers"]],
  ["a constructor that is looked up", "const all = Intl; post(['NumberFormat'].map(name => new all[name]('en').format(1)).join());", ["intl", "intl-numbers"]],
] as const)("a program which uses %s needs only the Android code for it", async (_, source, expected) => {
  expect(await withProgram(source, output => intlCapabilities("", [`${output}/app.js`]))).toEqual([...expected]);
});
