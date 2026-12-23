import { Fragment, useEffect, useState, type ReactNode } from "react";
import { Screen, Stack, Text } from "ink";
import { onNativeMessage } from "ink/native";

declare const __inkPost: (source: string) => void;
type Tree = {
  id: string; kind: "stack" | "text" | "extra" | "hidden"; label: string; press: boolean;
  gap?: number; size?: number; weight?: "light" | "regular"; align?: "start" | "center" | "end"; lines?: number; children: Tree[];
};

// One place makes most elements, so that their properties come in one order; "extra" ones have a few more at times.
function Part({ part, step }: { part: Tree; step: number }): ReactNode {
  const press = part.press ? () => __inkPost(JSON.stringify({ type: "selected", id: part.id, step })) : undefined;
  if (part.kind === "hidden") return null;
  if (part.kind === "text")
    return <Text size={part.size} weight={part.weight} align={part.align} maxLines={part.lines} onPress={press}>{part.label}</Text>;
  if (part.kind === "extra") {
    const { size, weight } = part;
    const some = { ...(size && { size }), ...(weight && { weight }), ...(press && { onPress: press }) } as { onPress: () => void };
    return <Text {...some}>{part.label}{part.children.length}</Text>;
  }
  return <Stack gap={part.gap} align={part.align} onPress={press}>{part.children.map(child => <Part key={child.id} part={child} step={step} />)}</Stack>;
}

export default function App() {
  const [shown, setShown] = useState<{ part?: Tree; step: number; fresh: number }>({ step: 0, fresh: 0 });
  useEffect(() => onNativeMessage("test", message => {
    if (message.command === "show") setShown(({ fresh }) => ({ part: message.part as Tree, step: Number(message.step), fresh }));
    if (message.command === "again") setShown(shown => ({ ...shown, fresh: shown.fresh + 1 }));
  }), []);
  return (
    <Screen title="Updates">
      <Text>{`Step ${shown.step} fresh ${shown.fresh}`}</Text>
      <Fragment key={shown.fresh}>{shown.part && <Part part={shown.part} step={shown.step} />}</Fragment>
    </Screen>
  );
}
