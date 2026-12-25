// Which line of the app each part of a release's bundle comes from.
//
// A bundle is made in steps, each from the text of the one before. `linesOf` follows them back.
import { existsSync, readFileSync } from "node:fs";
import { relative } from "node:path";

const digits = "ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";

/** The segments of a source map: for each line, columns in order with the source, line and column they come from. */
function segments(mappings) {
  let source = 0, line = 0, column = 0;
  return mappings.split(";").map(text => {
    let at = 0;
    return text.split(",").flatMap(segment => {
      const values = [];
      let value = 0, shift = 0;
      for (const digit of segment) {
        const bits = digits.indexOf(digit);
        value |= (bits & 31) << shift;
        if (bits & 32) { shift += 5; continue; }
        values.push(value & 1 ? -(value >> 1) : value >> 1);
        value = shift = 0;
      }
      if (values.length) at += values[0];
      if (values.length < 4) return [];
      source += values[1]; line += values[2]; column += values[3];
      return [{ at, source, line, column }];
    });
  });
}

/** The last segment at or before a column, or else the first of the line. */
function segmentAt(line, column) {
  let low = 0, high = line?.length ?? 0;
  while (low < high) { const middle = low + high >> 1; if (line[middle].at <= column) low = middle + 1; else high = middle; }
  return line?.[Math.max(low - 1, 0)];
}

/** The code and the source map of each file that a build made, by its path. Bun can give a file the map of another as its own. */
export async function codeAndMap(outputs) {
  const maps = new Map(outputs.filter(item => item.kind === "sourcemap").map(item => [item.path, item]));
  return new Map(await Promise.all(outputs.filter(item => item.kind !== "sourcemap").map(async item => {
    const path = item.path.replace(/^\.\//, ""), map = JSON.parse(await maps.get(`${item.path}.map`).text());
    return [path, { code: (await item.text()).replace(/\n\/\/# debugId=\S*\s*$/, "\n"), map }];
  })));
}

/** Where a place in what Bun made comes from. `inner` has the source maps of files that were changed before. */
export function originalLines(map, pathOf, inner) {
  const lines = segments(map.mappings), changed = new Map();
  return (line, column) => {
    const found = segmentAt(lines[line], column);
    if (!found) return;
    const file = pathOf(map.sources[found.source]);
    if (!changed.has(file)) changed.set(file, inner.has(file) ? segments(inner.get(file).mappings) : undefined);
    const before = changed.get(file);
    if (!before) return { file, line: found.line };
    const first = segmentAt(before[found.line], found.column);
    return first && { file, line: first.line };
  };
}

const startsOf = text => [0, ...[...text.matchAll(/\n/g)].map(match => match.index + 1)];

/** Where a place in a text comes from that was joined from files. `originals` has the code of each and what gives its original lines. */
export function joinedLines(text, origins, originals) {
  const starts = startsOf(text), startsIn = new Map([...originals].map(([file, { code }]) => [file, startsOf(code)]));
  const last = (count, at, place) => {
    let low = 0, high = count;
    while (low < high) { const middle = low + high >> 1; if (at(middle) <= place) low = middle + 1; else high = middle; }
    return low - 1;
  };
  return (line, column) => {
    const place = starts[line] + column, origin = origins[last(origins.length, index => origins[index].at, place)], original = originals.get(origin?.file);
    if (!original) return;
    const from = origin.from + place - origin.at, inFile = startsIn.get(origin.file), found = last(inFile.length, index => inFile[index], from);
    return original.lines(found, from - inFile[found]);
  };
}

/** For each line of `after`, the line of `before` it was. Lines are only left out or changed in place, never moved. */
export function keptLines(before, after) {
  const from = before.split("\n"), to = after.split("\n"), places = new Map(), kept = [];
  from.forEach((line, index) => { if (line.trim()) places.set(line, [...places.get(line) ?? [], index]); });
  // The longest run of lines that are in both, in order: those that are there once in each, and then what is next to them.
  const once = new Map();
  for (const line of to) once.set(line, (once.get(line) ?? 0) + 1);
  const pairs = to.flatMap((line, index) => once.get(line) === 1 && places.get(line)?.length === 1 ? [[index, places.get(line)[0]]] : []);
  const ends = [], previous = [];
  pairs.forEach(([, place], index) => {
    let low = 0, high = ends.length;
    while (low < high) { const middle = low + high >> 1; if (pairs[ends[middle]][1] < place) low = middle + 1; else high = middle; }
    previous[index] = ends[low - 1];
    ends[low] = index;
  });
  for (let at = ends.at(-1); at !== undefined; at = previous[at]) kept[pairs[at][0]] = pairs[at][1];
  let last = -1;
  const bounds = [];
  for (let index = to.length - 1, next = from.length; index >= 0; index--) { bounds[index] = next; if (kept[index] !== undefined) next = kept[index]; }
  for (let index = 0; index < to.length; index++) {
    if (kept[index] === undefined && to[index].trim()) {
      const start = to[index].trim().slice(0, 12);
      for (let place = last + 1; place < bounds[index]; place++) if (from[place] === to[index]) { kept[index] = place; break; }
      if (kept[index] === undefined) for (let place = last + 1; place < bounds[index]; place++) if (from[place].trim().startsWith(start)) { kept[index] = place; break; }
    }
    if (kept[index] !== undefined) last = kept[index];
  }
  return kept;
}

/** What a file calls something whose name got a number, because another file has one of that name too. */
function nameBefore(name, line) {
  const has = each => new RegExp(`(?<![\\w$])${each.replaceAll("$", "\\$")}(?![\\w$])`).test(line);
  for (let end = name.length; end > 0 && (end === name.length || /[\d$]/.test(name[end])); end--) if (has(name.slice(0, end))) return name.slice(0, end);
  return name;
}

/**
 * Where each part of `code` starts, the number of the file it comes from and its line there. Also where a function,
 * class or variable gets a name that is not the one it has in its file, and that name. `code` was made with `map` from
 * the text that `originally` knows.
 */
export function linesOf(code, map, originally, root) {
  const files = [], numbers = new Map(), parts = [], names = [], texts = new Map(), before = map.sourcesContent[0].split("\n");
  const lines = segments(map.mappings);
  let start = 0;
  code.split("\n").forEach((text, line) => {
    for (const place of lines[line] ?? []) {
      // The path of a module was longer when Bun wrote it.
      if (place.at >= text.length) break;
      const found = originally(place.line, place.column);
      if (!found) continue;
      if (!numbers.has(found.file)) { numbers.set(found.file, files.length); files.push(found.file.startsWith(root + "/") ? relative(root, found.file) : found.file.replace(/^.*\/(?=node_modules\/|packages\/)/, "")); }
      const file = numbers.get(found.file);
      if (parts.at(-1)?.[1] !== file || parts.at(-1)[2] !== found.line + 1) parts.push([start + place.at, file, found.line + 1]);
      const [name] = /^[A-Za-z_$][\w$]*/.exec(text.slice(place.at, place.at + 200)) ?? [];
      if (!name || !/^\s*=(?![=>])/.test(text.slice(place.at + name.length, place.at + name.length + 4)) && !/\b(?:function\*?|class)\s+$/.test(text.slice(Math.max(place.at - 12, 0), place.at))) continue;
      const [longer] = /^[A-Za-z_$][\w$]*/.exec(before[place.line].slice(place.column)) ?? [];
      if (!longer) continue;
      // What Ink puts in place of a missing module is not in a file.
      if (!texts.has(found.file)) texts.set(found.file, existsSync(found.file) ? readFileSync(found.file, "utf8").split("\n") : []);
      const first = nameBefore(longer, texts.get(found.file)[found.line] ?? "");
      if (first !== name) names.push([start + place.at, first]);
    }
    start += text.length + 1;
  });
  return { files, parts, names };
}
