// The Unicode tables of the runtime, derived from the compiler host's own. Each is made only for a
// program which reaches a definition that mentions it.
import { unicodeTables } from "../program/unicode.js";

// Runs of code points which map by the same step, each as the gap since the last one, its length
// and whether it takes every other point, then the step.
function runs(map: (c: number) => number): number[] {
  const found: { start: number; count: number; step: number; delta: number }[] = [];
  for (let c = 0x100; c < 0x20000; c++) {
    const delta = map(c);
    if (!delta) continue;
    const last = found.at(-1);
    const step = last && c - (last.start + (last.count - 1) * last.step);
    if (last && last.delta === delta && (step === 1 || step === 2) && (last.count === 1 || step === last.step)) { last.step = step; last.count++; }
    else found.push({ start: c, count: 1, step: 1, delta });
  }
  // A lone run of one point which alternates is shorter as it is, so no more passes are needed.
  const bytes: number[] = [];
  const pack = (value: number) => { for (; value > 127; value >>>= 7) bytes.push(value & 127 | 128); bytes.push(value); };
  let end = 0;
  for (const { start, count, step, delta } of found) {
    pack(start - end);
    pack(count * 2 + step - 1);
    pack(delta < 0 ? -delta * 2 - 1 : delta * 2);
    end = start + (count - 1) * step + 1;
  }
  return bytes;
}

const array = (type: string, name: string, items: number[]) => `static const ${type} ${name}[] = { ${items.join(",")} };`;

const mapping = (convert: (text: string) => string) => (c: number) => {
  const to = convert(String.fromCodePoint(c));
  const point = to.codePointAt(0)!;
  return to === String.fromCodePoint(point) ? point - c : 0;
};
const property = (pattern: RegExp) => (c: number) => pattern.test(String.fromCodePoint(c)) ? 1 : 0;

/** The characters which become more than one, each with how many and what they are. */
function special(): number[] {
  const all: number[] = [];
  for (let c = 0x100; c < 0x10000; c++) {
    if (c >= 0xd800 && c <= 0xdfff) continue;
    const to = String.fromCharCode(c).toUpperCase();
    if (to.length > 1) all.push(c, to.length, ...Array.from(to, each => each.charCodeAt(0)));
  }
  return all;
}

const tables: Record<string, () => string> = {
  case_upper_runs: () => array("u8", "case_upper_runs", runs(mapping(text => text.toUpperCase()))),
  case_lower_runs: () => array("u8", "case_lower_runs", runs(mapping(text => text.toLowerCase()))),
  case_upper_special: () => array("u16", "case_upper_special", special()),
  // Only for the Greek sigma, whose lower case depends on what is around it.
  cased_runs: () => array("u8", "cased_runs", runs(property(/\p{Cased}/u))),
  case_ignorable_runs: () => array("u8", "case_ignorable_runs", runs(property(/\p{Case_Ignorable}/u))),
};

const normalisation = new Set(["ink_packed_canonical", "ink_packed_compatible", "ink_packed_combining", "INK_CANONICAL_ROWS", "INK_COMPATIBLE_ROWS", "INK_DECOMPOSED_POINTS", "INK_COMPOSITION_ROWS", "INK_COMBINING_RUNS"]);

/** The C that defines `name`, if it is a table. Only `normalize` needs the compatibility forms. */
export function table(name: string, names: Set<string>): string | undefined {
  if (normalisation.has(name)) return unicodeTables(names.has("normalize"));
  return Object.hasOwn(tables, name) ? tables[name]() : undefined;
}
