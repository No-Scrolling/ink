import { mkdir, mkdtemp, rm, symlink, writeFile } from "node:fs/promises";
import { tmpdir } from "node:os";
import { dirname, resolve } from "node:path";
import ts from "typescript";
import { compileNativeLists } from "../../crates/ink-compiler/src/native-lists.js";

export async function loadCompiled(source: string) {
  const directory = await mkdtemp(resolve(tmpdir(), "ink-compiled-row-"));
  try {
    const path = resolve(directory, "row.tsx");
    const compiled = compileNativeLists(ts, path, source);
    let javascript = ts.transpileModule(compiled, {
      compilerOptions: { module: ts.ModuleKind.ESNext, target: ts.ScriptTarget.ESNext, jsx: ts.JsxEmit.ReactJSX },
    }).outputText;
    // Bun's isolated workspace install does not hoist these dependencies to the
    // repository root. Resolve the genuine modules from their owning package.
    for (const [specifier, target] of Object.entries({
      "ink": resolve(import.meta.dir, "../../packages/ink/src/index.ts"),
      "ink/internal/list": resolve(import.meta.dir, "../../packages/ink/src/native-list.ts"),
      "react/jsx-runtime": Bun.resolveSync("react/jsx-runtime", resolve(import.meta.dir, "../../packages/ink")),
    })) javascript = javascript.replaceAll(JSON.stringify(specifier), JSON.stringify(target));
    const output = resolve(directory, "row.js");
    await writeFile(output, javascript);
    return { module: await import(output), compiled };
  } finally { await rm(directory, { recursive: true, force: true }); }
}

const repository = resolve(import.meta.dir, "../..");

export function buildCompiler() {
  const { success, stderr } = Bun.spawnSync(["cargo", "build", "--profile", "ink-dev", "-p", "ink-compiler"], { cwd: repository, stderr: "pipe" });
  if (!success) throw new Error(stderr.toString());
}

/** An app of some files, with packages of one file each. */
export async function withApp(files: Record<string, string | Uint8Array>, run: (root: string) => Promise<void>) {
  await mkdir(resolve(repository, ".test-output"), { recursive: true });
  const root = await mkdtemp(resolve(repository, ".test-output/app-"));
  try {
    await mkdir(resolve(root, "node_modules/@types"), { recursive: true });
    for (const [name, target] of [
      ["ink", resolve(repository, "packages/ink")],
      ["react", dirname(Bun.resolveSync("react/package.json", resolve(repository, "packages/ink")))],
      ["@types/react", dirname(Bun.resolveSync("@types/react/package.json", repository))],
    ]) await symlink(target, resolve(root, "node_modules", name));
    await Bun.write(resolve(root, "ink.toml"), 'name = "Problems"\npackage = "dev.ink.problems"\n');
    await Bun.write(resolve(root, "package.json"), '{"dependencies":{"ink":"file:../../packages/ink"}}');
    await Bun.write(resolve(root, "tsconfig.json"), JSON.stringify({
      compilerOptions: { jsx: "react-jsx", module: "ESNext", moduleResolution: "bundler", noEmit: true, skipLibCheck: true, target: "ES2022", types: ["react"] }, include: ["app"],
    }));
    for (const [path, text] of Object.entries(files)) await Bun.write(resolve(root, path), text);
    await run(root);
  } finally { await rm(root, { recursive: true, force: true }); }
}

export async function build(root: string, command = "native", env: Record<string, string> = {}) {
  const child = Bun.spawn([resolve(repository, "target/ink-dev/ink-compiler"), command, resolve(root, "ink.toml")], { cwd: repository, env: { ...process.env, ...env }, stdout: "pipe", stderr: "pipe" });
  const [code, problems] = await Promise.all([child.exited, new Response(child.stderr).text()]);
  return { code, problems: problems.replace(/^error: /, "").trim().split("\n") };
}
