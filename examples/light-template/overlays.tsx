import { useEffect, useState } from "react";
import { Stack, Text } from "ink";
import { defineOverlay } from "@ink/overlays";

function MessageOverlay({ message }: { message: string }) {
  const [taps, setTaps] = useState(0);
  return (
    <Stack justify="center" align="center" gap={12}>
      <Text>{message}</Text>
      <Stack axis="horizontal" gap={32}>
        <Text onPress={() => setTaps((count) => count + 1)}>{`Tapped ${taps}`}</Text>
        <Text onPress={() => void messageOverlay.hide()}>Close</Text>
      </Stack>
    </Stack>
  );
}

export const messageOverlay = defineOverlay({ id: "template.message", component: MessageOverlay });

function clock() {
  const now = new Date();
  return `${now.getHours()}:${String(now.getMinutes()).padStart(2, "0")}`;
}

// A Stack at the root fills the window, so its gestures work anywhere on the screen.
function LockOverlay({ title }: { title: string }) {
  const [time, setTime] = useState(clock);
  const [gesture, setGesture] = useState("Swipe up to close");
  useEffect(() => {
    const timer = setInterval(() => setTime(clock()), 1000);
    return () => clearInterval(timer);
  }, []);
  return (
    <Stack
      justify="center"
      align="center"
      gap={16}
      onSwipe={(direction) => {
        if (direction === "up") void lockOverlay.hide();
        else setGesture(`Swiped ${direction}`);
      }}
      onDoubleTap={() => setGesture("Double tapped")}
    >
      <Text size={96} tabularNumbers>
        {time}
      </Text>
      <Text>{title}</Text>
      <Text size={20}>{gesture}</Text>
    </Stack>
  );
}

export const lockOverlay = defineOverlay({ id: "template.lock", component: LockOverlay });
