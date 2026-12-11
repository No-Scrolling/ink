import { useEffect, useRef, useState } from "react";
import { createCollection, Screen, TextInput, type Collection } from "ink";
import { onNativeMessage } from "ink/native";
import { boot, post, row } from "./data";
import { JourneyRows } from "./ui";

type LocalItem = ReturnType<typeof row> & { place: string; artist: string };
function makeCatalogue(): LocalItem[] {
  return Array.from({ length: boot.count ?? 5000 }, (_, index) => ({
    ...row(`l${String(index).padStart(5, "0")}`),
    place: index % 2 === 0 ? "Station" : "Harbour", artist: index % 3 === 0 ? "Málaga" : "Zürich",
  }));
}
export function Local() {
  const [catalogue] = useState(makeCatalogue);
  const [query, setQuery] = useState("");
  const [enabled, setEnabled] = useState(false);
  // Keep this ordinary application spelling: the compiler must recognise the joined-field filter.
  const items = enabled ? catalogue.filter(item =>
    [item.place, item.artist].join(" ").toLowerCase().includes(query.toLowerCase()))
    .map(item => ({ ...item, subtitle: `Local ${query}` })) : [row("lseed0", "Local initial")];
  useEffect(() => onNativeMessage("benchmark", message => {
    if (message.command === "report") post({ type: "observed", query, ids: items.map(item => item.id) });
  }), [query, items]);
  return <Screen title="Local catalogue" wide>
    <TextInput value={query} onChange={value => { setEnabled(true); setQuery(value); }} autoFocus placeholder="Search local catalogue" />
    <JourneyRows items={items} />
  </Screen>;
}

export function PagedSearch() {
  const [catalogue] = useState(makeCatalogue);
  const [items, setItems] = useState([row("lseed0", "Initial")]);
  const [query, setQuery] = useState("");
  const data = useRef<Collection<LocalItem> | undefined>(undefined);
  useEffect(() => onNativeMessage("benchmark", async message => {
    if (message.command !== "load") return;
    data.current = await createCollection(catalogue, { key: "id", searchFields: ["place", "artist"] });
    post({ type: "loaded" });
  }), [catalogue]);
  async function search(value: string) {
    setQuery(value);
    if (!data.current) return;
    const { items, total } = await data.current.query({ search: value, sort: "id", descending: true, limit: 64 });
    setItems(items.map(item => ({ ...item, subtitle: `${value} ${total}` })));
  }
  return <Screen title="Paged catalogue" wide>
    <TextInput value={query} onChange={search} autoFocus placeholder="Search" />
    <JourneyRows items={items} />
  </Screen>;
}
