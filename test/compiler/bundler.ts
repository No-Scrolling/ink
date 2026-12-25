// Runs `bundle-javascript.js` for many bundles in a few processes. Starting Bun and loading the TypeScript and Oxc
// compilers again takes most of a small bundle's time.
import { resolve } from "node:path";
import type { Subprocess } from "bun";

const script = resolve(import.meta.dir, "../../crates/ink-compiler/src/bundle-javascript.js");

if (import.meta.main) {
  let count = 0;
  for await (const line of console) {
    Bun.argv.splice(2, Infinity, ...JSON.parse(line));
    // Another query is another instance of the script. The modules it imports are shared.
    await import(`${script}?${count++}`);
    console.log("done");
  }
}

type Worker = { child: Subprocess<"pipe", "pipe", "pipe">; answers: AsyncIterator<unknown>; errors: Promise<string> };
const idle: Worker[] = [];

function start(): Worker {
  const child = Bun.spawn([process.execPath, "--no-env-file", import.meta.path], {
    env: { ...process.env, INK_SPLIT_WEB: "0" }, stdin: "pipe", stdout: "pipe", stderr: "pipe",
  });
  // It ends with this process, which closes its input.
  child.unref();
  return { child, answers: child.stdout.values(), errors: new Response(child.stderr).text() };
}

/** Bundles as `bundle-javascript.js` does with the same arguments, whose third is the file to write. Returns the bundle. */
export async function bundle(...args: string[]): Promise<string> {
  const worker = idle.pop() ?? start();
  worker.child.stdin.write(`${JSON.stringify(args)}\n`);
  worker.child.stdin.flush();
  // A bundle that fails ends the process.
  if ((await worker.answers.next()).done) throw new Error(await worker.errors);
  idle.push(worker);
  return Bun.file(args[2]).text();
}
