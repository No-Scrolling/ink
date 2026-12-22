// Normalisation tables for unicode.c, derived from the compiler host's own tables.
// They are packed as variable-length integers, which unicode.c unpacks on first use.
const HANGUL = [0xac00, 0xd7a3];
const points = (text) => Array.from(text, (c) => c.codePointAt(0));
const differs = (text) => text.normalize("NFD") !== text;

// Combining classes are not exposed, but canonical reordering reveals their order.
const combiningRanks = () => {
  const marks = [];
  for (let c = 0x300; c < 0x20000; c++) {
    const x = String.fromCodePoint(c);
    if (/\p{M}/u.test(x) && !differs(x) && (differs(`a\u0345${x}`) || differs(`a${x}\u0334`))) marks.push(x);
  }
  const order = (x, y) => (differs(`a${x}${y}`) ? 1 : differs(`a${y}${x}`) ? -1 : 0);
  marks.sort(order);
  let rank = 1;
  const ranks = marks.map((x, i) => {
    if (i > 0 && order(marks[i - 1], x) !== 0) rank++;
    return [x.codePointAt(0), rank];
  });
  return ranks.sort((a, b) => a[0] - b[0]);
};

const pack = (bytes, ...values) => {
  for (let value of values) {
    for (; value > 127; value >>>= 7) bytes.push((value & 127) | 128);
    bytes.push(value);
  }
};
const array = (name, bytes) => `static const uint8_t ${name}[] = {${bytes}};\n`;

export const unicodeTables = (compatibility) => {
  // Each row: the step from the last code point, the length of its decomposition and whether
  // it composes back, then the decomposition. A longer one also gives what it composes from.
  const canonical = { bytes: [], rows: 0, points: 0, last: 0 };
  const compatible = { bytes: [], rows: 0, points: 0, last: 0 };
  let compositions = 0;
  const add = (table, c, list, first) => {
    pack(table.bytes, c - table.last, list.length * 2 + (first === undefined ? 0 : 1), ...list);
    if (first !== undefined && list.length > 2) pack(table.bytes, first);
    table.last = c;
    table.rows++;
    table.points += list.length;
  };
  for (let c = 0; c < 0x30000; c++) {
    if ((c >= 0xd800 && c <= 0xdfff) || (c >= HANGUL[0] && c <= HANGUL[1])) continue;
    const x = String.fromCodePoint(c);
    const d = x.normalize("NFD");
    if (d !== x) {
      const list = Array.from(d);
      const last = list.pop();
      const first = list.join("").normalize("NFC");
      const composes = last && Array.from(first).length === 1 && (first + last).normalize("NFC") === x;
      if (composes) compositions++;
      add(canonical, c, points(d), composes ? first.codePointAt(0) : undefined);
    }
    if (compatibility) {
      const k = x.normalize("NFKD");
      if (k !== d) add(compatible, c, points(k));
    }
  }

  // Runs of consecutive marks with one rank.
  const runs = [];
  for (const [c, rank] of combiningRanks()) {
    const run = runs.at(-1);
    if (run && run.start + run.length === c && run.rank === rank) run.length++;
    else runs.push({ start: c, length: 1, rank });
  }
  const combining = [];
  let end = 0;
  for (const { start, length, rank } of runs) {
    pack(combining, start - end, length, rank);
    end = start + length;
  }

  return (
    array("ink_packed_canonical", canonical.bytes) +
    array("ink_packed_compatible", compatible.rows ? compatible.bytes : [0]) +
    array("ink_packed_combining", combining) +
    `#define INK_CANONICAL_ROWS ${canonical.rows}\n` +
    `#define INK_COMPATIBLE_ROWS ${compatible.rows}\n` +
    `#define INK_DECOMPOSED_POINTS ${canonical.points + compatible.points}\n` +
    `#define INK_COMPOSITION_ROWS ${compositions}\n` +
    `#define INK_COMBINING_RUNS ${runs.length}\n`
  );
};
