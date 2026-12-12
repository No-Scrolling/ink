import { createCollection, runInSlices, Screen } from "ink";
import { onNativeMessage } from "ink/native";
import { busy, sum } from "../workers";

declare const __inkPost: (message: string) => void;
const report = (name: string, value: unknown) => __inkPost(JSON.stringify({ name, value }));
const abort = new AbortController();
async function catalogue() {
  const items = Array.from({ length: 5000 }, (_, i) => ({
    id: String(i), artist: i % 2 ? "Zürich" : "Paris", year: 2000 + (i % 5),
  }));
  const data = await createCollection(items, { key: "id", searchFields: ["artist"] });
  const query = { search: "ZÜRICH", sort: "year", descending: true, limit: 2 } as const;
  report("first", await data.query(query));
  report("second", await data.query({ ...query, offset: 2 }));
  await data.upsert([{ id: "7", artist: "Zürich", year: 2030 }, { id: "new", artist: "Zürich", year: 2040 }]);
  await data.remove(["9"]);
  try {
    await data.upsert([{ id: "7", artist: "Paris", year: 1990 }, { id: "7", artist: "Paris", year: 1991 }]);
  } catch {
    report("after", await data.query(query));
  }
  await data.close();
  try { await data.query(); } catch { report("closed", true); }
}
onNativeMessage("test", message => {
  if (message.command === "slice") {
    let total = 0;
    void runInSlices(1001, (start, end) => {
      for (let i = start; i < end; i++) total += i;
    }).then(() => report("total", total));
  }
  if (message.command === "cancel-slice") {
    const controller = new AbortController();
    let visited = 0;
    void runInSlices(1000, (start, end) => {
      visited += end - start;
      controller.abort("cancelled");
    }, { batchSize: 32, signal: controller.signal }).catch(reason => report("cancel-slice", { reason, visited }));
  }
  if (message.command === "catalogue") void catalogue();
  if (message.command === "busy") {
    void busy.run(null, { signal: abort.signal }).catch(error => report("cancelled", error));
    report("started", true);
  }
  if (message.command === "timeout") {
    void busy.run(null, { timeoutMs: 100 }).catch(error => report("timeout", error.kind));
  }
  if (message.command === "echo") report("echo", 42);
  if (message.command === "stop") abort.abort("stopped");
  if (message.command === "latest") {
    void Promise.all([sum.runLatest(1), sum.runLatest(2), sum.runLatest(3)])
      .then(values => report("latest", values));
  }
  if (message.command === "sum") void sum.run(1000).then(value => report("sum", value));
});
export default function App() { return <Screen title="Jobs" />; }
