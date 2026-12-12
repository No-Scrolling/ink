import { useEffect, useRef, useState } from "react";
import { live, LiveButton, LiveText, Screen, Text, useLiveValue } from "ink";
import { onNativeMessage } from "ink/native";

export default function App() {
  const value = useLiveValue(7);
  const duration = useLiveValue(125);
  const [shown, show] = useState(true);
  const renders = useRef(0);
  useEffect(() => onNativeMessage("test", message => {
    if (message.command === "shorten") duration.set(70);
    if (message.command === "seek") value.set(71);
    if (message.command === "large") duration.set(Number.MAX_SAFE_INTEGER);
    if (message.command === "change") value.set(-42);
    if (message.command === "hide") show(false);
    if (message.command === "show") show(true);
  }), [value, duration]);
  return <Screen title="Live">
    <LiveButton value={value} step={-2}>Back two</LiveButton>
    <LiveButton value={value} disabled>Disabled</LiveButton>
    <Text>Renders {++renders.current}</Text>
    <Text width={120} size={shown ? 20 : 18.5} maxLines={1} tabularNumbers={shown} align={shown ? undefined : "end"}>
      {shown ? "12:03" : "Later"}
    </Text>
    <LiveText value={value} prefix="Current " />
    <LiveText value={live.subtract(duration, value)} format="duration" prefix="Left " />
    <LiveText value={live.max(0, live.subtract(value, duration))} suffix=" over" />
    <LiveText value={live.add(duration, duration)} prefix="Double " />
    {shown && <LiveText value={value} suffix=" tracks" />}
  </Screen>;
}
