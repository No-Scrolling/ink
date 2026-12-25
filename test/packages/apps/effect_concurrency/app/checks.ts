import { Deferred, Duration, Effect, Exit, Fiber, PubSub, Queue, Ref, Schedule, Scope, Semaphore } from "effect";
import { TestClock } from "effect/testing";

const tags = (exit: Exit.Exit<unknown, unknown>) =>
  Exit.isSuccess(exit) ? "Success" : exit.cause.reasons.map(reason => reason._tag).join("+");

export const checks = {
  retries: () => Effect.runPromise(Effect.gen(function* () {
    let attempts = 0;
    const flaky = Effect.suspend(() => ++attempts < 4 ? Effect.fail(`attempt ${attempts}`) : Effect.succeed(attempts));
    const succeeded = yield* Effect.retry(flaky, Schedule.recurs(5));
    attempts = 0;
    const gaveUp = yield* Effect.retry(flaky, Schedule.recurs(1)).pipe(Effect.flip);
    let ticks = 0;
    yield* Effect.repeat(Effect.sync(() => ticks++), Schedule.spaced("1 millis").pipe(Schedule.upTo({ times: 3 })));
    return [succeeded, gaveUp, ticks];
  })),
  // Exponential delays of 100, 200 and 400 ms, measured on the test clock.
  testClock: () => Effect.runPromise(Effect.scoped(Effect.gen(function* () {
    const times: number[] = [];
    const clock = yield* Effect.clockWith(c => Effect.succeed(c));
    const failing = Effect.suspend(() => {
      times.push(clock.currentTimeMillisUnsafe());
      return Effect.fail("no");
    });
    const fiber = yield* Effect.forkChild(Effect.retry(failing, Schedule.exponential("100 millis").pipe(Schedule.upTo({ times: 3 }))).pipe(Effect.exit));
    yield* TestClock.adjust("699 millis");
    const before = times.length;
    yield* TestClock.adjust("1 millis");
    const exit = yield* Fiber.join(fiber);
    return [before, times, tags(exit)];
  }).pipe(Effect.provide(TestClock.layer())))),
  timeouts: () => Effect.runPromise(Effect.gen(function* () {
    const fast = yield* Effect.succeed("fast").pipe(Effect.timeout("50 millis"));
    const slow = yield* Effect.sleep("1 second").pipe(Effect.timeout("5 millis"), Effect.flip);
    const option = yield* Effect.sleep("1 second").pipe(Effect.timeoutOption("5 millis"));
    return [fast, slow._tag, option._tag];
  })),
  interruptionOrder: () => Effect.runPromise(Effect.gen(function* () {
    const events: string[] = [];
    const started = yield* Deferred.make<void>();
    const task = Effect.gen(function* () {
      yield* Effect.acquireRelease(Effect.sync(() => events.push("acquire a")), () => Effect.sync(() => events.push("release a")));
      yield* Effect.acquireRelease(Effect.sync(() => events.push("acquire b")), (_, exit) => Effect.sync(() => events.push(`release b after ${tags(exit)}`)));
      yield* Deferred.succeed(started, void 0);
      yield* Effect.never;
    }).pipe(
      Effect.onInterrupt(() => Effect.sync(() => events.push("interrupted"))),
      Effect.ensuring(Effect.sync(() => events.push("ensuring"))),
      Effect.scoped,
      Effect.onExit(exit => Effect.sync(() => events.push(`exit ${tags(exit)}`))),
    );
    const fiber = yield* Effect.forkChild(task);
    yield* Deferred.await(started);
    yield* Fiber.interrupt(fiber);
    const exit = yield* Fiber.await(fiber);
    return [events, tags(exit)];
  })),
  uninterruptible: () => Effect.runPromise(Effect.gen(function* () {
    const events: string[] = [];
    const started = yield* Deferred.make<void>();
    const fiber = yield* Effect.forkChild(Effect.gen(function* () {
      yield* Effect.uninterruptible(Effect.gen(function* () {
        yield* Deferred.succeed(started, void 0);
        yield* Effect.sleep("10 millis");
        events.push("finished critical section");
      }));
      events.push("not reached");
    }));
    yield* Deferred.await(started);
    yield* Fiber.interrupt(fiber);
    return events;
  })),
  concurrencyLimit: () => Effect.runPromise(Effect.gen(function* () {
    let running = 0;
    let peak = 0;
    const finished: number[] = [];
    // Delays chosen so that completion order differs from input order.
    const delays = [200, 5, 5, 5, 5, 5];
    const results = yield* Effect.forEach(delays, (delay, index) => Effect.gen(function* () {
      peak = Math.max(peak, ++running);
      yield* Effect.sleep(Duration.millis(delay));
      running--;
      finished.push(index);
      return index * 10;
    }), { concurrency: 2 });
    return [results, peak, finished[finished.length - 1] !== 5, finished.length];
  })),
  race: () => Effect.runPromise(Effect.gen(function* () {
    const events: string[] = [];
    const slow = Effect.sleep("1 second").pipe(Effect.as("slow"), Effect.onInterrupt(() => Effect.sync(() => events.push("slow interrupted"))));
    const winner = yield* Effect.race(slow, Effect.sleep("5 millis").pipe(Effect.as("quick")));
    const all = yield* Effect.all({ a: Effect.succeed(1), b: Effect.sleep("1 millis").pipe(Effect.as("two")) }, { concurrency: "unbounded" });
    const failFast = yield* Effect.all([
      Effect.sleep("1 second").pipe(Effect.onInterrupt(() => Effect.sync(() => events.push("sibling interrupted")))),
      Effect.fail("first failure"),
    ], { concurrency: 2 }).pipe(Effect.flip);
    return [winner, all, failFast, events];
  })),
  queue: () => Effect.runPromise(Effect.gen(function* () {
    const queue = yield* Queue.bounded<number>(2);
    const produced: number[] = [];
    const producer = yield* Effect.forkChild(Effect.forEach([1, 2, 3, 4, 5], n => Queue.offer(queue, n).pipe(Effect.tap(() => Effect.sync(() => produced.push(n))))));
    yield* Effect.sleep("5 millis");
    const beforeTaking = produced.length;
    const taken: number[] = [];
    for (let i = 0; i < 5; i++) taken.push(yield* Queue.take(queue));
    yield* Fiber.join(producer);
    yield* Queue.shutdown(queue);
    const afterShutdown = yield* Queue.take(queue).pipe(Effect.exit);
    return [beforeTaking, taken, Exit.isFailure(afterShutdown)];
  })),
  pubSub: () => Effect.runPromise(Effect.scoped(Effect.gen(function* () {
    const hub = yield* PubSub.unbounded<string>();
    const first = yield* PubSub.subscribe(hub);
    yield* PubSub.publish(hub, "one");
    const second = yield* PubSub.subscribe(hub);
    yield* PubSub.publishAll(hub, ["two", "three"]);
    return [yield* PubSub.takeAll(first), yield* PubSub.takeAll(second)];
  }))),
  refAndSemaphore: () => Effect.runPromise(Effect.gen(function* () {
    const counter = yield* Ref.make(0);
    yield* Effect.forEach(Array.from({ length: 200 }, (_, i) => i), () => Ref.update(counter, n => n + 1), { concurrency: "unbounded", discard: true });
    const gate = yield* Semaphore.make(1);
    const events: string[] = [];
    yield* Effect.forEach(["a", "b", "c"], name => gate.withPermits(1)(Effect.gen(function* () {
      events.push(`${name} in`);
      yield* Effect.sleep("1 millis");
      events.push(`${name} out`);
    })), { concurrency: "unbounded", discard: true });
    return [yield* Ref.get(counter), events];
  })),
  deferred: () => Effect.runPromise(Effect.gen(function* () {
    const deferred = yield* Deferred.make<string, string>();
    const waiters = yield* Effect.forEach([1, 2], () => Effect.forkChild(Deferred.await(deferred).pipe(Effect.result)));
    yield* Deferred.fail(deferred, "broken promise");
    const again = yield* Deferred.succeed(deferred, "too late");
    const results = yield* Effect.forEach(waiters, Fiber.join);
    return [again, results.map(result => result._tag === "Failure" ? result.failure : "success")];
  })),
  scope: () => Effect.runPromise(Effect.gen(function* () {
    const events: string[] = [];
    const scope = yield* Scope.make();
    yield* Scope.addFinalizer(scope, Effect.sync(() => events.push("first added")));
    yield* Scope.addFinalizer(scope, Effect.sync(() => events.push("second added")));
    const fiber = yield* Effect.forkIn(Effect.never.pipe(Effect.onInterrupt(() => Effect.sync(() => events.push("fibre stopped")))), scope);
    yield* Effect.yieldNow;
    yield* Scope.close(scope, Exit.void);
    return [events, tags(yield* Fiber.await(fiber))];
  })),
  // A long chain must not use the stack.
  deepChain: () => Effect.runSync(Effect.gen(function* () {
    let effect = Effect.succeed(0);
    for (let i = 0; i < 100_000; i++) effect = Effect.flatMap(effect, n => Effect.succeed(n + 1));
    return yield* effect;
  })),
};
