import { Screen, Text } from "ink";
import { onNativeMessage } from "ink/native";
import { files, tests } from "../../../.generated/zod/index.js";

declare const __inkPost: (source: string) => void;

// Vitest gives each file its own modules, so the harness starts the app once per file.
onNativeMessage("test", async ({ file }) => {
  const [, load] = files.find(([name]: [string]) => name === file)!;
  const failed: [string, string][] = [];
  try {
    load();
    for (const { name, body } of tests) {
      try {
        await body();
      } catch (error) {
        failed.push([name, String(error).split("\n")[0].slice(0, 200)]);
      }
    }
  } catch (error) {
    failed.push(["(load)", String(error).split("\n")[0].slice(0, 200)]);
  }
  __inkPost(JSON.stringify({ type: "file", ran: tests.length, failed }));
});
__inkPost(JSON.stringify({ type: "files", names: files.map(([name]: [string]) => name) }));

export default function App() {
  return (
    <Screen>
      <Text>Packages</Text>
    </Screen>
  );
}
