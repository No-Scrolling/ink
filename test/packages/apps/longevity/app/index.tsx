// A round of the work a long-running app repeats. The host asks for rounds and measures memory.
import { Deferred, Effect, Fiber, ManagedRuntime, Layer, PubSub, Stream } from "effect";
import { Screen, Text } from "ink";
import { onNativeMessage } from "ink/native";
import { useEffect, useState } from "react";

declare const __inkPost: (source: string) => void;

const runtime = ManagedRuntime.make(Layer.empty);

// What the app keeps: a cache of recent entries, replaced a part at a time.
const cache = new Map<string, { title: string; pixels: Uint8Array; open: () => number }>();
let oldest = 0;
let newest = 0;
const insert = () => {
  const id = newest++;
  const title = `entry ${id} ${"\u00e9\u4e16".repeat(id % 20)}`;
  cache.set(`key-${id}`, { title, pixels: new Uint8Array(512).fill(id), open: () => title.length + id });
};
for (let i = 0; i < 4000; i++) insert();

const effects = Effect.gen(function* () {
  const hub = yield* PubSub.unbounded<number>();
  const ready = yield* Deferred.make<void>();
  const subscriber = yield* Effect.forkChild(Effect.scoped(Effect.gen(function* () {
    const subscription = yield* PubSub.subscribe(hub);
    yield* Deferred.succeed(ready, undefined);
    return yield* Stream.fromSubscription(subscription).pipe(Stream.take(200), Stream.runFold(() => 0, (a, b) => a + b));
  })));
  yield* Deferred.await(ready);
  yield* PubSub.publishAll(hub, Array.from({ length: 200 }, (_, i) => i));
  const squares = yield* Effect.forEach(Array.from({ length: 200 }, (_, i) => i), i => Effect.yieldNow.pipe(Effect.as(i * i)), { concurrency: 16 });
  const sleepers = yield* Effect.forEach(Array.from({ length: 50 }), () => Effect.forkChild(Effect.sleep("1 hour")));
  yield* Fiber.interruptAll(sleepers);
  return (yield* Fiber.join(subscriber)) + squares[199];
});

function subscriptions() {
  const target = new EventTarget();
  const controller = new AbortController();
  let heard = 0;
  for (let i = 0; i < 200; i++) target.addEventListener("tick", () => heard++, { signal: controller.signal });
  target.dispatchEvent(new Event("tick"));
  controller.abort();
  target.dispatchEvent(new Event("tick"));
  return heard;
}

async function timers() {
  for (let i = 0; i < 500; i++) clearTimeout(setTimeout(() => cache.clear(), 3_600_000));
  const fired = await Promise.all(Array.from({ length: 100 }, (_, i) => new Promise<number>(resolve => setTimeout(resolve, 0, i))));
  return fired.length;
}

async function promises() {
  let chain = Promise.resolve(0);
  for (let i = 0; i < 2000; i++) chain = chain.then(n => n + 1);
  // Never settled, so they must go with whatever holds them.
  for (let i = 0; i < 200; i++) void new Promise(() => {}).then(() => cache.clear());
  return chain;
}

function data() {
  let length = 0;
  for (let i = 0; i < 64; i++) length += new Uint8Array(65536).fill(i).length;
  const text = Array.from({ length: 4000 }, (_, i) => `line ${i} of ${newest}`).join("\n");
  length += text.toUpperCase().split("\n").length + JSON.parse(JSON.stringify([...cache.keys()])).length;
  for (let i = 0; i < 1000; i++) {
    cache.delete(`key-${oldest++}`);
    insert();
  }
  return length;
}

// The longest of many small allocations shows how long a collection stops the app.
function pause() {
  let longest = 0;
  let previous = performance.now();
  for (let i = 0; i < 2000; i++) {
    Array.from({ length: 50 }, (_, j) => ({ j, label: `${i}:${j}` }));
    const now = performance.now();
    longest = Math.max(longest, now - previous);
    previous = now;
  }
  return longest;
}

let render: (round: number) => Promise<void>;

function Row({ round }: { round: number }) {
  useEffect(() => {
    const timer = setInterval(() => cache.get(`key-${oldest}`)?.open(), 1000);
    return () => clearInterval(timer);
  }, []);
  return <Text>{`Row ${round}`}</Text>;
}

export default function App() {
  const [{ round, done }, setRound] = useState({ round: 0, done: () => {} });
  render = next => new Promise(done => setRound({ round: next, done }));
  useEffect(() => done(), [done]);
  return (
    <Screen>
      {Array.from({ length: 20 }, (_, i) => <Row key={round * 20 + i} round={round} />)}
    </Screen>
  );
}

let rounds = 0;
onNativeMessage("round", async () => {
  await render(++rounds);
  const total = await runtime.runPromise(effects) + subscriptions() + await timers() + await promises() + data();
  __inkPost(JSON.stringify({ type: "round", total, size: cache.size, longest: pause() }));
});
__inkPost(JSON.stringify({ type: "ready" }));
