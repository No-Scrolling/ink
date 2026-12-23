// Compiles a regular expression to the program that runtime/regexp-match.c runs. runtime/regexp-compile.c
// does the same for patterns made while the app runs, step for step: both must give the same words.
//
// A program is: flags, the number of groups, the number of registers, where the code starts, where the
// case table is (or 0), the number of named groups, then each name as its group, length and units.

export const FLAGS = "dgimsuvy";
const bit = (flag: string) => 1 << FLAGS.indexOf(flag);

export enum Re { MATCH, CHAR, SET, JMP, SPLIT, SAVE, RESET, BOL, EOL, WORD, NOT_WORD, BACKREF, LOOK, ZERO, LOOP, MARK, CHECK, INC, RUN }
export const BACK = 0x100, LAZY = 0x200, ICASE = 0x400, MULTILINE = 0x800, NEGATE = 0x1000, WIDE_WORD = 0x2000;

/** Sorted ranges, as pairs of first and last code points. */
type Ranges = number[];
/** A set of characters and, with the `v` flag, of strings which are not one character. */
interface Set_ { ranges: Ranges; strings: number[][] }

const LAST = 0x10ffff;

export function normalise(ranges: Ranges): Ranges {
  const pairs: [number, number][] = [];
  for (let i = 0; i < ranges.length; i += 2) pairs.push([ranges[i], ranges[i + 1]]);
  pairs.sort((a, b) => a[0] - b[0]);
  const out: Ranges = [];
  for (const [from, to] of pairs) {
    if (out.length && from <= out[out.length - 1] + 1) out[out.length - 1] = Math.max(out[out.length - 1], to);
    else out.push(from, to);
  }
  return out;
}
function complement(ranges: Ranges): Ranges {
  const out: Ranges = [];
  let next = 0;
  for (let i = 0; i < ranges.length; i += 2) {
    if (ranges[i] > next) out.push(next, ranges[i] - 1);
    next = ranges[i + 1] + 1;
  }
  if (next <= LAST) out.push(next, LAST);
  return out;
}
const union = (a: Ranges, b: Ranges) => normalise(a.concat(b));
const intersect = (a: Ranges, b: Ranges) => complement(union(complement(a), complement(b)));
function includes(ranges: Ranges, c: number): boolean {
  let low = 0, high = ranges.length >> 1;
  while (low < high) {
    const middle = (low + high) >> 1;
    if (c > ranges[middle * 2 + 1]) low = middle + 1;
    else if (c < ranges[middle * 2]) high = middle;
    else return true;
  }
  return false;
}

// Case

/** Runs of `[first, last | 1 << 31 if every other one, difference]`: each member matches itself plus the difference. */
const caseRuns: Partial<Record<"unicode" | "legacy", number[]>> = {};

export function caseTable(unicode: boolean): number[] {
  const mode = unicode ? "unicode" : "legacy";
  if (caseRuns[mode]) return caseRuns[mode];
  const classes = new Map<number, number[]>(), parent = new Map<number, number>();
  const root = (c: number): number => { const p = parent.get(c); if (p === undefined || p === c) return c; const r = root(p); parent.set(c, r); return r; };
  const join = (a: number, b: number) => {
    const x = root(a), y = root(b);
    parent.set(x, x); parent.set(y, x);
  };
  const single = (text: string) => { const c = text.codePointAt(0)!; return text.length === (c > 0xffff ? 2 : 1) ? c : undefined; };
  for (let c = 0; c < (unicode ? 0x20000 : 0x10000); c++) {
    const text = String.fromCodePoint(c), upper = text.toUpperCase(), lower = text.toLowerCase();
    if (unicode) {
      for (const other of [single(upper), single(lower)]) {
        if (other !== undefined && other !== c && new RegExp(`^\\u{${c.toString(16)}}$`, "iu").test(String.fromCodePoint(other))) join(c, other);
      }
    } else if (upper !== text) {
      const other = single(upper);
      if (other !== undefined && (other >= 128 || c < 128)) join(c, other);
    }
  }
  if (unicode) { join(0x390, 0x1fd3); join(0x3b0, 0x1fe3); join(0xfb05, 0xfb06); }
  for (const c of parent.keys()) {
    const r = root(c);
    if (!classes.has(r)) classes.set(r, []);
    classes.get(r)!.push(c);
  }
  const differences = new Map<number, number[]>();
  for (const members of classes.values()) for (const a of members) for (const b of members) if (a !== b) {
    if (!differences.has(b - a)) differences.set(b - a, []);
    differences.get(b - a)!.push(a);
  }
  const runs: [number, number, number][] = [];
  for (const [difference, list] of differences) {
    list.sort((a, b) => a - b);
    for (let i = 0; i < list.length;) {
      const step = list[i + 1] - list[i] === 2 ? 2 : 1;
      let end = i;
      while (list[end + 1] - list[end] === step) end++;
      runs.push([list[i], (list[end] | (step === 2 ? 0x80000000 : 0)) >>> 0, difference >>> 0]);
      i = end + 1;
    }
  }
  runs.sort((a, b) => a[0] - b[0] || (a[2] | 0) - (b[2] | 0));
  return caseRuns[mode] = runs.flat();
}

/** The set and every character which matches one of its members without regard to case. */
function closure(ranges: Ranges, unicode: boolean): Ranges {
  const runs = caseTable(unicode), more: number[] = [];
  for (let i = 0; i < runs.length; i += 3) {
    const step = runs[i + 1] >>> 31 ? 2 : 1, last = runs[i + 1] & 0x7fffffff;
    for (let c = runs[i]; c <= last; c += step) {
      if (includes(ranges, c)) { const other = c + (runs[i + 2] | 0); more.push(other, other); }
    }
  }
  return more.length ? union(ranges, more) : ranges;
}

// Properties

let everything: string[] | undefined;
const properties = new Map<string, Ranges>();

/** The code points with a property, asked of the engine which runs the compiler. */
export function property(name: string): Ranges {
  let found = properties.get(name);
  if (found) return found;
  const pattern = new RegExp(`\\p{${name}}+`, "gu");
  if (!everything) {
    everything = ["", ""];
    // Kept apart so that no high surrogate meets a low one and makes a pair of them.
    for (let c = 0; c <= LAST; c++) everything[c < 0xdc00 ? 0 : 1] += String.fromCodePoint(c);
  }
  found = [];
  const point = (part: number, at: number) => part === 0 ? at : at < 0x10000 - 0xdc00 ? at + 0xdc00 : 0x10000 + ((at - (0x10000 - 0xdc00)) >> 1);
  for (let part = 0; part < 2; part++) {
    for (const match of everything[part].matchAll(pattern)) {
      const end = match.index + match[0].length, width = match[0].codePointAt(match[0].length - 2)! > 0xffff ? 2 : 1;
      found.push(point(part, match.index), point(part, end - width));
    }
  }
  found = normalise(found);
  properties.set(name, found);
  return found;
}

const digits: Ranges = [48, 57];
const wordCharacters: Ranges = [48, 57, 65, 90, 95, 95, 97, 122];
const spaces: Ranges = [9, 13, 32, 32, 160, 160, 0x1680, 0x1680, 0x2000, 0x200a, 0x2028, 0x2029, 0x202f, 0x202f, 0x205f, 0x205f, 0x3000, 0x3000, 0xfeff, 0xfeff];
const newlines: Ranges = [10, 10, 13, 13, 0x2028, 0x2029];

const isDigit = (c: number) => c >= 48 && c <= 57;
const hexValue = (c: number) => isDigit(c) ? c - 48 : (c | 32) >= 97 && (c | 32) <= 102 ? (c | 32) - 87 : -1;
const isLetter = (c: number) => (c | 32) >= 97 && (c | 32) <= 122;
const isSyntax = (c: number) => c > 0 && c < 128 && "^$\\.*+?()[]{}|/".includes(String.fromCharCode(c));

interface Name { group: number; name: string }

export function compileRegExp(pattern: string, flags: string): number[] {
  let bits = 0;
  for (const flag of flags) {
    if (!FLAGS.includes(flag) || bits & bit(flag)) throw new SyntaxError(`Invalid regular expression flags: ${flags}`);
    bits |= bit(flag);
  }
  const vMode = !!(bits & bit("v")), unicode = vMode || !!(bits & bit("u"));
  if (vMode && bits & bit("u")) throw new SyntaxError(`Invalid regular expression flags: ${flags}`);
  let ignoreCase = !!(bits & bit("i")), multiline = !!(bits & bit("m")), dotAll = !!(bits & bit("s"));
  const source = unicode ? Array.from(pattern, c => c.codePointAt(0)!) : Array.from({ length: pattern.length }, (_, i) => pattern.charCodeAt(i));
  const code: number[] = [];
  let at = 0, groups = 1, registers = 0, caseNeeded = false;
  const names: Name[] = [];
  /** Names which a group in the current alternative may already have. */
  let taken = new Set<string>();

  const fail = (why: string): never => { throw new SyntaxError(`Invalid regular expression: /${pattern}/${flags}: ${why}`); };
  const peek = (ahead = 0) => at + ahead < source.length ? source[at + ahead] : -1;
  const eat = (c: string) => peek() === c.charCodeAt(0) ? (at++, true) : false;
  const starts = (text: string) => { for (let i = 0; i < text.length; i++) if (peek(i) !== text.charCodeAt(i)) return false; at += text.length; return true; };

  // A first pass over the groups, as references may come before what they name.
  let total = 1, named = false;
  for (let i = 0, inClass = 0; i < source.length; i++) {
    const c = source[i];
    if (c === 92) i++;
    else if (c === 91) inClass = vMode ? inClass + 1 : 1;
    else if (c === 93) inClass = inClass && inClass - 1;
    else if (c === 40 && !inClass) {
      if (source[i + 1] !== 63) total++;
      else if (source[i + 2] === 60 && source[i + 3] !== 61 && source[i + 3] !== 33) {
        const from = at;
        at = i + 3;
        names.push({ group: total++, name: groupName() });
        at = from;
        named = true;
      }
    }
  }

  function hex(count: number): number {
    let value = 0;
    for (let i = 0; i < count; i++) {
      const digit = hexValue(peek(i));
      if (digit < 0) return -1;
      value = value * 16 + digit;
    }
    at += count;
    return value;
  }

  /** What follows `\u`, or -1. `wide` also reads a pair of escapes and braces. */
  function unicodeEscape(wide: boolean): number {
    const from = at;
    if (wide && eat("{")) {
      let value = 0, count = 0;
      for (; hexValue(peek()) >= 0; at++, count++) value = Math.min(value * 16 + hexValue(peek()), LAST + 1);
      if (!count || !eat("}") || value > LAST) fail("Invalid Unicode escape");
      return value;
    }
    const unit = hex(4);
    if (unit < 0) { at = from; return -1; }
    if (wide && unit >= 0xd800 && unit < 0xdc00 && peek() === 92 && peek(1) === 117) {
      const back = at;
      at += 2;
      const low = hex(4);
      if (low >= 0xdc00 && low < 0xe000) return 0x10000 + ((unit - 0xd800) << 10) + low - 0xdc00;
      at = back;
    }
    return unit;
  }

  /** A group's name and the `>` after it. */
  function groupName(): string {
    let name = "";
    for (;;) {
      let c = peek();
      at++;
      if (c === 62 && name) return name;
      if (c === 92) {
        if (!eat("u")) fail("Invalid capture group name");
        c = unicodeEscape(true);
      } else if (c >= 0xd800 && c < 0xdc00 && peek() >= 0xdc00 && peek() < 0xe000) c = 0x10000 + ((c - 0xd800) << 10) + source[at++] - 0xdc00;
      if (c < 0 || !(c === 36 || c === 95 || (c < 128 ? isLetter(c) || (name && isDigit(c)) : includes(property(name ? "ID_Continue" : "ID_Start"), c) || (name && (c === 0x200c || c === 0x200d))))) fail("Invalid capture group name");
      name += String.fromCodePoint(c);
    }
  }

  /** A character escape, after the backslash. */
  function characterEscape(inClass: boolean): number {
    const c = peek();
    if (c < 0) fail("\\ at end of pattern");
    at++;
    switch (c) {
      case 116: return 9;
      case 110: return 10;
      case 118: return 11;
      case 102: return 12;
      case 114: return 13;
      case 99: {
        const letter = peek();
        if (isLetter(letter) || (!unicode && inClass && (isDigit(letter) || letter === 95))) { at++; return letter % 32; }
        if (unicode) fail("Invalid control escape");
        // The backslash stands for itself, and the `c` is read again.
        at--;
        return 92;
      }
      case 120: {
        const value = hex(2);
        if (value >= 0) return value;
        if (unicode) fail("Invalid escape");
        return c;
      }
      case 117: {
        const value = unicodeEscape(unicode);
        if (value >= 0) return value;
        if (unicode) fail("Invalid Unicode escape");
        return c;
      }
    }
    if (c === 48 && !isDigit(peek())) return 0;
    if (unicode) {
      if (isSyntax(c) || (inClass && c === 45)) return c;
      fail("Invalid escape");
    }
    if (c >= 48 && c <= 55) {
      let value = c - 48;
      if (peek() >= 48 && peek() <= 55) value = value * 8 + source[at++] - 48;
      if (value < 32 && peek() >= 48 && peek() <= 55) value = value * 8 + source[at++] - 48;
      return value;
    }
    if (c === 107 && named) fail("Invalid named reference");
    return c;
  }

  /** `\d`, `\p{…}` and the like, after the backslash, as a set which is already closed over case. */
  function classEscape(): Set_ | undefined {
    const c = peek(), lower = c | 32, negate = c !== lower;
    let ranges: Ranges, strings: number[][] = [];
    if (lower === 100) ranges = digits;
    else if (lower === 115) ranges = spaces;
    else if (lower === 119) ranges = ignoreCase && unicode ? closure(wordCharacters, true) : wordCharacters;
    else if (lower === 112 && unicode) {
      at++;
      let name = "";
      if (!eat("{")) fail("Invalid property name");
      while (peek() >= 0 && peek() !== 125) name += String.fromCodePoint(source[at++]);
      if (!eat("}") || !/^[A-Za-z_]+(=[A-Za-z0-9_]+)?$/.test(name)) fail("Invalid property name");
      try { ranges = property(name); }
      catch { return fail("Invalid property name"); }
      if (vMode && ignoreCase) ranges = closure(ranges, true);
      return { ranges: negate ? complement(ranges) : ranges, strings };
    } else return;
    at++;
    return { ranges: negate ? complement(ranges) : ranges, strings };
  }

  const leaf = (ranges: Ranges): Ranges => vMode && ignoreCase ? closure(ranges, true) : ranges;

  // Classes

  /** One end of a range, or a whole set. */
  function classAtom(): number | Set_ {
    const c = source[at++];
    if (c !== 92) return c;
    const set = classEscape();
    if (set) return set;
    if (eat("b")) return 8;
    if (!unicode && peek() === 107) { at++; return 107; }
    return characterEscape(true);
  }

  function classRanges(): Set_ {
    const negate = eat("^");
    let ranges: Ranges = [];
    const add = (atom: number | Set_) => { if (typeof atom === "number") ranges.push(atom, atom); else ranges = ranges.concat(atom.ranges); };
    for (;;) {
      if (peek() < 0) fail("Unterminated character class");
      if (eat("]")) break;
      const first = classAtom();
      if (peek() === 45 && peek(1) !== 93 && peek(1) >= 0) {
        at++;
        const second = classAtom();
        if (typeof first === "number" && typeof second === "number") {
          if (first > second) fail("Range out of order in character class");
          ranges.push(first, second);
        } else {
          if (unicode) fail("Invalid character class");
          add(first); add(45); add(second);
        }
      } else add(first);
    }
    ranges = normalise(ranges);
    if (ignoreCase) ranges = closure(ranges, unicode);
    return { ranges: negate ? complement(ranges) : ranges, strings: [] };
  }

  const same = (a: number[], b: number[]) => a.length === b.length && a.every((c, i) => c === b[i]);
  const has = (set: Set_, string: number[]) => set.strings.some(each => same(each, string));

  function stringSet(list: number[][]): Set_ {
    const set: Set_ = { ranges: [], strings: [] };
    for (let string of list) {
      if (ignoreCase) string = string.map(c => smallest(c));
      if (string.length === 1) set.ranges.push(string[0], string[0]);
      else if (!has(set, string)) set.strings.push(string);
    }
    set.ranges = leaf(normalise(set.ranges));
    return set;
  }
  function smallest(c: number): number {
    const runs = caseTable(true);
    let least = c;
    for (let i = 0; i < runs.length; i += 3) {
      if (c >= runs[i] && c <= (runs[i + 1] & 0x7fffffff) && !(runs[i + 1] >>> 31 && (c - runs[i]) & 1)) least = Math.min(least, c + (runs[i + 2] | 0));
    }
    return least;
  }

  const reserved = "&!#$%*+,.:;<=>?@^`~", escapable = "&-!#%,:;<=>@`~";
  const among = (text: string, c: number) => c > 0 && c < 128 && text.includes(String.fromCharCode(c));

  function setCharacter(): number {
    const c = source[at++];
    if (c === 92) {
      if (eat("b")) return 8;
      if (among(escapable, peek())) return source[at++];
      return characterEscape(true);
    }
    if (among("()[]{}/-|", c) || (among(reserved, c) && peek() === c)) fail("Invalid character in class");
    return c;
  }

  /** A nested class, an escape for a set or for strings, or one character. */
  function operand(): number | Set_ {
    if (eat("[")) return classSet();
    if (peek() === 92) {
      at++;
      const set = classEscape();
      if (set) return set;
      if (eat("q")) {
        if (!eat("{")) fail("Invalid escape");
        const list: number[][] = [[]];
        for (;;) {
          if (peek() < 0) fail("Unterminated class string");
          if (eat("}")) break;
          if (eat("|")) list.push([]);
          else list[list.length - 1].push(setCharacter());
        }
        return stringSet(list);
      }
      at--;
    }
    return setCharacter();
  }
  const asSet = (atom: number | Set_): Set_ => typeof atom === "number" ? { ranges: leaf([atom, atom]), strings: [] } : atom;

  /** A class with the `v` flag, after its `[`. */
  function classSet(): Set_ {
    const negate = eat("^");
    let result: Set_ = { ranges: [], strings: [] };
    let operator = 0;
    for (let first = true; ; first = false) {
      if (peek() < 0) fail("Unterminated character class");
      if (eat("]")) break;
      if (!first && (starts("&&") || starts("--"))) {
        const c = source[at - 1];
        if (operator ? operator !== c : operator === 0 && first) fail("Invalid set operation");
        if (c === 38 && peek() === 38) fail("Invalid set operation");
        operator = c;
        if (peek() === 93 || peek() < 0) fail("Invalid set operation");
        const next = asSet(operand());
        if (c === 38) {
          result = { ranges: intersect(result.ranges, next.ranges), strings: result.strings.filter(each => has(next, each)) };
        } else {
          result = { ranges: intersect(result.ranges, complement(next.ranges)), strings: result.strings.filter(each => !has(next, each)) };
        }
        continue;
      }
      if (operator > 0) fail("Invalid set operation");
      const atom = operand();
      let set: Set_;
      if (typeof atom === "number" && peek() === 45 && peek(1) !== 45) {
        at++;
        if (peek() < 0 || peek() === 93 || peek() === 91) fail("Invalid character class range");
        const last = operand();
        if (typeof last !== "number" || atom > last) fail("Invalid character class range");
        set = { ranges: leaf([atom, last as number]), strings: [] };
        operator = -1;
      } else set = asSet(atom);
      // After one operand, `&&` and `--` may follow. After more, only more may.
      if (!first) operator = -1;
      result = { ranges: union(result.ranges, set.ranges), strings: result.strings.concat(set.strings.filter(each => !has(result, each))) };
    }
    if (negate) {
      if (result.strings.length) fail("Negated class may contain strings");
      result.ranges = complement(result.ranges);
    }
    return result;
  }

  // Code

  const insert = (where: number, words: number[]) => { code.splice(where, 0, ...words); };

  function emitSet(ranges: Ranges, back: number) {
    if (ranges.length === 2 && ranges[0] === ranges[1]) code.push(Re.CHAR | back, ranges[0]);
    else {
      code.push(Re.SET | back, ranges.length >> 1);
      for (const each of ranges) code.push(each);
    }
  }
  function emitCharacter(c: number, back: number) {
    emitSet(ignoreCase ? closure([c, c], unicode) : [c, c], back);
  }
  function emitClass(set: Set_, back: number) {
    if (!set.strings.length) { emitSet(set.ranges, back); return; }
    // The longest string which fits is tried first, then the single characters, and the empty one last.
    const list: (number[] | undefined)[] = set.strings.filter(each => each.length).sort((a, b) => b.length - a.length);
    if (set.ranges.length) list.push(undefined);
    if (set.strings.some(each => !each.length)) list.push([]);
    let jumps = 0;
    for (let i = 0; i < list.length; i++) {
      const start = code.length, last = i === list.length - 1;
      if (!last) code.push(Re.SPLIT, 0);
      const string = list[i];
      if (!string) emitSet(set.ranges, back);
      else for (let j = 0; j < string.length; j++) emitCharacter(string[back ? string.length - 1 - j : j], back);
      if (!last) {
        code.push(Re.JMP, jumps);
        jumps = code.length - 2;
        code[start + 1] = code.length - start;
      }
    }
    patch(jumps);
  }
  /** Points each jump of a chain, linked through their operands, at the end. */
  function patch(jumps: number) {
    while (jumps) {
      const next = code[jumps + 1];
      code[jumps + 1] = code.length - jumps;
      jumps = next;
    }
  }

  function disjunction(back: number) {
    let start = code.length, jumps = 0;
    const before = taken, after = new Set(before);
    for (;;) {
      taken = new Set(before);
      alternative(back);
      for (const name of taken) after.add(name);
      if (!eat("|")) break;
      insert(start, [Re.SPLIT, 0]);
      code.push(Re.JMP, jumps);
      jumps = code.length - 2;
      code[start + 1] = code.length - start;
      start = code.length;
    }
    taken = after;
    patch(jumps);
  }

  function alternative(back: number) {
    const start = code.length;
    while (peek() >= 0 && peek() !== 124 && peek() !== 41) {
      const from = code.length;
      term(back);
      // Backwards, the last term is matched first.
      if (back) insert(start, code.splice(from));
    }
  }

  function number(): number {
    let value = -1;
    while (isDigit(peek())) value = Math.min(Math.max(value, 0) * 10 + source[at++] - 48, 0x7fffffff);
    return value;
  }

  /** The counts of `{…}` if that is what is here. */
  function braces(): [number, number] | undefined {
    const from = at;
    if (!eat("{")) return;
    const min = number();
    let max = min;
    if (min >= 0 && eat(",")) { max = number(); if (max < 0) max = 0xffffffff; }
    if (min < 0 || !eat("}")) { at = from; return; }
    return [min, max];
  }

  function group(back: number) {
    disjunction(back);
    if (!eat(")")) fail("Unterminated group");
  }

  function look(behind: boolean, negate: boolean) {
    const start = code.length;
    code.push(Re.LOOK | (negate ? NEGATE : 0), 0);
    group(behind ? BACK : 0);
    code.push(Re.MATCH);
    code[start + 1] = code.length - start;
  }

  function term(back: number) {
    const start = code.length, firstGroup = groups, c = source[at++];
    let quantifiable = true;
    switch (c) {
      case 94: code.push(Re.BOL | (multiline ? MULTILINE : 0)); quantifiable = false; break;
      case 36: code.push(Re.EOL | (multiline ? MULTILINE : 0)); quantifiable = false; break;
      case 46: emitSet(dotAll ? [0, LAST] : complement(newlines), back); break;
      case 91: emitClass(vMode ? classSet() : classRanges(), back); break;
      case 40:
        if (!eat("?")) capture(back);
        else if (eat(":")) group(back);
        else if (eat("=")) { look(false, false); quantifiable = !unicode; }
        else if (eat("!")) { look(false, true); quantifiable = !unicode; }
        else if (starts("<=")) { look(true, false); quantifiable = false; }
        else if (starts("<!")) { look(true, true); quantifiable = false; }
        else if (eat("<")) {
          const name = groupName();
          if (taken.has(name)) fail("Duplicate capture group name");
          taken.add(name);
          capture(back);
        } else modifiers(back);
        break;
      case 42: case 43: case 63: fail("Nothing to repeat"); break;
      case 123:
        at--;
        if (unicode || braces()) fail("Nothing to repeat");
        at++;
        emitCharacter(c, back);
        break;
      case 93: case 125:
        if (unicode) fail("Lone quantifier brackets");
        emitCharacter(c, back);
        break;
      case 92:
        if (eat("b") || eat("B")) {
          code.push((source[at - 1] === 98 ? Re.WORD : Re.NOT_WORD) | (ignoreCase && unicode ? WIDE_WORD : 0));
          quantifiable = false;
        } else if (peek() >= 49 && peek() <= 57) {
          const from = at, wanted = number();
          if (wanted < total) backreference([wanted], back);
          else {
            if (unicode) fail("Invalid escape");
            at = from;
            if (peek() >= 56) emitCharacter(source[at++], back);
            else emitCharacter(characterEscape(false), back);
          }
        } else if (peek() === 107 && (unicode || named)) {
          at++;
          if (!eat("<")) fail("Invalid named reference");
          const name = groupName(), list = names.filter(each => each.name === name).map(each => each.group);
          if (!list.length) fail("Invalid named capture referenced");
          backreference(list, back);
        } else {
          const set = classEscape();
          if (!set) emitCharacter(characterEscape(false), back);
          else emitSet(ignoreCase ? closure(set.ranges, unicode) : set.ranges, back);
        }
        break;
      default: emitCharacter(c, back);
    }

    let min = 0, max = 0xffffffff;
    if (eat("*")) { /* any number */ }
    else if (eat("+")) min = 1;
    else if (eat("?")) max = 1;
    else {
      const counts = braces();
      if (!counts) {
        if (unicode && peek() === 123) fail("Incomplete quantifier");
        return;
      }
      [min, max] = counts;
      if (min > max) fail("Numbers out of order in {} quantifier");
    }
    if (!quantifiable) fail("Nothing to repeat");
    repeat(start, min, max, eat("?") ? LAZY : 0, firstGroup);
  }

  function repeat(start: number, min: number, max: number, lazy: number, firstGroup: number) {
    const length = code.length - start, op = code[start] & 0xff;
    // One character or set needs no state for each turn.
    if ((op === Re.CHAR && length === 2) || (op === Re.SET && length === 2 + code[start + 1] * 2)) {
      insert(start, [Re.RUN | lazy, min, max]);
      return;
    }
    const counter = registers++, mark = registers++, body = code.splice(start);
    code.push(Re.ZERO, counter);
    const loop = code.length;
    code.push(Re.LOOP | lazy, counter, min, max, 0, Re.MARK, mark);
    if (groups > firstGroup) code.push(Re.RESET, firstGroup * 2, (groups - firstGroup) * 2);
    for (const word of body) code.push(word);
    code.push(Re.CHECK, mark, counter, min, Re.INC, counter);
    code.push(Re.JMP, (loop - code.length) >>> 0);
    code[loop + 4] = code.length - loop;
  }

  function capture(back: number) {
    const index = groups++;
    code.push(Re.SAVE, index * 2 + (back ? 1 : 0));
    group(back);
    code.push(Re.SAVE, index * 2 + (back ? 0 : 1));
  }

  function backreference(list: number[], back: number) {
    if (ignoreCase) caseNeeded = true;
    code.push(Re.BACKREF | back | (ignoreCase ? ICASE : 0), list.length, ...list);
  }

  function modifiers(back: number) {
    const before = [ignoreCase, multiline, dotAll];
    let on = true, seen = "";
    for (;;) {
      if (eat(":")) break;
      if (on && eat("-")) { on = false; continue; }
      const flag = peek() < 128 && peek() >= 0 ? String.fromCharCode(source[at++]) : "";
      if (!flag || !"ims".includes(flag) || seen.includes(flag)) fail("Invalid group");
      seen += flag;
      if (flag === "i") ignoreCase = on;
      else if (flag === "m") multiline = on;
      else dotAll = on;
    }
    if (!on && !seen) fail("Invalid group");
    group(back);
    [ignoreCase, multiline, dotAll] = before;
  }

  code.push(Re.SAVE, 0);
  disjunction(0);
  if (at < source.length) fail("Unmatched ')'");
  code.push(Re.SAVE, 1, Re.MATCH);

  const header = [bits, groups, registers, 0, 0, names.length];
  for (const { group, name } of names) {
    header.push(group, name.length);
    for (let i = 0; i < name.length; i++) header.push(name.charCodeAt(i));
  }
  if (caseNeeded) {
    const table = caseTable(unicode);
    header[4] = header.length;
    header.push(table.length / 3, ...table);
  }
  header[3] = header.length;
  return header.concat(code).map(word => word >>> 0);
}

// Run as a program, writes the tables that runtime/regexp-compile.c needs, which compiles patterns that
// are only known when the app runs. test262 has a file naming every property, aliases included.
if (import.meta.main) {
  const fs = await import("node:fs");
  const generated = `${import.meta.dirname}/../../../test/conformance/test262/test/built-ins/RegExp/property-escapes/generated`;
  const names = new Set(["ID_Start", "ID_Continue"]);
  for (const file of fs.readdirSync(generated)) {
    if (!file.endsWith(".js")) continue;
    for (const [, name] of fs.readFileSync(`${generated}/${file}`, "utf8").matchAll(/\\[pP]\{([A-Za-z_]+(?:=[A-Za-z0-9_]+)?)\}/g)) names.add(name);
  }
  const sets = new Map<string, string[]>();
  for (const name of [...names].sort()) {
    let ranges: number[];
    try { ranges = property(name); }
    catch { continue; }
    const key = ranges.join();
    if (!sets.has(key)) sets.set(key, []);
    sets.get(key)!.push(name);
  }
  const bytes: number[] = [];
  const write = (value: number) => { for (; value > 127; value >>>= 7) bytes.push(value & 127 | 128); bytes.push(value); };
  /** Where membership changes. The symmetric difference of two sets changes where just one of them does. */
  const edges = (key: string) => new Set((key ? key.split(",").map(Number) : []).map((point, i) => point + (i & 1)));
  const xor = (a: Set<number>, b: Set<number>) => {
    const out = new Set(a);
    for (const point of b) if (!out.delete(point)) out.add(point);
    return out;
  };
  // Many properties are nearly the sum of others, such as a category and its parts, or the two
  // properties of a script, so each is written as what it differs by from those before it.
  const written: Set<number>[] = [];
  for (const [key, list] of [...sets].sort((a, b) => a[0].length - b[0].length)) {
    for (const name of list) bytes.push(...Buffer.from(name), 0);
    bytes.push(0);
    const whole = edges(key), references: number[] = [];
    let rest = whole;
    for (;;) {
      let best = -1, size = rest.size - 1;
      written.forEach((other, index) => {
        let shared = 0;
        for (const point of other) if (rest.has(point)) shared++;
        const left = rest.size + other.size - shared * 2;
        if (left < size) best = index, size = left;
      });
      if (best < 0 || references.length === 255) break;
      references.push(best);
      rest = xor(rest, written[best]);
    }
    written.push(whole);
    bytes.push(references.length);
    for (const index of references) write(index);
    write(rest.size);
    let last = 0;
    for (const point of [...rest].sort((a, b) => a - b)) { write(point - last); last = point; }
  }
  bytes.push(0);
  const lines = <T>(list: T[]) => Array.from({ length: Math.ceil(list.length / 24) }, (_, i) => `  ${list.slice(i * 24, i * 24 + 24).join(",")},`).join("\n");
  const cases = (unicode: boolean) => { const table = caseTable(unicode); return lines([table.length / 3, ...table]); };
  fs.writeFileSync(`${import.meta.dirname}/runtime/regexp-tables.c`, `// Made by \`bun ../regexp.ts\`. Unicode ${process.versions.unicode}.

// For each case table: the number of runs, then each as caseTable in ../regexp.ts gives them.
static const u32 re_case_unicode[] = {
${cases(true)}
};
static const u32 re_case_legacy[] = {
${cases(false)}
};
// Each property: its names, an empty one, the number of earlier properties which it differs from and
// their numbers, then how many places differ and the distance to each from the one before. All the
// numbers but the first are base 128, least digits first.
static const u8 re_properties[] = {
${lines(bytes)}
};
`);
  console.log(`${sets.size} properties, ${bytes.length} bytes`);
}
