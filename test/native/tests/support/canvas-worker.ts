import { createContext, runInContext } from "node:vm";

const [asset, ...commands] = Bun.argv.slice(2);
const bundle = await Bun.file(asset).text();
const worker = await Bun.file(new URL("../../../../platform/web/worker.js", import.meta.url)).text();
const batches: string[] = [];
const context = createContext({
  queueMicrotask, setTimeout, clearTimeout, performance, URL, AbortController,
  location: { href: "https://ink.example/worker.js?app=https://ink.example/app.js" },
  importScripts: () => runInContext(bundle, context),
  addEventListener: () => {},
  postMessage: (data: { type: string; batch: string; message: string }) => {
    if (data.type === "error") throw new Error(data.message);
    if (data.type === "commit") batches.push(data.batch);
  },
});
runInContext("globalThis.self = globalThis", context);
runInContext(worker, context);
for (const command of commands) {
  if (command !== "mount") {
    context.command = { type: "receive", source: JSON.stringify({ type: "test", command }) };
    runInContext("onmessage({ data: command })", context);
  }
  await new Promise(resolve => setTimeout(resolve, 0));
  if (batches.length !== 1) throw new Error(`Expected one commit for ${command}, got ${batches.length}`);
  console.log(batches.pop());
}
