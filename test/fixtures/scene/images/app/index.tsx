import { useEffect, useState } from "react";
import { onNativeMessage } from "ink/native";
import { Image, Row, Screen } from "ink";

// The first image fills the viewport; the rest sit below it, inside the scroll overscan.
export default function App() {
  const [mode, setMode] = useState("show");
  useEffect(() => onNativeMessage("test", message => setMode(String(message.command))), []);
  if (mode === "library") return <Screen title="Library">
    <Row title="Album" image="https://example.com/album.png" />
    <Image loading="progressive" src="https://example.com/badge.png" width={24} height={24} />
  </Screen>;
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
