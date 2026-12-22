import { Context, Effect, Fiber, Layer, ManagedRuntime, Schedule, Stream, SubscriptionRef } from "effect";
import { Screen, Text } from "ink";
import { useEffect, useState } from "react";
import { report } from "../../_shared/report";

const events: string[] = [];

class Counter extends Context.Service<Counter, {
  readonly changes: Stream.Stream<number>;
  readonly increment: Effect.Effect<void>;
}>()("Counter") {}

const CounterLive = Layer.effect(Counter, Effect.gen(function* () {
  const count = yield* SubscriptionRef.make(0);
  events.push("built");
  yield* Effect.addFinalizer(() => Effect.sync(() => events.push("disposed")));
  return { changes: SubscriptionRef.changes(count), increment: SubscriptionRef.update(count, n => n + 1) };
}));

const runtime = ManagedRuntime.make(CounterLive);

let shown: (value: number) => void;
const reached = (target: number) => new Promise<number>(resolve => {
  shown = value => { if (value === target) resolve(value); };
});

function Count() {
  const [count, setCount] = useState(-1);
  useEffect(() => {
    const subscription = runtime.runFork(Effect.gen(function* () {
      const counter = yield* Counter;
      yield* Stream.runForEach(counter.changes, value => Effect.sync(() => setCount(value)));
    }).pipe(Effect.ensuring(Effect.sync(() => events.push("unsubscribed")))));
    return () => void Effect.runFork(Fiber.interrupt(subscription));
  }, []);
  useEffect(() => shown?.(count), [count]);
  return <Text>{`Count ${count}`}</Text>;
}

let show: (visible: boolean) => void;
let mounted: () => void;

export default function App() {
  const [visible, setVisible] = useState(true);
  show = setVisible;
  useEffect(() => mounted?.(), []);
  return <Screen>{visible ? <Count /> : <Text>Hidden</Text>}</Screen>;
}

const increment = Effect.gen(function* () {
  const counter = yield* Counter;
  yield* counter.increment;
});

const ready = new Promise<void>(resolve => { mounted = resolve; });

report({
  rendersUpdates: async () => {
    await ready;
    const first = reached(5);
    await runtime.runPromise(increment.pipe(Effect.repeat(Schedule.recurs(4))));
    return [await first, events.slice()];
  },
  unmountAndDispose: async () => {
    show(false);
    await new Promise(resolve => setTimeout(resolve, 20));
    await runtime.dispose();
    const after = await runtime.runPromiseExit(increment);
    return [events.slice(), after._tag];
  },
});
