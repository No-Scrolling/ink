// Turns at the processors of this computer and its Android devices, which every checkout shares. Several runs of
// the tests at once would otherwise each fill the computer, and be slow enough to reach their time limits.
import { dlopen } from "bun:ffi";
import { closeSync, mkdirSync, openSync } from "node:fs";
import { availableParallelism, userInfo } from "node:os";
import { resolve } from "node:path";

/** How many pieces of work run at once. */
export const processors = availableParallelism();

const directory = `/tmp/ink-test-turns-${userInfo().uid}`;
// A lock goes with the process that holds it, however that ends.
const { flock } = dlopen(process.platform === "darwin" ? "libSystem.B.dylib" : "libc.so.6", { flock: { args: ["i32", "i32"], returns: "i32" } }).symbols;
const SHARED = 1, EXCLUSIVE = 2, AT_ONCE = 4;

/** Set for work whose run already has its turns. Bun only gives it to a process that is started with `env: process.env`. */
const hasTurns = () => !!process.env.INK_TEST_TURNS;

/** Locks a file unless another has it, and returns what unlocks it. */
function tryLock(name: string, kind = EXCLUSIVE): (() => void) | undefined {
  const file = openSync(`${directory}/${name}`, "w");
  if (flock(file, kind | AT_ONCE) === 0) return () => closeSync(file);
  closeSync(file);
}

let explained = false;
async function wait(attempt: () => (() => void) | undefined, busy = "other work on this computer"): Promise<() => void> {
  mkdirSync(directory, { recursive: true });
  for (const started = Date.now(); ; await Bun.sleep(20 + Math.random() * 30)) {
    const release = attempt();
    if (release) return release;
    if (!explained && Date.now() - started > 5000) {
      explained = true;
      console.error(`Waiting for ${busy}.`);
    }
  }
}

const turns = Array.from({ length: processors }, (_, index) => String(index));

/** Does work that fills one processor when there is a turn for it. */
export async function withTurn<T>(work: () => Promise<T>): Promise<T> {
  if (hasTurns()) return work();
  const release = await wait(() => {
    // Whoever waits for several turns goes first, or would never find them all free.
    const open = tryLock("all", SHARED);
    if (!open) return;
    open();
    for (const turn of turns) {
      const release = tryLock(turn);
      if (release) return release;
    }
  });
  try { return await work(); } finally { release(); }
}

/** Does work that shares out several processors itself, such as Cargo's, when it has a turn for each. It gets `least`, and up to `most` if they are free then. */
export async function withTurns<T>(least: number, work: (count: number) => Promise<T>, most = least): Promise<T> {
  if (hasTurns()) return work(least);
  // Two that each had some of the turns would wait for one another, so one at a time collects them.
  const held: (() => void)[] = [], collecting = await wait(() => tryLock("all"));
  const rest = new Set(turns);
  try {
    const take = () => {
      for (const turn of rest) {
        const release = tryLock(turn);
        if (release) { rest.delete(turn); return release; }
      }
    };
    while (held.length < Math.min(least, processors)) held.push(await wait(take));
    for (let more; held.length < most && (more = take());) held.push(more);
    collecting();
    // Older checkouts know no other value.
    process.env.INK_TEST_TURNS = "all";
    return await work(held.length);
  } finally {
    delete process.env.INK_TEST_TURNS;
    for (const release of held) release();
  }
}

/** Lets the Cargo builds of a run take what another checkout has compiled. */
export const shareBuilds = () => { process.env.PATH = `${resolve(import.meta.dir, "../scripts/cache")}:${process.env.PATH}`; };

/** What tells Cargo, its tests and Gradle how many turns they have. */
export const limitedTo = (count: number) => ({
  CARGO_BUILD_JOBS: String(count),
  RUST_TEST_THREADS: String(count),
  GRADLE_OPTS: `${process.env.GRADLE_OPTS ?? ""} -Dorg.gradle.workers.max=${count}`.trim(),
});

/** Waits until no other run uses an Android device, and returns what gives it back. */
export const lockDevice = (serial: string) => wait(() => tryLock(`device-${serial.replace(/[^\w.-]/g, "_")}`), `another run on ${serial}`);
