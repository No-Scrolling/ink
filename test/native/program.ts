// Compiles a bundle to a shared library that the runtime can load.
// Usage: bun test/native/program.ts <bundle.js> <library> [--release] [worker=<bundle.js>]
import { dirname, resolve } from "node:path";
import { mkdir } from "node:fs/promises";

export const libraryExtension = process.platform === "darwin" ? "dylib" : "so";

// A program keeps its instance and heap in these registers on arm64. Numbers that no integer can hold convert as
// the processor does it, which C otherwise leaves undefined.
export const programFlags = ["-fno-strict-float-cast-overflow", ...process.arch === "arm64" ? ["-ffixed-x27", "-ffixed-x28"] : []];

// The flags Android releases use, for measurements. See crates/ink-cli/src/app-build.rs.
const releaseFlags = ["-Os", "-mllvm", "-inline-threshold=10", "-mno-outline", "-fvisibility=hidden", "-fno-asynchronous-unwind-tables", "-fno-ident"];

// INK_COMPILER=porffor selects the previous compiler, in `crates/ink-runtime/program`.
export const nativeCompiler = process.env.INK_COMPILER !== "porffor";
export const programCompiler = resolve(import.meta.dir, "../..", `crates/ink-runtime/${nativeCompiler ? "native/compile.ts" : "program/compile.js"}`);

export async function compileProgram(bundle: string, library: string, options: string[] = []) {
  const root = resolve(import.meta.dir, "../..");
  const source = library.replace(/\.[^.]*$/, ".c");
  await mkdir(dirname(library), { recursive: true });
  for (const command of [
    [process.execPath, programCompiler, bundle, source, "app", ...options.filter(option => option !== "--release")],
    ["/usr/bin/cc", ...programFlags, ...options.includes("--release") ? releaseFlags : ["-O1"], "-w", "-fPIC", "-fno-unwind-tables", "-ffp-contract=off", "-shared", source, "-o", library, "-lm"],
  ]) {
    const code = await Bun.spawn(command, { cwd: root, stdout: "inherit", stderr: "inherit" }).exited;
    if (code) throw new Error(`Could not compile ${bundle}: ${command[0]} exited with ${code}`);
  }
}

if (import.meta.main) {
  const [bundle, library, ...options] = Bun.argv.slice(2);
  await compileProgram(resolve(bundle), resolve(library), options);
}
