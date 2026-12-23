// Builds an app's release APK and says where its bytes come from.
// Usage: bun scripts/app-size.ts <app directory> [--json <file>]
import { deflateRawSync } from "node:zlib";
import { mkdtemp, readdir, rm } from "node:fs/promises";
import { tmpdir } from "node:os";
import { join, resolve } from "node:path";
import { parseArgs } from "node:util";

const { values, positionals } = parseArgs({ allowPositionals: true, options: { json: { type: "string" } } });
if (positionals.length !== 1) throw new Error("Usage: bun scripts/app-size.ts <app directory> [--json <file>]");
const root = resolve(import.meta.dir, "..");
const app = resolve(positionals[0]!);
const temporary = await mkdtemp(join(tmpdir(), "ink-size-"));
const map = join(temporary, "link.map");

type Size = { stored: number; compressed: number };
const deflated = (bytes: Uint8Array) => deflateRawSync(bytes, { level: 9 }).length;
const add = (sizes: Map<string, Uint8Array[]>, name: string, bytes: Uint8Array) => {
  const parts = sizes.get(name);
  if (parts) parts.push(bytes);
  else sizes.set(name, [bytes]);
};
const measure = (parts: Uint8Array[]): Size => {
  const bytes = Buffer.concat(parts);
  return { stored: bytes.length, compressed: deflated(bytes) };
};

// The owner of a linked section: a Rust crate, or a part of one compiled program.
function owner(file: string, section: string): string {
  if (section.startsWith(".eh_frame")) return "unwind tables";
  const symbol = section.replace(/^\.(?:text|rodata|data\.rel\.ro|data|bss|tdata|tbss)\.?/, "").replace(/^(?:unlikely|hot|cnst\d+|str[\d.]+)\.?/, "");
  const program = file.match(/(?:^|[-(/])(app|worker|overlay|programs?)(?:-[\da-f]+)?\.o/)?.[1];
  if (program) {
    const part = /^(fn|known|run|info)_/.test(symbol) ? "compiled code"
      : symbol === "porf_thk" ? "porf_thk"
      : symbol.startsWith("p_builtins") ? "builtins"
      : symbol.startsWith("p_main") ? "bundle"
      : /^p_\w*?_/.test(symbol) ? "Ink globals"
      : symbol ? "C runtime and data" : "literals";
    return `${program}: ${part}`;
  }
  const crates = [...symbol.matchAll(/Cs[0-9A-Za-z]+_(\d+)(_?[a-z][a-z_0-9]*)/g)].map(([, length, name]) => name!.slice(0, Number(length)).replace(/^_/, ""));
  if (!crates.length) {
    const legacy = symbol.match(/^_ZN(\d+)(.*)/);
    const name = legacy?.[2]!.slice(0, Number(legacy[1]));
    const inner = name?.match(/([a-z_][a-z_0-9]*)\.\./)?.[1];
    if (name) crates.push(inner ?? name);
  }
  const crate = crates.find(name => name.startsWith("ink_")) ?? crates[0];
  if (crate) return `rust: ${crate}`;
  if (symbol.startsWith("Java_")) return "rust: ink_android";
  // Rust does not name its literals, and the linker merges equal ones from every file.
  if (symbol.startsWith(".Lanon")) return section.startsWith(".data") ? "rust: tables of pointers" : "rust: literals";
  if (file === "<internal>") return section.startsWith(".rodata") ? "merged literals" : "linker tables";
  return `linked: ${file.split("/").at(-1)!.replace(/^.*\((.*)\)$/, "$1").slice(0, 30)}`;
}

function attribute(library: Uint8Array, linkMap: string) {
  const view = new DataView(library.buffer, library.byteOffset, library.byteLength);
  const headers = Number(view.getBigUint64(0x28, true)), entry = view.getUint16(0x3a, true), count = view.getUint16(0x3c, true), names = view.getUint16(0x3e, true);
  const header = (index: number) => {
    const at = headers + index * entry;
    return { name: view.getUint32(at, true), type: view.getUint32(at + 4, true), address: Number(view.getBigUint64(at + 16, true)), offset: Number(view.getBigUint64(at + 24, true)), size: Number(view.getBigUint64(at + 32, true)) };
  };
  const strings = header(names).offset;
  const sections = Array.from({ length: count }, (_, index) => header(index)).map(section => {
    const start = strings + section.name;
    return { ...section, name: Buffer.from(library.subarray(start, library.indexOf(0, start))).toString() };
  });
  const loaded = sections.filter(section => section.type === 1 && section.address);
  const parts = new Map<string, Uint8Array[]>();
  let seen = 0;
  for (const line of linkMap.split("\n")) {
    const match = line.match(/^\s*([\da-f]+)\s+[\da-f]+\s+([\da-f]+)\s+\d+ {9}(\S.*):\((.*)\)$/);
    if (!match || match[4]!.startsWith(".debug")) continue;
    const address = parseInt(match[1]!, 16), size = parseInt(match[2]!, 16);
    const section = size ? loaded.find(section => section.address <= address && address < section.address + section.size) : undefined;
    if (!section) continue;
    const at = address - section.address + section.offset;
    add(parts, owner(match[3]!, match[4]!), library.subarray(at, at + size));
    seen += size;
  }
  if (!seen) throw new Error("The link map does not describe the library.");
  // What the linker makes itself, such as relocations and symbol tables.
  for (const section of sections) {
    if (section.type !== 8 && section.size && !loaded.includes(section)) add(parts, "linker tables", library.subarray(section.offset, section.offset + section.size));
  }
  return parts;
}

function table(title: string, sizes: [string, Size][]) {
  console.log(`\n${title.padEnd(44)}${"stored".padStart(10)}${"compressed".padStart(12)}`);
  for (const [name, { stored, compressed }] of sizes.sort((a, b) => b[1].compressed - a[1].compressed)) {
    console.log(`${name.slice(0, 43).padEnd(44)}${stored.toLocaleString("en-GB").padStart(10)}${compressed.toLocaleString("en-GB").padStart(12)}`);
  }
}

try {
  const build = Bun.spawnSync([resolve(root, "scripts/ink"), "-C", app, "build"], { env: { ...process.env, INK_LINK_MAP: map }, stdout: "inherit", stderr: "inherit" });
  if (build.exitCode) process.exit(build.exitCode);
  const dist = join(app, "dist");
  const apks = (await readdir(dist)).filter(name => name.endsWith(".apk") && !name.endsWith("-debug.apk"));
  const newest = apks.map(name => ({ name, modified: Bun.file(join(dist, name)).lastModified })).sort((a, b) => b.modified - a.modified)[0]!;
  const apk = join(dist, newest.name), contents = join(temporary, "apk");
  const listing = Bun.spawnSync(["unzip", "-Z1", apk]);
  if (listing.exitCode) throw new Error(`Could not read ${apk}`);
  // Shortened resource names can differ only in case, which the macOS file system cannot hold.
  const taken = new Set<string>();
  for (const name of listing.stdout.toString().split("\n").filter(name => name && !name.endsWith("/"))) {
    let file = name;
    while (taken.has(file.toLowerCase())) file += "~";
    taken.add(file.toLowerCase());
    await Bun.write(join(contents, file), Bun.spawnSync(["unzip", "-p", apk, name]).stdout);
  }
  // The download: every file compressed as far as zip can.
  const archive = join(temporary, "download.zip");
  if (Bun.spawnSync(["zip", "-9", "-q", "-r", archive, "."], { cwd: contents }).exitCode) throw new Error("Could not compress the APK");
  const total: Size = { stored: Bun.file(apk).size, compressed: Bun.file(archive).size };

  const entries = new Map<string, Uint8Array[]>();
  let library: Uint8Array | undefined;
  for await (const name of new Bun.Glob("**/*").scan({ cwd: contents, dot: true })) {
    const bytes = await Bun.file(join(contents, name)).bytes();
    if (name.endsWith("/libink_android.so")) library = bytes;
    add(entries, name.endsWith(".so") || name.endsWith(".dex") ? name.split("/").at(-1)! : name.split("/")[0]!, bytes);
  }
  if (!library) throw new Error(`${apk} has no libink_android.so`);
  const files = [...entries].map(([name, parts]) => [name, measure(parts)] as [string, Size]);
  const parts = [...attribute(library, await Bun.file(map).text())].map(([name, parts]) => [name, measure(parts)] as [string, Size]);
  console.log(`\n${newest.name}: ${total.stored.toLocaleString("en-GB")} bytes, ${total.compressed.toLocaleString("en-GB")} compressed`);
  table("Files in the APK", files);
  // Parts compress on their own here, so together they come to slightly more than the library.
  table("Parts of libink_android.so", parts.filter(([, size]) => size.stored >= 1024));
  if (values.json) await Bun.write(resolve(values.json), JSON.stringify({ apk: newest.name, total, files: Object.fromEntries(files), library: Object.fromEntries(parts) }, null, 2) + "\n");
} finally {
  await rm(temporary, { recursive: true, force: true });
}
