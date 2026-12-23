// The properties of strings that a pattern with the `v` flag can name, such as `\p{RGI_Emoji}`. The
// engine of the compiler cannot list them, so they are read from the previous compiler's copy of
// Unicode's emoji sequences. `vendor/porffor/compiler/gen/unicode.mjs` says how they are packed.

import fs from "node:fs";
import path from "node:path";

const names = ["Basic_Emoji", "Emoji_Keycap_Sequence", "RGI_Emoji_Flag_Sequence", "RGI_Emoji_Modifier_Sequence", "RGI_Emoji_Tag_Sequence", "RGI_Emoji_ZWJ_Sequence"];
let all: number[][][] | undefined;

function unpack(): number[][][] {
  const source = fs.readFileSync(path.join(import.meta.dir, "../../../vendor/porffor/compiler/builtins/regexp_unicode.ts"), "utf8");
  const packed = source.match(/ucdStrs = \(\): bytestring => '((?:[^'\\]|\\.)*)'/)![1]
    .replace(/\\(?:x([0-9a-f]{2})|(.))/g, (_, hex, plain) => hex ? String.fromCharCode(parseInt(hex, 16)) : plain);
  let at = 0;
  const next = () => {
    let value = 0;
    for (let shift = 0; ; shift += 7) {
      const byte = packed.charCodeAt(at++);
      value |= (byte & 127) << shift;
      if (byte < 128) return value;
    }
  };
  return names.map(() => {
    const strings: number[][] = [];
    // Characters on their own, then those followed by the emoji variation selector.
    for (const after of [[], [0xfe0f]]) {
      for (let count = next(), from = 0; count > 0; count--) {
        const first = from + next(), last = first + next();
        for (let c = first; c <= last; c++) strings.push([c, ...after]);
        from = last + 1;
      }
    }
    // Then shapes of sequences, with the skin tones that go in the gaps of each.
    for (let shapes = next(), previous = 0; shapes > 0; shapes--) {
      const shape = Array.from({ length: next() }, () => {
        const item = next();
        if (item < 3) return [-1, 0x200d, 0xfe0f][item];
        const step = item - 3;
        return previous += step & 1 ? -(step + 1) / 2 : step / 2;
      });
      const gaps = shape.filter(c => c < 0).length;
      if (!gaps) { strings.push(shape); continue; }
      const kind = next(), every = Array.from({ length: 5 ** gaps }, (_, i) => i);
      const tones = kind === 0 ? every : kind === 1 ? every.filter(i => Math.floor(i / 5) !== i % 5) : Array.from({ length: kind - 2 }, next);
      for (let packedTones of tones) {
        const string = [...shape];
        for (let i = string.length - 1; i >= 0; i--) if (shape[i] < 0) { string[i] = 0x1f3fb + packedTones % 5; packedTones = Math.floor(packedTones / 5); }
        strings.push(string);
      }
    }
    return strings;
  });
}

/** The strings of a property, or nothing if it is not one of strings. */
export function emoji(name: string): number[][] | undefined {
  const at = names.indexOf(name);
  if (at < 0 && name !== "RGI_Emoji") return;
  all ??= unpack();
  return at < 0 ? all.flat() : all[at];
}
