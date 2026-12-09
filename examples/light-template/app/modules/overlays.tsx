import { useState } from "react";
import { overlays, type OverlayPosition } from "@ink/overlays";
import { Button, Field, Screen, Text, useAction, useSnapshot } from "ink";
import { lockOverlay, messageOverlay } from "../../overlays";

async function allow() {
  if (!(await overlays.isAllowed())) await overlays.requestPermission();
  if (!(await overlays.isAllowed()))
    throw new Error("Turn on Ink Template in Accessibility settings, then try again.");
}

export default function Overlays() {
  const state = useSnapshot(overlays);
  const [position, setPosition] = useState<OverlayPosition>("bottom");
  const [passThrough, setPassThrough] = useState(false);
  const [presses, setPresses] = useState(0);
  const message = useAction(async () => {
    await allow();
    await messageOverlay.show(
      { message: "Open another app to try it." },
      { height: 100, position, offset: 12, touchable: !passThrough },
    );
  });
  const move = useAction(async () => {
    const next = position === "bottom" ? "top" : "bottom";
    await messageOverlay.update(undefined, {
      height: 100,
      position: next,
      offset: 12,
      touchable: !passThrough,
    });
    setPosition(next);
  });
  const touches = useAction(async () => {
    await messageOverlay.update(undefined, { touchable: passThrough });
    setPassThrough((previous) => !previous);
  });
  const lock = useAction(async () => {
    await allow();
    await lockOverlay.show({ title: "Ink Template" }, { fullScreen: true });
  });
  const hide = useAction(async () => {
    await Promise.all([messageOverlay.hide(), lockOverlay.hide()]);
  });
  const error = [message, move, touches, lock, hide].find((action) => action.status === "error");

  return (
    <Screen title="Overlays">
      <Field label="Visible">
        {state.status === "ready" ? (state.data.id ?? "None") : state.status}
      </Field>
      <Button onPress={message.run}>Show message</Button>
      <Button onPress={move.run}>Move message to {position === "bottom" ? "top" : "bottom"}</Button>
      <Button onPress={touches.run}>
        {passThrough ? "Catch touches on message" : "Pass touches through message"}
      </Button>
      <Button onPress={() => setPresses((count) => count + 1)}>Pressed {presses} times</Button>
      <Button onPress={lock.run}>Show lock screen</Button>
      <Button onPress={hide.run}>Hide overlay</Button>
      {error?.status === "error" && <Text>{error.error.message}</Text>}
      {state.status === "error" && <Text>{state.error.message}</Text>}
    </Screen>
  );
}
