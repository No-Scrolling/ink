import { useEffect, useState } from "react";
import { Screen, Text } from "ink";
import { callNative, callNativeBytes, NativeError, onNativeMessage } from "ink/native";

declare const __inkPost: (source: string) => void;
const report = (label: string, value: unknown) =>
  __inkPost(JSON.stringify({ type: "probe", label, value }));
let controller: AbortController | undefined;
let retained: Uint8Array | undefined;
onNativeMessage("test", (message) => {
  const command = message.command;
  if (command === "call") {
    controller = new AbortController();
    if (message.preAborted) controller.abort("before-send");
    callNative(
      "fixture",
      "lookup",
      { name: "café" },
      { signal: controller.signal, timeoutMs: 1234 },
    ).then(
      (value) => report("settled", value),
      (error) =>
        report(
          "rejected",
          error instanceof NativeError ? [error.kind, error.message, error.retryable] : error,
        ),
    );
  } else if (command === "abort") {
    controller?.abort("user-cancelled");
    report("aborted", true);
  } else if (command === "binary") {
    const source = new Uint8Array([99, 0, 127, 128, 255, 88]);
    callNativeBytes("fixture", "binary", {}, { bytes: source.subarray(1, 5) }).then((result) => {
      retained = result.bytes;
      report("binary-result", [result.value, Array.from(retained)]);
    });
    source.fill(9);
  } else if (command === "retained") {
    report("retained", Array.from(retained ?? []));
  } else if (command === "pending") {
    for (let index = 0; index < Number(message.count); index++) {
      callNative("fixture", "pending", { index }).catch((error) =>
        report("capacity", [error.kind, error.retryable]),
      );
    }
    queueMicrotask(() => report("pending-sent", message.round));
  } else if (command === "loop") loop(message.value as boolean);
  else if (command === "sort") {
    // The compiler gives the first of these a faster way of its own.
    const rows = message.value as { date: string; title: string }[];
    report("sorted", [
      [...rows].sort((a, b) => (Date.parse(b.date ?? "") || 0) - (Date.parse(a.date ?? "") || 0) || a.title.localeCompare(b.title)),
      [...rows].sort((a, b) => a.title.localeCompare(b.title)),
    ].map(sorted => sorted.map(row => row.title)));
  } else if (command === "echo") report("echo", message.value);
});
let loop: (value: boolean) => void;
/** The mistake of an effect without dependencies which sets state every time. */
function Endless() {
  const [count, setCount] = useState(0);
  useEffect(() => setCount(count + 1));
  if (count === 150) report("looping", count);
  return <Text>{count}</Text>;
}
export default function App() {
  const [looping, setLooping] = useState(false);
  loop = setLooping;
  return (
    <Screen>
      <Text>Runtime fixture</Text>
      {looping && <Endless />}
    </Screen>
  );
}
