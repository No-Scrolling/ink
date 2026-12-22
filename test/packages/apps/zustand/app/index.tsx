import { Screen, Text } from "ink";
import { useEffect } from "react";
import { create } from "zustand";
import { persist, createJSONStorage, subscribeWithSelector } from "zustand/middleware";
import { useShallow } from "zustand/react/shallow";
import { createStore } from "zustand/vanilla";
import { report } from "../../_shared/report";

const useCounter = create<{ count: number; other: number; increment: () => void }>(set => ({
  count: 0,
  other: 0,
  increment: () => set(state => ({ count: state.count + 1 })),
}));

const renders: string[] = [];
let rendered: (() => void) | undefined;
const settled = () => new Promise<void>(resolve => { rendered = resolve; });

function Count() {
  const count = useCounter(state => state.count);
  const [double, parity] = useCounter(useShallow(state => [state.count * 2, state.count % 2]));
  useEffect(() => {
    renders.push(`${count} ${double} ${parity}`);
    rendered?.();
  });
  return <Text>{`Count ${count}`}</Text>;
}

let mounted: () => void;
const ready = new Promise<void>(resolve => { mounted = resolve; });

export default function App() {
  useEffect(() => mounted(), []);
  return (
    <Screen>
      <Count />
    </Screen>
  );
}

report({
  react: async () => {
    await ready;
    let next = settled();
    useCounter.getState().increment();
    await next;
    // A change the component does not select renders nothing.
    useCounter.setState({ other: 1 });
    next = settled();
    useCounter.getState().increment();
    await next;
    return renders;
  },
  middleware: async () => {
    const saved = new Map<string, string>();
    const store = createStore(subscribeWithSelector(persist(() => ({ name: "a", count: 0 }), {
      name: "store",
      storage: createJSONStorage(() => ({
        getItem: key => saved.get(key) ?? null,
        setItem: (key, value) => { saved.set(key, value); },
        removeItem: key => { saved.delete(key); },
      })),
    })));
    const names: string[] = [];
    store.subscribe(state => state.name, (name, previous) => names.push(`${previous}>${name}`));
    store.setState({ count: 1 });
    store.setState({ name: "b" });
    return [names, saved.get("store"), store.persist.hasHydrated()];
  },
});
