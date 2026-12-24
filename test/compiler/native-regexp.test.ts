// The native compiler has two compilers for regular expressions: in TypeScript for literals, and in C
// for patterns made while the app runs. A pattern must not change its meaning between them.
import { expect, test } from "bun:test";
import { existsSync, readdirSync, readFileSync } from "node:fs";
import { mkdtemp, rm, writeFile } from "node:fs/promises";
import { tmpdir } from "node:os";
import { resolve } from "node:path";
import { expectPosts, expectSameAsBun, minute } from "./native-program";
import { parse } from "../../crates/ink-runtime/native/parse.ts";
import { compileRegExp } from "../../crates/ink-runtime/native/regexp.ts";

const repository = resolve(import.meta.dir, "../..");
const suite = resolve(repository, "test/conformance/test262/test");

function patterns() {
  const found = new Map<string, [pattern: string, flags: string]>();
  const add = (pattern: string, flags: string) => found.set(`${flags}\t${pattern}`, [pattern, flags]);
  const walk = (node: any) => {
    if (!node || typeof node !== "object") return;
    if (Array.isArray(node)) return node.forEach(walk);
    if (node.type === "Literal" && node.regex) add(node.regex.pattern, node.regex.flags);
    const [first, second] = node.callee?.name === "RegExp" ? node.arguments : [];
    if (typeof first?.value === "string" && (!second || typeof second.value === "string")) add(first.value, second?.value ?? "");
    for (const key in node) walk(node[key]);
  };
  for (const directory of ["built-ins/RegExp", "language/literals/regexp"]) {
    for (const file of readdirSync(`${suite}/${directory}`, { recursive: true }) as string[]) {
      // The generated property tests differ only in the property, and there are hundreds.
      if (!file.endsWith(".js") || file.startsWith("property-escapes/generated/")) continue;
      try { walk(parse(readFileSync(`${suite}/${directory}/${file}`, "utf8"), "script")); }
      catch { /* Tests of syntax errors do not parse. */ }
    }
  }
  // The run-time compiler asks ICU, and Apple's gives some private use characters a script.
  return [...found.values()].filter(([pattern]) => !/=(?:Unknown|Zzzz)\}/.test(pattern));
}

test.skipIf(!existsSync(suite))("both regular expression compilers give the same programs for test262's patterns", async () => {
  const output = await mkdtemp(resolve(tmpdir(), "ink-regexp-"));
  try {
    const native = resolve(repository, "crates/ink-runtime/native/runtime");
    // The runtime's linker adds prototypes. These are the ones that recursion needs.
    const compiler = readFileSync(`${native}/regexp-compile.c`, "utf8").replace(/^#define RE_LAST .*$/m, "$&\nstatic ReSet re_class_set(RePattern*);\nstatic void re_term(RePattern*, u32);");
    await writeFile(`${output}/regexp-compile.c`, compiler);
    await writeFile(`${output}/harness.c`, readFileSync(resolve(import.meta.dir, "native-regexp.c"), "utf8"));
    const built = Bun.spawnSync(["clang", "-w", "-O1", ...process.arch === "arm64" ? ["-ffixed-x27", "-ffixed-x28"] : [], `-I${output}`, `-I${native}`, `-I${native}/../../program`, "-o", `${output}/harness`, `${output}/harness.c`], { stderr: "pipe" });
    expect(built.stderr.toString()).toBe("");

    const list = patterns();
    expect(list.length).toBeGreaterThan(500);
    const hex = (text: string) => Array.from({ length: text.length }, (_, i) => text.charCodeAt(i).toString(16).padStart(4, "0")).join("");
    const run = Bun.spawnSync([`${output}/harness`], { stdin: Buffer.from(list.map(([pattern, flags]) => `${flags}\t${hex(pattern)}\n`).join("")) });
    const made = run.stdout.toString().split("\n");
    const different = list.filter(([pattern, flags], at) => {
      let expected = "rejected";
      // Only literals take properties of strings: their members are not in the runtime, so `new RegExp` refuses them.
      if (!/\\p\{(Basic_Emoji|Emoji_Keycap_Sequence|RGI_Emoji\w*)\}/.test(pattern))
        try { expected = `${compileRegExp(pattern, flags).join(" ")} `; }
        catch (error) { if (!(error instanceof SyntaxError)) throw error; }
      return made[at] !== expected;
    });
    expect(different).toEqual([]);
  } finally { await rm(output, { recursive: true, force: true }); }
}, 120_000);

const compiled = test.skipIf(process.arch !== "arm64");

// Going back to every way to match these, as they are written, would take from hours to longer than the universe is old.
compiled("a pattern that can match one text in very many ways soon has an answer", () => expectPosts(`
  const a = "a".repeat(40), out = [];
  const show = match => out.push(match ? match.index + ":" + Array.from(match, each => each === undefined ? "-" : each.length).join("/") : "none");
  show(/(a+)+$/.exec(a + "!"));
  show(/^(a|aa)+$/.exec(a + "!"));
  show(/^(?:(a*)*b|(a+)(a+))/.exec(a + "!"));
  show(/^(?=(a+)+$)a/.exec(a + "!"));
  show(/^(?!(?:a+)+$)(a)/.exec(a + "!"));
  show(/(?<=^(?:a+)+)!!/.exec(a + "!"));
  show(/^(?:a{1,5}){2,30}$/.exec(a + a + "!"));
  show(/^(?:a?){40}a{40}$/.exec(a));
  show(/^(a+)+?\\1$/.exec(a + "!"));
  show(/^(\\w+\\s?)*$/.exec("many words that end with a mark that is not one!"));
  show(new RegExp("^(([a-z])+.)+[A-Z]([a-z])+$").exec(a));
  show(/(x+x+)+y/.exec("x".repeat(3000)));
  post(out.join());
`, "none,none,0:40/-/39/1,none,0:1/1,none,none,0:40,none,none,none,none"), minute);

// The first alternative goes back often enough for the search to start to keep track of where it has been. That
// must not change what the second one finds.
compiled("what a pattern matches does not depend on how long the search has been", () => expectSameAsBun(`
  const patterns = [
    "(a|ab)(c|bcd)*(d*)", "(a*)*", "(a*)+b", "(a*?)*?c", "(?:a|(b))*", "(?:(a)|b)*c", "(z)((a+)?(b+)?(c))*", "(?:a*?){2,}b", "(?:|a)+b", "(?:a|)+c", "(?:(?:a?)+b?){2,3}c",
    "(?=(a+))a*b\\\\1", "(?=(a*?)b)(?:a|b)*c", "(?!(?:a|b)*d)(?:a|b)*(c)", "(?:(?=(a|ab))\\\\1)*c", "(?:a(?=b)|b(?=c)|c)+$", "(?:a(?!b)|b)*", "(?:(?<=a)b|(?<=b)a|a)+c", "(?:.(?<=(a+)b*))+c",
    "(a+)(?:b|\\\\1)*c", "(?:(a)|(b)\\\\1)+c", "(?:(a|b)\\\\1)*", "(a{1,2}){2}b", "(?:a{1,2}){3}", "(?:(?:ab?){1,2}){2,}c", "((?:a|b){0,2}?)*c", "(?:a+b*?){1,3}c", "(?:(a+)|(b+)|(c+))*$", "([ab]*)([bc]*)([ca]*)$", "\\\\b(?:a|b|c)+?\\\\b",
    "(?:(?:|)c|(?!(c+?)(?<!a{0,3}.{0}))(?:()[ab]?(?:.+?.){0})*?)*", "(?:(?:(.+){2}?\\\\1)(b*a{0}|(b?.{2}.?){0}(?:a+||)(?:a{1,2}\\\\1a?|.*b{0}))+.{1,2}){0,3}a{2}",
  ];
  const texts = ["", "a", "b", "abc", "aab", "aabc", "abab", "ababc", "aaabbbccc", "abcabc", "aaaaab", "zaacbbbcac", "abcd", "abbabc", "cab", "aabaabc", "acabaab", "abbcbcacaabc"];
  const out = [];
  for (const pattern of patterns) for (const flags of ["", "u", "i"]) {
    const re = new RegExp("^(?:(?:x|x)*y|x*(?:" + pattern + "))", flags + "d");
    for (const text of texts) {
      const match = re.exec("x".repeat(14) + text);
      out.push(pattern + " " + text + " " + (match && JSON.stringify([...match, match.indices])));
    }
  }
  post(out.join("\\n"));
`), minute);
