// The native compiler has two compilers for regular expressions: in TypeScript for literals, and in C
// for patterns made while the app runs. A pattern must not change its meaning between them.
import { expect, test } from "bun:test";
import { existsSync, readdirSync, readFileSync } from "node:fs";
import { mkdtemp, rm, writeFile } from "node:fs/promises";
import { tmpdir } from "node:os";
import { resolve } from "node:path";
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
