import { createElement, useEffect, useState } from "react";
import { Canvas, CanvasPath, Text } from "ink";
import { onNativeMessage } from "ink/native";

type Point = [number, number];
const initial: Point[] = [[24, 32], [120, 32]];
const replacement: Point[] = [[24, 80], [120, 80]];

export default function App() {
  const [points, setPoints] = useState(initial);
  const [stroke, setStroke] = useState<string | undefined>("#ff0000");
  const [width, setWidth] = useState<number | undefined>(8);
  const [visible, setVisible] = useState(true);
  const [label, setLabel] = useState("initial");
  const [scrollToEnd, setScrollToEnd] = useState(0);
  useEffect(() => onNativeMessage("test", message => {
    switch (message.command) {
      case "same": setLabel("same"); break;
      case "rounding":
        initial[1][1] = 32.0000001;
        setLabel("rounding");
        break;
      case "stroke": setStroke(String(message.value ?? "#00ff00")); break;
      case "reset": setStroke(undefined); setWidth(undefined); break;
      case "replace": setPoints(replacement); break;
      case "mutate":
        initial[1][1] = 80;
        setStroke("#00ff00");
        break;
      case "invalid-width":
      case "invalid-width-scroll":
        setPoints([[24, 60], [120, 60]]);
        setStroke("#0000ff");
        setWidth(-1);
        setLabel("Pending path");
        if (message.command === "invalid-width-scroll") setScrollToEnd(count => count + 1);
        break;
      case "repair-width": setWidth(12); break;
      case "nan-width": setWidth(NaN); break;
      case "infinite-width": setWidth(Infinity); break;
      case "remove": setVisible(false); break;
      case "large-integers":
        setPoints(Array.from({ length: 140_000 }, (_, index): Point => [index % 100, index % 100]));
        break;
      case "generate":
        setPoints(Array.from({ length: Number(message.value) / 2 }, (_, index): Point =>
          [(index % 300) * 0.31415926, ((index + 43) % 300) * 0.31415926]));
        break;
    }
  }), []);
  return createElement("Screen", { immersive: true, scrollToEnd },
    <Canvas width={160} height={120}>
      {visible && <CanvasPath points={points} stroke={stroke} strokeWidth={width} />}
    </Canvas>,
    <Text>{label}</Text>,
    <Canvas width={160} height={1600} />,
    <Text>Bottom sentinel</Text>,
  );
}
