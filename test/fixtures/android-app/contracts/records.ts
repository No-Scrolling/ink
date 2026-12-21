import { createStore } from "@ink/store";

export const origin = "http://127.0.0.1:18765";

const decode = (value: unknown): unknown[] => {
  if (!Array.isArray(value)) throw new Error("Expected a list of records");
  return value;
};
/** What the worker and overlay did, kept where the app can read it. */
export function records(name: string) {
  const store = createStore({ key: `contract.${name}`, version: 1, initial: [], decode });
  return {
    get: () => store.get(),
    /** Returns how many records there are now. */
    async add(record: unknown) {
      await store.update(list => [...list, record]);
      return (await store.get()).length;
    },
  };
}
