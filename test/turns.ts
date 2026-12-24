// Turns at the processors of this computer, which every checkout shares. Several runs of the tests at once
// would otherwise each fill the computer, and be slow enough to reach their time limits.
import { dlopen } from "bun:ffi";
import { closeSync, mkdirSync, openSync } from "node:fs";
import { availableParallelism, userInfo } from "node:os";

/** How many pieces of work run at once. */
export const processors = availableParallelism();

const directory = `/tmp/ink-test-turns-${userInfo().uid}`;
// A lock goes with the process that holds it, however that ends.
const { flock } = dlopen(process.platform === "darwin" ? "libSystem.B.dylib" : "libc.so.6", { flock: { args: ["i32", "i32"], returns: "i32" } }).symbols;
const SHARED = 1, EXCLUSIVE = 2, AT_ONCE = 4;

/** Set while a run has every turn. Bun only gives it to a process that is started with `env: process.env`. */
const holdsAll = () => process.env.INK_TEST_TURNS === "all";

/** Locks a file unless another has it, and returns what unlocks it. */
function tryLock(name: string, kind = EXCLUSIVE): (() => void) | undefined {
  const file = openSync(`${directory}/${name}`, "w");
  if (flock(file, kind | AT_ONCE) === 0) return () => closeSync(file);
  closeSync(file);
}

let explained = false;
async function wait(attempt: () => (() => void) | undefined): Promise<() => void> {
  mkdirSync(directory, { recursive: true });
  for (const started = Date.now(); ; await Bun.sleep(20 + Math.random() * 30)) {
    const release = attempt();
    if (release) return release;
    if (!explained && Date.now() - started > 5000) {
      explained = true;
      console.log("Waiting for other tests on this computer.");
    }
  }
}

const turns = Array.from({ length: processors }, (_, index) => String(index));

/** Does work that fills one processor when there is a turn for it. */
export async function withTurn<T>(work: () => Promise<T>): Promise<T> {
  if (holdsAll()) return work();
  const release = await wait(() => {
    // Whoever waits for every turn goes first, or would never find them all free.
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

/** Does work that shares out the processors itself, such as Cargo's, when nothing else has a turn. */
export async function withAllTurns<T>(work: () => Promise<T>): Promise<T> {
  if (holdsAll()) return work();
  // Two that each had some of the turns would wait for one another.
  const held = [await wait(() => tryLock("all"))];
  try {
    for (const turn of turns) held.push(await wait(() => tryLock(turn)));
    process.env.INK_TEST_TURNS = "all";
    return await work();
  } finally {
    delete process.env.INK_TEST_TURNS;
    for (const release of held) release();
  }
}
