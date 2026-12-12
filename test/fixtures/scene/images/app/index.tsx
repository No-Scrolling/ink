import { useEffect, useState } from "react";
import { onNativeMessage } from "ink/native";
import { Image, List, Row, Screen, Text, navigate } from "ink";

// The first image fills the viewport; the rest sit below it, inside the scroll overscan.
export default function App() {
  const [mode, setMode] = useState("show");
  useEffect(() => onNativeMessage("test", message => {
    if (message.command === "tabs") navigate("/saved");
    else setMode(String(message.command));
  }), []);
  if (mode === "gallery") {
    const items = Array.from({ length: 48 }, (_, id) => ({ id: String(id), src: `https://example.com/cover-${id}.png` }));
    return <Screen title="Gallery">
      <List items={items} keyExtractor={item => item.id} gap={8}
        renderItem={item => <Image src={item.src} width={200} height={200} />} />
    </Screen>;
  }
  if (mode === "albums") {
    const items = Array.from({ length: 24 }, (_, id) => ({ id: String(id), src: `https://example.com/album-${id}.png` }));
    return <Screen title="Albums">
      <List items={items} keyExtractor={item => item.id} gap={8}
        renderItem={item => <Row title={`Album ${item.id}`} subtitle="Artist" image={item.src} />} />
    </Screen>;
  }
  if (mode === "library") return <Screen title="Library">
    <Row title="Album" image="https://example.com/album.png" />
    <Image loading="progressive" src="https://example.com/badge.png" width={24} height={24} />
  </Screen>;
  if (mode === "thumbnail" || mode === "required" || mode === "alone") {
    return <Screen title="Profile">
      <Image src="https://example.com/profile.png" width={48} height={48}
        loading={mode === "required" ? "blocking" : undefined} />
      {mode !== "alone" && <Text>Listener</Text>}
    </Screen>;
  }
  if (mode !== "show") return <Screen title="Hidden" />;
  return (
    <Screen title="Images">
      <Image src="https://example.com/visible.png" width={300} height={400} />
      {["below-1", "below-2", "below-3"].map((name) => (
        <Image key={name} src={`https://example.com/${name}.png`} width={300} height={100} />
      ))}
    </Screen>
  );
}
