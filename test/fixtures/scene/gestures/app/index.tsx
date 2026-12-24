import { useEffect, useState } from "react";
import { Canvas, Rectangle, Stack, Text } from "ink";
import { onNativeMessage } from "ink/native";

// An overlay-style root: a Stack that fills the window, with no Screen.
export default function App() {
  const [log, setLog] = useState<string[]>([]);
  const add = (entry: string) => setLog(entries => [...entries, entry]);
  const [count, setCount] = useState(0);
  useEffect(() => onNativeMessage("test", message => { if (message.command === "count") setCount(count => count + 1); }), []);
  return (
    <Stack justify="center" align="center" gap={20}
      onPress={() => add("press")} onDoubleTap={() => add("double")} onSwipe={direction => add(`swipe ${direction}`)}>
      <Text>{`Log: ${log.join(", ")}`}</Text>
      <Text onDoubleTap={() => add("text double")}>Double tap text</Text>
      <Text onPress={() => add("both press")} onDoubleTap={() => add("both double")}>Press or double tap</Text>
      <Text onLongPress={() => add(`held ${count}`)} onDoubleTap={() => add(`tapped ${count}`)} onSwipe={direction => add(`swiped ${direction} ${count}`)}>
        {`Count ${count}`}
      </Text>
      <Canvas width={200} height={100}>
        <Rectangle x={0} y={0} width={200} height={100} fill="#404040" onSwipe={direction => add(`rectangle ${direction}`)} />
      </Canvas>
    </Stack>
  );
}
