// Normalisation tables for unicode.c, derived from the compiler host's own tables.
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

export const unicodeTables = (compatibility) => {
  const data = [];
  const canonical = [];
  const compatible = [];
  const compositions = [];
  const add = (table, c, text) => {
    const list = points(text);
    table.push([c, data.length, list.length]);
    data.push(...list);
  };
  for (let c = 0; c < 0x30000; c++) {
    if ((c >= 0xd800 && c <= 0xdfff) || (c >= HANGUL[0] && c <= HANGUL[1])) continue;
    const x = String.fromCodePoint(c);
    const d = x.normalize("NFD");
    if (d !== x) {
      add(canonical, c, d);
      const list = Array.from(d);
      const last = list.pop();
      const first = list.join("").normalize("NFC");
      if (last && Array.from(first).length === 1 && (first + last).normalize("NFC") === x) {
        compositions.push([first.codePointAt(0), last.codePointAt(0), c]);
      }
    }
    if (compatibility) {
      const k = x.normalize("NFKD");
      if (k !== d) add(compatible, c, k);
    }
  }
  compositions.sort((a, b) => a[0] - b[0] || a[1] - b[1]);

  const table = (name, rows) =>
    `static const uint32_t ${name}[][3] = {${(rows.length ? rows : [[0, 0, 0]]).map((r) => `{${r}}`).join(",")}};\n`;
  return (
    `static const uint32_t ink_decomposed[] = {${data}};\n` +
    table("ink_canonical", canonical) +
    table("ink_compatible", compatible) +
    table("ink_compositions", compositions) +
    table("ink_combining", combiningRanks().map(([c, rank]) => [c, rank, 0]))
  );
};
