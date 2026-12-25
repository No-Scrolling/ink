// Runs a heavy command when it has turns at the processors, which tests and every checkout share.
// It runs at the root of the repository, because `bun run` moves there.
// Usage: bun run turn [--jobs N] [--minutes N] COMMAND [ARGUMENT ...]
import { limitedTo, processors, shareBuilds, withTurns } from "./turns";

const argv = process.argv.slice(2), options = { jobs: 4, minutes: 15 };
while (argv[0]?.startsWith("--")) {
  const name = argv.shift()!.slice(2), value = Number(argv.shift());
  if (!(name in options) || !Number.isInteger(value) || value < 1) throw new Error("Usage: bun run turn [--jobs N] [--minutes N] COMMAND [ARGUMENT ...]");
  options[name as keyof typeof options] = value;
}
if (!argv.length) throw new Error("Name a command to run.");
shareBuilds();
const jobs = Math.min(options.jobs, processors);

process.exitCode = await withTurns(jobs, async () => {
  const child = Bun.spawn(argv, {
    env: { ...process.env, ...limitedTo(jobs) },
    stdin: "inherit", stdout: "inherit", stderr: "inherit",
    // A group of its own, so that what the command started ends with it.
    detached: true,
  });
  const end = (signal: NodeJS.Signals) => { try { process.kill(-child.pid, signal); } catch {} };
  for (const signal of ["SIGINT", "SIGTERM", "SIGHUP"] as const) process.on(signal, () => end(signal));
  const limit = setTimeout(() => {
    console.error(`Stopped after ${options.minutes} minutes. Allow more with --minutes.`);
    end("SIGKILL");
  }, options.minutes * 60_000);
  const code = await child.exited;
  clearTimeout(limit);
  return code;
});
