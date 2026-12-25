import { expect, test } from "bun:test";
import { resolve } from "node:path";

test("every function of the runtime gives only what the compiler expects of it", () => {
  // What a release expects no value of, it leaves out. Bun says here what the language gives.
  const { exitCode, stdout, stderr } = Bun.spawnSync([process.execPath, resolve(import.meta.dir, "flow-rules.ts")]);
  expect(stderr.toString()).toBe("");
  expect(exitCode).toBe(0);
  const { count, wrong } = JSON.parse(stdout.toString());
  expect(wrong).toEqual([]);
  expect(count).toBeGreaterThan(5000);
}, 180_000);
