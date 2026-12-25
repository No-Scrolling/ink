// Compiles C, or takes what an earlier run of the tests made from the same C with the same flags and compiler.
// Most programs of the suites stay the same from one run to the next, and optimising them again takes minutes.
import { copyFile, mkdir, readdir, rename, rm, stat, utimes } from "node:fs/promises";
import { userInfo } from "node:os";
import { dirname, join } from "node:path";

// Every checkout shares it, and macOS empties it.
const kept = `/tmp/ink-machine-code-${userInfo().uid}`, most = 400;
let version: string | undefined;

/** Writes `output` from C files, which can include `header`. Returns the compiler's errors. */
export async function compileC(sources: string[], output: string, flags: string[], header?: string): Promise<string> {
  const compile = async () => {
    const child = Bun.spawn(["/usr/bin/cc", ...flags, ...header ? [`-I${dirname(header)}`] : [], ...sources, "-o", output, "-lm"], { stdout: "ignore", stderr: "pipe" });
    const errors = await new Response(child.stderr).text();
    return await child.exited ? errors || `cc ended with ${child.signalCode ?? child.exitCode}` : errors;
  };
  // Symbols for a debugger name the source by its path.
  if (flags.includes("-g")) return compile();
  version ??= Bun.spawnSync(["/usr/bin/cc", "--version"]).stdout.toString();
  const hash = new Bun.CryptoHasher("sha256").update(JSON.stringify([version, flags]));
  for (const file of [...sources, ...header ? [header] : []]) hash.update("\0").update(await Bun.file(file).bytes());
  const file = join(kept, hash.digest("hex"));
  try {
    await copyFile(file, output);
    const now = new Date();
    await utimes(file, now, now);
    return "";
  } catch (error) {
    if ((error as NodeJS.ErrnoException).code !== "ENOENT") throw error;
  }
  const errors = await compile();
  if (!errors) await keep(output, file);
  return errors;
}

async function keep(output: string, file: string) {
  await mkdir(kept, { recursive: true });
  // Another run may be reading or writing the same one.
  const part = `${file}.${process.pid}`;
  await copyFile(output, part);
  await rename(part, file);
  const files = await readdir(kept);
  if (files.length <= most) return;
  const used = await Promise.all(files.map(async name => ({ name, at: await stat(join(kept, name)).then(({ mtimeMs }) => mtimeMs, () => 0) })));
  for (const { name } of used.sort((a, b) => a.at - b.at).slice(0, files.length - most * 3 / 4)) await rm(join(kept, name), { force: true });
}
