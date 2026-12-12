import { useEffect, useState } from "react";
import { CollectionList, createCollection, openCollection, Row, Screen, Stack, Text, type Collection } from "ink";
import packed from "../.ink/catalogue.inkcollection";
import catalogue from "../.ink/catalogue.json?collection";
import { onNativeMessage } from "ink/native";

declare const __inkPost: (message: string) => void;
type Item = { id: string; title: string; number: number };
let rendered = 0;
export default function App() {
  const [data, setData] = useState<Collection<Item>>();
  const [search, setSearch] = useState("");
  const [mode, setMode] = useState("variable");
  const [atEnd, setAtEnd] = useState(false);
  useEffect(() => onNativeMessage("test", ({ command }) => {
    if (command === "packed" || command === "asset" || command === "compiled" || command === "plain" || command === "variable") {
      const options = { key: "id", searchFields: ["title"] } as const;
      if (command === "asset" || command === "packed") {
        setMode("compiled");
        void openCollection<Item>(command === "packed" ? packed : catalogue, options).then(setData);
      } else {
        setMode(command);
        const rows = Array.from({ length: 100_000 }, (_, number) => ({
          id: String(number), number, title: (number % 2 ? "Odd " : "Even ") + number,
        }));
        void createCollection(rows, options).then(setData);
      }
    }
    if (command === "numbered") setMode(command);
    if (command === "large") {
      const padding = "x".repeat(25_000);
      const rows = Array.from({ length: 4096 }, (_, number) => ({
        id: String(number), number, title: number % 64 ? "Small" : "Large " + number,
        padding: number % 64 ? "" : padding,
      }));
      void data?.close().then(() => createCollection(rows, { key: "id", searchFields: ["title"] }))
        .then(next => { setSearch("large"); setData(next); });
    }
    if (command === "open-end") setAtEnd(true);
    if (command === "append") void data?.upsert([{ id: "100000", title: "New", number: 100000 }]);
    if (command === "first" || command === "restore") {
      void data?.upsert([{ id: "0", number: 0, title: command === "first" ? "Edited" : "Even 0" }]);
    }
    if (command === "edit") void data?.upsert([{ id: "99999", title: "Changed", number: 99999 }]);
    if (command === "prune") {
      void data?.remove([
        ...Array.from({ length: 200 }, (_, i) => String(800 + i)),
        ...Array.from({ length: 80 }, (_, i) => String(1005 + i)),
      ]);
    }
    if (command === "reinsert") {
      void data?.upsert([{ id: "1", title: "Reinserted", number: 1 }]);
    }
    if (command === "remove") void data?.remove(["1", "2"]);
    if (command === "even") setSearch("EVEN");
    if (command === "odd") setSearch("odd");
    if (command === "empty") setSearch("missing");
  }), [data]);
  if (mode === "numbered") return <Screen title="Catalogue">
    {data && <CollectionList collection={data} search={search} sort="number" descending
      renderItem={(item, index) => { return <Stack>
        <Text>{index + 1}. {item.title ?? "Untitled"}</Text>
        <Row title={item.title} onPress={() => __inkPost(JSON.stringify({ type: "selected", key: item.id, index, rendered }))} />
      </Stack>; }} />}
  </Screen>;
  if (mode === "compiled") return <Screen title="Catalogue">
    {data && <CollectionList key={atEnd ? "end" : "start"} initialPosition={atEnd ? "end" : "start"}
      followEnd={atEnd} collection={data} search={search} sort={search ? "number" : undefined}
      descending={!!search} gap={24} renderItem={(item, index) =>
        <Stack onPress={() => __inkPost(JSON.stringify({ type: "selected", key: item.id, index, rendered, search }))}>
          <Text>{item.title} at {index}</Text>
        </Stack>
      } />}
  </Screen>;
  return <Screen title="Catalogue">
    {data && <CollectionList key={atEnd ? "end" : "start"} initialPosition={atEnd ? "end" : "start"}
      followEnd={atEnd} collection={data} search={search} sort={search ? "number" : undefined}
      descending={!!search} gap={24} renderItem={(item, index) => {
        rendered++;
        return <Stack onPress={() => __inkPost(JSON.stringify({ type: "selected", key: item.id, index, rendered }))}>
          <Text>{item.title} at {index}</Text>
          {mode === "variable" && item.number >= 99985 && <Text>More detail</Text>}
        </Stack>;
      }} />}
  </Screen>;
}
