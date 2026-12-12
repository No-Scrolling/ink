import { useEffect, useRef, useState } from "react";
import { LiveText, Screen, Text, useLiveValue } from "ink";
import { onNativeMessage } from "ink/native";

export default function App() {
  const value = useLiveValue(7);
  const [shown, show] = useState(true);
  const renders = useRef(0);
  useEffect(() => onNativeMessage("test", message => {
    if (message.command === "change") value.set(-42);
    if (message.command === "hide") show(false);
    if (message.command === "show") show(true);
  }), [value]);
  return <Screen title="Live">
    <Text>Renders {++renders.current}</Text>
    <Text width={120} size={shown ? 20 : 18.5} maxLines={1} tabularNumbers={shown} align={shown ? undefined : "end"}>
      {shown ? "12:03" : "Later"}
    </Text>
    <LiveText value={value} prefix="Current " />
    {shown && <LiveText value={value} suffix=" tracks" />}
  </Screen>;
}
