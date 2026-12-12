import { useEffect, useState } from "react";
import { CollectionList, createCollection, Screen, Stack, Text, type Collection } from "ink";
import { onNativeMessage } from "ink/native";

declare const __inkPost: (message: string) => void;
type Item = { id: string; title: string; number: number };
let rendered = 0;
export default function App() {
  const [data, setData] = useState<Collection<Item>>();
  const [search, setSearch] = useState("");
  const [atEnd, setAtEnd] = useState(false);
  useEffect(() => {
    const rows = Array.from({ length: 100_000 }, (_, number) => ({
      id: String(number), number, title: (number % 2 ? "Odd " : "Even ") + number,
    }));
    void createCollection(rows, { key: "id", searchFields: ["title"] }).then(setData);
  }, []);
  useEffect(() => onNativeMessage("test", message => {
    if (message.command === "large") {
      const padding = "x".repeat(25_000);
      const rows = Array.from({ length: 4096 }, (_, number) => ({
        id: String(number), number, title: number % 64 ? "Small" : "Large " + number,
        padding: number % 64 ? "" : padding,
      }));
      void data?.close().then(() => createCollection(rows, { key: "id", searchFields: ["title"] }))
        .then(next => { setSearch("large"); setData(next); });
    }
    if (message.command === "open-end") setAtEnd(true);
    if (message.command === "append") void data?.upsert([{ id: "100000", title: "New", number: 100000 }]);
    if (message.command === "edit") void data?.upsert([{ id: "99999", title: "Changed", number: 99999 }]);
    if (message.command === "prune") {
      void data?.remove([
        ...Array.from({ length: 200 }, (_, i) => String(800 + i)),
        ...Array.from({ length: 80 }, (_, i) => String(1005 + i)),
      ]);
    }
    if (message.command === "remove") void data?.remove(["1", "2"]);
    if (message.command === "even") setSearch("EVEN");
    if (message.command === "odd") setSearch("odd");
    if (message.command === "empty") setSearch("missing");
  }), [data]);
  return <Screen title="Catalogue">
    {data && <CollectionList key={atEnd ? "end" : "start"} initialPosition={atEnd ? "end" : "start"}
      followEnd={atEnd} collection={data} search={search} sort={search ? "number" : undefined}
      descending={!!search} gap={24} renderItem={(item, index) => {
        rendered++;
        return <Stack onPress={() => __inkPost(JSON.stringify({ type: "selected", key: item.id, index, rendered }))}>
          <Text>{item.title} at {index}</Text>
          {item.number >= 99985 && <Text>More detail</Text>}
        </Stack>;
      }} />}
  </Screen>;
}
