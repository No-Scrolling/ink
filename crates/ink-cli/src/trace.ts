// Turns the numbers in a release's log into functions, files and lines, with the symbols that `ink build` kept.
// Usage: bun trace.ts <llvm-symbolizer> [--all] <libink_android.so ...> < log
import { Symbols, ownName, type Name } from "./symbols.ts";

const [symbolizer, ...rest] = process.argv.slice(2);
const all = rest[0] === "--all", builds = new Map<string, Symbols>();
for (const path of all ? rest.slice(1) : rest) { const symbols = new Symbols(path, symbolizer); builds.set(symbols.buildId, symbols); }

const missing = new Set<string>();
/** The symbols of a build, which the log names. */
const symbolsOf = (buildId: string) => { const found = builds.get(buildId.toLowerCase()); if (!found) missing.add(buildId.toLowerCase()); return found; };

const place = ({ file, line }: Name) => file ? ` (${file}${line ? `:${line}` : ""})` : "";
const alike = ({ others }: Name) => others.length ? `, or ${others.map(ownName).join(" or ")}, whose code is the same` : "";
const describe = (name: Name) => `${ownName(name.name) ?? name.name}${place(name)}${alike(name)}`;

let read = 0;
function stack(line: string, before: string, buildId: string, text: string): string {
  const symbols = symbolsOf(buildId);
  if (!symbols) return line;
  const places = text.trim().split(" ").map(each => { const value = parseInt(each, 16); return { address: Math.floor(value / 4096) * 4, depth: value % 4096 }; });
  if (!places.every(place => symbols.followsCall(place))) return line;
  const lines = symbols.calls(places).flatMap(address => symbols.names(address))
    // What runs a part of the app's modules has the line of the part, which is there itself.
    .filter(({ name }, index, names) => (all || ownName(name) !== undefined) && !(name === "run_program" && names[index - 1]?.name.startsWith("run_part_")));
  read++;
  return lines.length ? lines.map(name => `${before}at ${describe(name)}`).join("\n") : line;
}
/** Android cannot follow the calls of a release, but the first function's registers mostly still say what called it. */
function crash(line: string, before: string, address: string, buildId: string, at: number): string {
  const symbols = symbolsOf(buildId), pc = parseInt(address, 16), names = symbols?.names(pc);
  if (!symbols || !names?.length) return line;
  read++;
  const lines = names.map(name => `${before}${describe(name)}`), registers = [...log.slice(0, at).matchAll(/\blr +([\da-f]{16}) .*\bpc +([\da-f]{16})\b/g)].at(-1);
  if (registers && /#0+ pc/.test(before)) {
    const returns = { address: pc + Number(BigInt(`0x${registers[1]}`) - BigInt(`0x${registers[2]}`)), depth: 0 };
    if (symbols.followsCall(returns)) for (const name of symbols.names(returns.address - 4)) if (name.name !== names.at(-1)!.name) lines.push(`${before.replace(/pc .*/, "called by ")}${describe(name)}`);
  }
  return lines.join("\n");
}

const log = (await Bun.stdin.text()).replace(/^(.*?)at ink ([\dA-F]{16})((?: [\dA-F]{8})+).*$/gm, stack);
process.stdout.write(log.replace(/^(.*#\d+ pc ([\da-f]+)\s+)\S*libink_android\.so.*\(BuildId: ([\da-f]+)\).*$/gm, (line, before, address, buildId, at) => crash(line, before, address, buildId, at)));
for (const buildId of missing) console.error(`warning: no symbols of build ${buildId}, so its lines are as they were. Symbols only fit the APK that they were built with.`);
if (missing.size) process.exitCode = 3;
else if (!read) { console.error("warning: the log has no errors of an Ink release"); process.exitCode = 3; }
