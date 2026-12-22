import { Cause, Context, Data, DateTime, Duration, Effect, Exit, Layer, Option, Result } from "effect";

class Missing extends Data.TaggedError("Missing")<{ readonly id: number }> {}
class Denied extends Data.TaggedError("Denied")<{ readonly by: string }> {}

class Users extends Context.Service<Users, { readonly name: (id: number) => Effect.Effect<string, Missing> }>()("Users") {}
class Greeter extends Context.Service<Greeter, { readonly greet: (id: number) => Effect.Effect<string, Missing> }>()("Greeter") {}

const log: string[] = [];
const UsersLive = Layer.effect(Users, Effect.gen(function* () {
  log.push("users built");
  yield* Effect.addFinalizer(() => Effect.sync(() => log.push("users released")));
  return {
    name: (id: number) => (id === 1 ? Effect.succeed("Ada") : Effect.fail(new Missing({ id }))),
  };
}));
const GreeterLive = Layer.effect(Greeter, Effect.gen(function* () {
  const users = yield* Users;
  log.push("greeter built");
  yield* Effect.addFinalizer(() => Effect.sync(() => log.push("greeter released")));
  return { greet: (id: number) => users.name(id).pipe(Effect.map(name => `Hello, ${name}`)) };
}));

const greet = Effect.fn("greet")(function* (id: number) {
  const greeter = yield* Greeter;
  return yield* greeter.greet(id);
});

const exitSummary = <A, E>(exit: Exit.Exit<A, E>) =>
  Exit.match(exit, {
    onSuccess: value => ({ success: value }),
    onFailure: cause => ({ reasons: cause.reasons.map(reason => reason._tag) }),
  });

export const checks = {
  gen: () => Effect.runSync(Effect.gen(function* () {
    let total = 0;
    for (let i = 1; i <= 100; i++) total += yield* Effect.succeed(i);
    return total;
  })),
  genTryFinally: () => {
    const order: string[] = [];
    const exit = Effect.runSyncExit(Effect.gen(function* () {
      try {
        order.push("body");
        yield* Effect.succeed(1);
        return "done";
      } finally {
        order.push("finally");
      }
    }));
    return [exitSummary(exit), order];
  },
  typedErrors: () => Effect.runSync(Effect.gen(function* () {
    const program = (id: number): Effect.Effect<never, Missing | Denied> => id === 0
      ? Effect.fail(new Denied({ by: "policy" }))
      : Effect.fail(new Missing({ id }));
    const handled = (id: number) => program(id).pipe(
      Effect.catchTags({
        Missing: error => Effect.succeed(`missing ${error.id}`),
        Denied: error => Effect.succeed(`denied by ${error.by}`),
      }),
    );
    const one = yield* handled(0);
    const two = yield* handled(7);
    const three = yield* program(3).pipe(
      Effect.catchTag("Missing", error => Effect.succeed([error._tag, error.id, error instanceof Missing, error instanceof Error])),
    );
    const four = yield* Effect.result(program(4));
    return [one, two, three, Result.isFailure(four) && four.failure._tag];
  })),
  defects: () => Effect.runSync(Effect.gen(function* () {
    const thrown = yield* Effect.sync(() => { throw new RangeError("boom"); }).pipe(
      Effect.catchDefect(defect => Effect.succeed(defect instanceof RangeError && defect.message)),
    );
    const died = yield* Effect.exit(Effect.die("bad state"));
    const escaped = yield* Effect.fail("typed").pipe(Effect.orDie, Effect.exit);
    const notCaught = yield* Effect.die("x").pipe(Effect.catch(() => Effect.succeed("caught")), Effect.exit);
    const tried = yield* Effect.try({ try: () => JSON.parse("{"), catch: error => (error as Error).name }).pipe(Effect.flip);
    return [thrown, exitSummary(died), exitSummary(escaped), exitSummary(notCaught), tried];
  })),
  causes: () => {
    const fail = Cause.fail("nope");
    const die = Cause.die(new TypeError("broken"));
    const both = Cause.combine(fail, die);
    return [
      both.reasons.map(reason => reason._tag),
      Cause.hasFails(both), Cause.hasDies(both), Cause.hasInterrupts(both),
      Option.getOrNull(Cause.findErrorOption(both)),
      Cause.squash(die) instanceof TypeError,
      Cause.prettyErrors(both).map(error => [error.name, error.message]),
    ];
  },
  causePretty: () => {
    class Broken extends Data.TaggedError("Broken")<{ readonly message: string }> {}
    const text = Cause.pretty(Cause.fail(new Broken({ message: "the disc is full" })));
    return text.split("\n")[0];
  },
  promises: async () => {
    const value = await Effect.runPromise(Effect.tryPromise(() => Promise.resolve(21)).pipe(Effect.map(n => n * 2)));
    const rejected = await Effect.runPromise(Effect.tryPromise({ try: () => Promise.reject(new Error("offline")), catch: e => (e as Error).message }).pipe(Effect.flip));
    const exit = await Effect.runPromiseExit(Effect.fail("late").pipe(Effect.delay("5 millis")));
    let failure: unknown;
    try {
      await Effect.runPromise(Effect.fail(new Missing({ id: 9 })));
    } catch (error) {
      failure = [(error as Missing)._tag, (error as Missing).id];
    }
    return [value, rejected, exitSummary(exit), failure];
  },
  callbackAbort: async () => {
    const events: string[] = [];
    const controller = new AbortController();
    const running = Effect.runPromiseExit(Effect.callback<string>((resume, signal) => {
      signal.addEventListener("abort", () => events.push("signal aborted"));
      const timer = setTimeout(() => resume(Effect.succeed("late")), 1000);
      return Effect.sync(() => { clearTimeout(timer); events.push("cleanup"); });
    }), { signal: controller.signal });
    setTimeout(() => controller.abort(), 5);
    const exit = await running;
    return [exitSummary(exit), events];
  },
  layers: async () => {
    log.length = 0;
    const program = Effect.gen(function* () {
      const first = yield* greet(1);
      const second = yield* greet(2).pipe(Effect.catchTag("Missing", error => Effect.succeed(`no user ${error.id}`)));
      log.push("ran");
      return [first, second];
    });
    const app = GreeterLive.pipe(Layer.provide(UsersLive));
    const result = await Effect.runPromise(Effect.scoped(Effect.provide(program, app)));
    return [result, log.slice()];
  },
  duration: () => [
    Duration.toMillis(Duration.seconds(90)),
    Duration.format(Duration.seconds(3661)),
    Duration.format(Duration.millis(1500)),
    Duration.toMillis(Duration.sum(Duration.minutes(1), Duration.seconds(30))),
    Duration.isGreaterThan(Duration.hours(1), Duration.minutes(59)),
    Duration.toMinutes(Duration.seconds(90)),
  ],
  dateTime: () => {
    const start = DateTime.makeUnsafe("2024-02-28T23:30:00.000Z");
    const next = DateTime.add(start, { hours: 1 });
    const parts = DateTime.toPartsUtc(next);
    return [
      DateTime.formatIso(next),
      [parts.year, parts.month, parts.day, parts.hour, parts.minute, parts.weekDay],
      DateTime.formatIso(DateTime.startOf(next, "month")),
      DateTime.formatIso(DateTime.add(DateTime.makeUnsafe("2024-01-31T00:00:00Z"), { months: 1 })),
      DateTime.distance(start, next).pipe(Duration.toMillis),
    ];
  },
};
