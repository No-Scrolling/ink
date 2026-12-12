/// <reference lib="es2023.array" />

const titles = ["é", "Z", "E\u0301", "a", "😀", "\ue000"];
const rows = Object.freeze(Array.from({ length: 24 }, (_, id) => ({
  id, title: titles[id % titles.length], rank: Math.floor(id / 12),
})));

export function dataViews() {
  const ordered = rows.toSorted((a, b) =>
    a.title.toLowerCase().localeCompare(b.title.toLowerCase()) || b.rank - a.rank);
  const query = "Z";
  const matching = rows.filter(row => row.title.toLowerCase().includes(query.toLowerCase()))
    .sort((a, b) => b.id - a.id);
  const copy = [...rows];
  const inPlace = copy.sort((a, b) => b.id - a.id);
  return {
    ordered: ordered.map(row => row.id),
    matching: matching.map(row => row.id),
    original: rows.every((row, i) => row.id === i) && ordered.every(row => row === rows[row.id]),
    inPlace: copy === inPlace && copy.every((row, i) => row === rows[23 - i]),
  };
}

export function customViews() {
  const records = Array.from({ length: 24 }, (_, id) => ({ id, title: String(id) }));
  let reads = 0;
  const custom = Object.defineProperty([...records], "toSorted", {
    get() { reads++; return () => [records[4]]; },
  });
  const result = custom.toSorted((a, b) => b.id - a.id);
  const source = [...records];
  delete source[1];
  const sparse = source.sort((a, b) => b.id - a.id);

  const original = String.prototype.localeCompare;
  try {
    String.prototype.localeCompare = () => 0;
    return {
      reads, custom: result.map(row => row.id),
      sparse: [sparse[0].id, sparse[22].id, 23 in sparse],
      stable: records.toSorted((a, b) => a.title.localeCompare(b.title))
        .every((row, i) => row === records[i]),
    };
  } finally {
    String.prototype.localeCompare = original;
  }
}
