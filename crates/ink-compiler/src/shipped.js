// Which of the code that a build was given is still in what it made.
//
// The source map of the result names where each piece of it came from, so a place in the text which no piece
// came from was left out. Asking Bun is what keeps this from disagreeing with what Bun leaves out.

const digits = "ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";

/** The positions in `text` that a source map leads to, in order. */
function positions(mappings, text) {
  const lines = [0], found = new Set();
  for (let at = text.indexOf("\n"); at >= 0; at = text.indexOf("\n", at + 1)) lines.push(at + 1);
  let line = 0, column = 0;
  for (const segment of mappings.split(/[;,]/)) {
    const values = [];
    let value = 0, shift = 0;
    for (const digit of segment) {
      const bits = digits.indexOf(digit);
      value |= (bits & 31) << shift;
      if (bits & 32) { shift += 5; continue; }
      values.push(value & 1 ? -(value >> 1) : value >> 1);
      value = shift = 0;
    }
    // A segment of one value belongs to no source.
    if (values.length < 4) continue;
    line += values[2];
    column += values[3];
    found.add(lines[line] + column);
  }
  return [...found].sort((a, b) => a - b);
}

/** The code of a build of `text` with an external source map, and whether some of a place in `text` is in that code. */
export async function shippedCode(result, text) {
  const { mappings } = JSON.parse(await result.outputs.find(item => item.kind === "sourcemap").text());
  const code = (await result.outputs.find(item => item.kind !== "sourcemap").text()).replace(/\n\/\/# debugId=\S*\s*$/, "\n");
  const kept = positions(mappings, text);
  if (!kept.length && code.length > 100) throw new Error("The source map of the program is empty");
  const isShipped = ({ start, end }) => {
    let low = 0, high = kept.length;
    while (low < high) {
      const middle = low + high >> 1;
      if (kept[middle] < start) low = middle + 1; else high = middle;
    }
    return kept[low] < end;
  };
  return { code, isShipped };
}
