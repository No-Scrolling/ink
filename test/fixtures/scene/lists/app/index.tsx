import { useEffect, useLayoutEffect, useRef, useState } from "react";
import { List, Screen, Text } from "ink";
import { onNativeMessage } from "ink/native";

declare const __inkPost: (source: string) => void;
type Item = { id: string; label: string };
const rows = Array.from({ length: 2000 }, (_, index) => ({
  id: String(index),
  label: `Item ${index}`,
}));
const movedItem = rows[20];
const moveIndex = 10;

function reinsertMovedItem(items: readonly Item[]) {
  return [...items.slice(0, moveIndex), movedItem, ...items.slice(moveIndex)];
}

export default function App() {
  const [items, setItems] = useState<readonly Item[]>(rows);
  const [prefix, setPrefix] = useState("A");
  const moving = useRef(false);
  useLayoutEffect(() => {
    if (!moving.current || items.includes(movedItem)) return;
    moving.current = false;
    setItems(reinsertMovedItem(items));
  }, [items]);
  useEffect(
    () =>
      onNativeMessage("test", (message) => {
        if (message.command === "append-bulk") {
          const suffix = "x".repeat(600);
          setItems([...rows, ...rows.map(item => ({
            id: "extra-" + item.id, label: Number(item.id) >= 1900 ? "Extra " + item.id : suffix,
          }))]);
        }
        if (message.command === "bulk") {
          const suffix = "x".repeat(550);
          setItems(rows.map(item => ({ ...item, label: "Bulk " + item.id + (item.id === "0" || item.id === "1999" ? "" : " " + suffix) })));
        }
        if (message.command === "prefix") setPrefix(String(message.value));
        if (message.command === "prepend")
          setItems((previous) => [{ id: "new", label: "New item" }, ...previous]);
        if (message.command === "slide")
          setItems([{ id: "new", label: "New item" }, ...rows.slice(0, -1)]);
        if (message.command === "rotate")
          setItems([...rows.slice(1), { id: "new", label: "New item" }]);
        if (message.command === "slide-with-rename")
          setItems([{ id: "new", label: "New item" }, ...rows.slice(0, -1).map((item) =>
            item.id === "1" ? { ...item, label: "Renamed" } : item)]);
        if (message.command === "slide-with-duplicate")
          setItems([{ id: "1", label: "Duplicate item" }, ...rows.slice(0, -1)]);
        if (message.command === "restore") setItems(rows);
        if (message.command === "insert")
          setItems((previous) => [...previous.slice(0, 1000), { id: "middle", label: "Middle item" }, ...previous.slice(1000)]);
        if (message.command === "reverse") setItems((previous) => [...previous].reverse());
        if (message.command === "move" || message.command === "move-batched") {
          const batched = message.command === "move-batched";
          moving.current = batched;
          setItems((previous) => {
            const rest = previous.filter((item) => item !== movedItem);
            return batched ? rest : reinsertMovedItem(rest);
          });
        }
        if (message.command === "remove")
          setItems((previous) => previous.filter((item) => item.id !== message.key));
        if (message.command === "empty") setItems([]);
        if (message.command === "rename")
          setItems((previous) =>
            previous.map((item) =>
              item.id === message.key ? { ...item, label: String(message.value) } : item,
            ),
          );
        if (message.command === "proxy")
          setItems([
            new Proxy(
              { id: "proxy", label: "Proxy item" },
              {
                get(target, key, receiver) {
                  return Reflect.get(target, key, receiver);
                },
              },
            ),
          ]);
      }),
    [],
  );
  return (
    <Screen title="List fixture">
      <List
        items={items}
        gap={8}
        keyExtractor={(item) => item.id}
        renderItem={(item, index) => (
          <Text
            onPress={() =>
              __inkPost(
                JSON.stringify({ type: "selected", key: item.id, index, prefix, label: item.label }),
              )
            }
          >
            {prefix}: {item.label}
          </Text>
        )}
      />
    </Screen>
  );
}
