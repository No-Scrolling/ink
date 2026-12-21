// Compiles a bundle to a shared library that the runtime can load.
// Usage: bun test/native/program.ts <bundle.js> <library> [--interruptible]
import { dirname, resolve } from "node:path";
import { mkdir } from "node:fs/promises";

export const libraryExtension = process.platform === "darwin" ? "dylib" : "so";

export async function compileProgram(bundle: string, library: string, ...options: string[]) {
  const root = resolve(import.meta.dir, "../..");
  const source = library.replace(/\.[^.]*$/, ".c");
  await mkdir(dirname(library), { recursive: true });
  for (const command of [
    [process.execPath, resolve(root, "crates/ink-runtime/program/compile.js"), bundle, source, "app", ...options],
    ["/usr/bin/cc", "-O1", "-w", "-fPIC", "-fno-unwind-tables", "-ffp-contract=off", "-shared", source, "-o", library, "-lm"],
  ]) {
    const code = await Bun.spawn(command, { cwd: root, stdout: "inherit", stderr: "inherit" }).exited;
    if (code) throw new Error(`Could not compile ${bundle}: ${command[0]} exited with ${code}`);
  }
}

if (import.meta.main) {
  const [bundle, library, ...options] = Bun.argv.slice(2);
  await compileProgram(resolve(bundle), resolve(library), ...options);
}
