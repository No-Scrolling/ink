import "@ink/network";
import { Screen, Text } from "ink";
import { onNativeMessage } from "ink/native";
import urlCases from "../url-cases.json";

declare const __inkPost: (source: string) => void;
const report = (label: string, value: unknown) =>
  __inkPost(JSON.stringify({ type: "probe", label, value }));

onNativeMessage("test", message => {
  void inspect(String(message.command)).catch(error => report("error", String(error)));
});

async function inspect(command: string) {
  if (command === "wpt") {
    report("wpt", urlCases.map(test => {
      try {
        const url = new URL(test.input, "base" in test ? test.base ?? undefined : undefined);
        if ("property" in test && typeof test.value === "string") {
          if (test.property === "host") url.host = test.value;
          else url.hostname = test.value;
        }
        return url.href;
      } catch { return null; }
    }));
  } else if (command === "status") {
    report("status", "running");
  } else if (command === "url") {
    const url = new URL("../café?tag=one&tag=two", "https://EXAMPLE.com/notes/");
    report("url", [url.href, url.hostname, url.searchParams.getAll("tag")]);
  } else if (command === "invalid-url") {
    // Making it is what must fail, not reading it.
    const made = ["not a url", "https://", "https://example.com/"].map(input => {
      try { new URL(input); return true; } catch { return false; }
    });
    report("invalid-url", [made, URL.canParse("not a url"), URL.canParse("https://example.com/"), URL.parse("not a url")]);
  } else if (command === "idna") {
    const hosts = [
      "EXAMPLE.com", "münchen.de", "XN--MNCHEN-3YA.de", "faß.de", "☕.example",
      "ẞ.com", "look\u180Eout.net", "look\u206Bout.net", "Ӏ.com", "㛼.com", "Ↄ.com",
      "例え。テスト", "-x.ß", "x-.ß", "ab--c.ß", "a..ß.",
      "a".repeat(64) + ".ß", "אa.example", "a\u200Db.example", "\u0301a.example",
      "xn--", "xn--a", "exa%23mple.org",
    ];
    report("idna", hosts.map(host => {
      try { return new URL("https://" + host + "/").hostname; }
      catch (error) { if (error instanceof TypeError) return null; throw error; }
    }));
    const url = new URL("https://example.com/");
    url.hostname = "münchen.de";
    report("idna-setter", url.href);
    url.hostname = "a\u200Db.example";
    report("idna-invalid-setter", url.href);
  } else if (command === "bodies") {
    const blob = new Blob([new Uint8Array([0, 128, 255]), "café"]);
    const response = new Response('{"title":"café"}', {
      status: 201, headers: { "Content-Type": "application/json" },
    });
    const clone = response.clone();
    report("bodies", [
      Array.from(new Uint8Array(await blob.arrayBuffer())),
      response.status, response.headers.get("content-type"),
      await response.json(), await clone.text(), response.bodyUsed, clone.bodyUsed,
    ]);
  } else if (command === "streams") {
    const stream = new ReadableStream<string>({
      start(controller) { controller.enqueue("café"); controller.enqueue("notes"); controller.close(); },
    }).pipeThrough(new TransformStream<string, string>({
      transform(value, controller) { controller.enqueue(value.toUpperCase()); },
    }));
    const reader = stream.getReader();
    report("streams", [await reader.read(), await reader.read(), await reader.read()]);
  }
}

export default function App() {
  return <Screen><Text>Split web contract</Text></Screen>;
}
