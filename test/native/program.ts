// Compiles a bundle to a shared library that the runtime can load.
// Usage: bun test/native/program.ts <bundle.js> <library> [worker=<bundle.js>]
import { dirname, resolve } from "node:path";
import { mkdir } from "node:fs/promises";
import { compileC } from "./machine-code";

export const libraryExtension = process.platform === "darwin" ? "dylib" : "so";

// A program keeps its instance and heap in these registers on arm64. Numbers that no integer can hold convert as
// the processor does it, which C otherwise leaves undefined.
export const programFlags = ["-fno-strict-float-cast-overflow", ...process.arch === "arm64" ? ["-ffixed-x27", "-ffixed-x28"] : []];

// With INK_CHECK=1 every suite builds programs that stop at an error which they could otherwise get away with: a
// sanitizer watches memory and arithmetic, the collector runs every INK_COLLECT allocations and spoils what it
// finds dead, and each value must be of a kind that the compiler found for it.
const checking = !!process.env.INK_CHECK;
if (checking) programFlags.push("-g", "-fsanitize=address,undefined", "-fno-sanitize=float-cast-overflow,bounds", "-fno-sanitize-recover=undefined", `-DCOLLECT_EVERY=${process.env.INK_COLLECT || 101}`);

/** How long a test may take that runs in a few seconds without checks. */
export const minute = checking ? 1_200_000 : 60_000;

const clang = (...argv: string[]) => Bun.spawnSync(["clang", ...argv]).stdout.toString().trim();
/** What a process that loads such programs needs in its environment. */
export const checkedEnvironment = (): Record<string, string | undefined> => !checking ? process.env : {
  ...process.env,
  ASAN_OPTIONS: "detect_stack_use_after_return=0:abort_on_error=1",
  ...process.platform === "darwin" ? { DYLD_INSERT_LIBRARIES: clang("-print-file-name=libclang_rt.asan_osx_dynamic.dylib") } : {},
};
/** The line of a failed process's errors that says what went wrong. */
export const firstError = (stderr: string) => {
  const lines = stderr.trim().split("\n");
  const at = lines.findIndex(line => /ERROR: AddressSanitizer|runtime error:|^js_expect/.test(line));
  return at < 0 ? lines[0] : [lines[at], ...lines.slice(at + 1).filter(line => /^\s+#\d/.test(line)).slice(0, 6)].join(" ").replace(/\s+/g, " ");
};

// The flags Android releases use, so that tests run what ships. See crates/ink-cli/src/app-build.rs.
const releaseFlags = ["-Os", "-mllvm", "-inline-threshold=10", "-mno-outline", "-fvisibility=hidden", "-fno-asynchronous-unwind-tables", "-fno-ident"];

export const programCompiler = resolve(import.meta.dir, "../../crates/ink-runtime/native/compile.ts");

export async function compileProgram(bundle: string, library: string, options: string[] = []) {
  const root = resolve(import.meta.dir, "../..");
  const source = library.replace(/\.[^.]*$/, ".c");
  await mkdir(dirname(library), { recursive: true });
  const code = await Bun.spawn([process.execPath, programCompiler, bundle, source, "app", ...options], { cwd: root, stdout: "inherit", stderr: "inherit" }).exited;
  if (code) throw new Error(`Could not compile ${bundle}: the compiler exited with ${code}`);
  const flags = [...programFlags, ...releaseFlags, "-w", "-fPIC", "-fno-unwind-tables", "-ffp-contract=off", "-shared"];
  const errors = await compileC([source], library, flags);
  if (errors) throw new Error(`Could not compile ${bundle}: ${errors}`);
}

if (import.meta.main) {
  const [bundle, library, ...options] = Bun.argv.slice(2);
  await compileProgram(resolve(bundle), resolve(library), options);
}
