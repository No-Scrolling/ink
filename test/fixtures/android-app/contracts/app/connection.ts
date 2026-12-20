import { defineConnection } from "@ink/network/connections";
import { secureStore } from "@ink/secure-store";
import { createStore } from "@ink/store";

type Command = { kind: "echo"; text: string } | { kind: "binary" } | { kind: "close" } | { kind: "hello" };
type Event = { kind: string; text?: string; count?: number } | { kind: "binary"; bytes: number[] };

export const connectionLog = createStore<string[]>({
  key: "connection-log", version: 1, initial: [],
  decode: value => {
    if (!Array.isArray(value) || value.some(item => typeof item !== "string")) throw new Error("Expected a connection log");
    return value;
  },
});
const record = (entry: string) => connectionLog.update(log => [...log, entry]);

export const contract = defineConnection({
  id: "contract",
  foreground: { title: "SDK contracts", text: "Connected to the fixture server" },
  async connect({ attempt }) {
    const token = await secureStore.get("connection-token");
    if (token === null) return null;
    await record(`connect:${attempt}`);
    return { url: "ws://127.0.0.1:18765/connection", headers: { Authorization: `Bearer ${token}` }, protocols: ["ink-contract"] };
  },
  encode: (command: Command) => JSON.stringify(command),
  decode: (frame): Event => typeof frame === "string" ? JSON.parse(frame) : { kind: "binary", bytes: Array.from(frame) },
  async onOpen({ protocol, send }) {
    await record(`open:${protocol}`);
    await send({ kind: "hello" });
  },
  async onMessage({ data }) {
    if ("bytes" in data) await record(`binary:${data.bytes.join(",")}`);
    else if (data.kind === "welcome") await record(`welcome:${data.count}`);
    else {
      if (data.kind === "push") console.log(`INK_CONNECTION_PUSH ${data.text}`);
      await record(`${data.kind}:${data.text}`);
    }
  },
  async onClose({ code, reason }) { await record(`close:${code}:${reason}`); },
});
