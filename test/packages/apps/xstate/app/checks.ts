import { assign, createActor, createMachine, fromPromise, sendTo, setup, waitFor, type ActorRefFrom } from "xstate";

const light = setup({
  types: { context: {} as { changes: number } },
  actions: { count: assign({ changes: ({ context }) => context.changes + 1 }) },
}).createMachine({
  initial: "red",
  context: { changes: 0 },
  states: {
    red: { on: { NEXT: { target: "green", actions: "count" } } },
    green: { initial: "walking", states: { walking: { after: { 5: "flashing" } }, flashing: {} }, on: { NEXT: { target: "yellow", actions: "count" } } },
    yellow: { on: { NEXT: { target: "red", actions: "count", guard: ({ context }) => context.changes < 4 } } },
  },
});

export const checks = {
  transitions: async () => {
    const actor = createActor(light);
    const seen: unknown[] = [];
    actor.subscribe(snapshot => seen.push(snapshot.value));
    actor.start();
    actor.send({ type: "NEXT" });
    await waitFor(actor, snapshot => snapshot.matches({ green: "flashing" }));
    actor.send({ type: "NEXT" });
    actor.send({ type: "NEXT" });
    actor.send({ type: "NEXT" });
    actor.send({ type: "NEXT" });
    // The guard holds the machine at yellow.
    actor.send({ type: "NEXT" });
    actor.stop();
    return [seen.map(value => JSON.stringify(value)), actor.getSnapshot().context.changes];
  },
  invoke: async () => {
    const machine = setup({ actors: { load: fromPromise(async ({ input }: { input: number }) => { if (input > 1) throw new Error("too big"); return input * 10; }) } }).createMachine({
      context: ({ input }) => ({ input: input as number, result: "" }),
      initial: "loading",
      states: {
        loading: {
          invoke: {
            src: "load",
            input: ({ context }) => context.input,
            onDone: { target: "done", actions: assign({ result: ({ event }) => String(event.output) }) },
            onError: { target: "failed", actions: assign({ result: ({ event }) => (event.error as Error).message }) },
          },
        },
        done: { type: "final" },
        failed: { type: "final" },
      },
    });
    const run = async (input: number) => {
      const actor = createActor(machine, { input }).start();
      const snapshot = await waitFor(actor, s => s.status === "done");
      return [snapshot.value, snapshot.context.result];
    };
    return [await run(1), await run(2)];
  },
  children: () => {
    const child = createMachine({ context: { heard: 0 }, on: { PING: { actions: assign({ heard: ({ context }) => context.heard + 1 }) } } });
    const parent = setup({ types: { context: {} as { child: ActorRefFrom<typeof child> } } }).createMachine({
      context: ({ spawn }) => ({ child: spawn(child) }),
      on: { FORWARD: { actions: sendTo(({ context }) => context.child, { type: "PING" }) } },
    });
    const actor = createActor(parent).start();
    actor.send({ type: "FORWARD" });
    actor.send({ type: "FORWARD" });
    const heard = actor.getSnapshot().context.child.getSnapshot().context.heard;
    actor.stop();
    return [heard, actor.getSnapshot().status];
  },
};
