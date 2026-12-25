import { Effect, Fiber, Schedule, Stream, TxQueue, TxRef } from "effect";

export const checks = {
  pipeline: () => Effect.runPromise(Stream.range(1, 10).pipe(
    Stream.filter(n => n % 2 === 0),
    Stream.map(n => n * n),
    Stream.runCollect,
  )),
  chunking: () => Effect.runPromise(Effect.gen(function* () {
    const groups = yield* Stream.fromIterable("abcdefg").pipe(Stream.grouped(3), Stream.runCollect);
    const scanned = yield* Stream.make(1, 2, 3, 4).pipe(Stream.scan(() => 0, (sum, n) => sum + n), Stream.runCollect);
    const sum = yield* Stream.range(1, 1000).pipe(Stream.runFold(() => 0, (total, n) => total + n));
    return [groups, scanned, sum];
  })),
  concurrent: () => Effect.runPromise(Effect.gen(function* () {
    const mapped = yield* Stream.make(30, 1, 10).pipe(
      Stream.mapEffect(ms => Effect.sleep(ms).pipe(Effect.as(ms)), { concurrency: 3 }),
      Stream.runCollect,
    );
    const merged = yield* Stream.merge(
      Stream.fromSchedule(Schedule.spaced("1 millis")).pipe(Stream.take(3), Stream.map(() => "a")),
      Stream.make("b", "b"),
    ).pipe(Stream.runCollect);
    const flattened = yield* Stream.make(1, 2, 3).pipe(Stream.flatMap(n => Stream.make(...Array<number>(n).fill(n))), Stream.runCollect);
    return [mapped, merged.length, merged.filter(x => x === "a").length, flattened];
  })),
  errorsAndRelease: () => Effect.runPromise(Effect.gen(function* () {
    const events: string[] = [];
    const resource = Stream.scoped(Stream.fromEffect(Effect.acquireRelease(
      Effect.sync(() => events.push("open")),
      () => Effect.sync(() => events.push("close")),
    )));
    const recovered = yield* resource.pipe(
      Stream.flatMap(() => Stream.make(1, 2).pipe(Stream.concat(Stream.fail("broken")))),
      Stream.catch(error => Stream.succeed(error.length)),
      Stream.runCollect,
    );
    const taken = yield* Stream.iterate(1, n => n * 2).pipe(Stream.take(5), Stream.runCollect);
    return [recovered, events, taken];
  })),
  transactions: () => Effect.runPromise(Effect.gen(function* () {
    const from = yield* TxRef.make(100);
    const to = yield* TxRef.make(0);
    const transfer = (amount: number) => Effect.tx(Effect.gen(function* () {
      const balance = yield* TxRef.get(from);
      if (balance < amount) return yield* Effect.txRetry;
      yield* TxRef.set(from, balance - amount);
      yield* TxRef.update(to, n => n + amount);
    }));
    yield* Effect.forEach(Array.from({ length: 10 }, () => 10), transfer, { concurrency: "unbounded", discard: true });
    // One more than is there waits until a deposit arrives.
    const waiting = yield* Effect.forkChild(transfer(5));
    yield* Effect.sleep("2 millis");
    const parked = waiting.pollUnsafe() === undefined;
    yield* Effect.tx(TxRef.set(from, 5));
    yield* Fiber.join(waiting);
    const rolledBack = yield* Effect.tx(Effect.gen(function* () {
      yield* TxRef.set(to, -1);
      return yield* Effect.fail("abort");
    })).pipe(Effect.flip);
    return [yield* TxRef.get(from), yield* TxRef.get(to), parked, rolledBack];
  })),
  txQueue: () => Effect.runPromise(Effect.gen(function* () {
    const queue = yield* TxQueue.unbounded<number>();
    yield* TxQueue.offerAll(queue, [3, 1, 2]);
    return [yield* TxQueue.size(queue), yield* TxQueue.take(queue), yield* TxQueue.take(queue)];
  })),
};
