import "@ink/network";
import "./connection";
import { defineTask } from "@ink/background";
import { readFixture } from "./errors";
import { origin, records } from "./records";

const build = import.meta.env.INK_PUBLIC_BUILD ?? "current";
const none = (input: unknown) => {
  if (input !== null) throw new Error("Expected no input");
  return null;
};

export const echo = defineTask({
  id: "contract.echo",
  decode: (input: unknown) => {
    if (typeof input !== "string") throw new Error("Expected a name");
    return input;
  },
  async run({ input }) {
    const reply = await (await fetch(`${origin}/healthy`)).text();
    await records("echo").add({ input, reply });
    return { status: "success" };
  },
});

export const retry = defineTask({
  id: "contract.retry",
  decode: none,
  async run() {
    const attempts = await records("retry").add("attempt");
    return attempts < 2 ? { status: "retry", delayMs: 1_000 } : { status: "success" };
  },
});

export const fail = defineTask({
  id: "contract.fail",
  decode: none,
  run: () => ({ status: "failed", reason: "fixture-failure" }),
});

export const broken = defineTask({
  id: "contract.broken",
  decode: none,
  run() {
    readFixture("worker");
    return { status: "success" };
  },
});

export const wait = defineTask({
  id: "contract.wait",
  decode: none,
  async run({ signal }) {
    await records("wait").add("started");
    await new Promise(resolve => signal.addEventListener("abort", resolve));
    return { status: "failed", reason: "aborted" };
  },
});

export const spin = defineTask({
  id: "contract.spin",
  decode: none,
  async run() {
    await records("spin").add("started");
    for (;;) {}
  },
});

// Outlives the process which scheduled it.
export const later = defineTask({
  id: "contract.later",
  decode: none,
  async run() {
    const attempts = await records("later").add(build);
    return attempts < 2 ? { status: "retry", delayMs: 20_000 } : { status: "success" };
  },
});

// Queued by one build and finished by the next.
export const upgraded = defineTask({
  id: "contract.upgraded",
  decode: none,
  async run() {
    await records("upgraded").add(build);
    return build === "current" ? { status: "success" } : { status: "retry", delayMs: 3_600_000 };
  },
});
