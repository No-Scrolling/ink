import { usePlayer } from "@ink/audio";
import { Button, Field, Screen, useAction } from "ink";

const station = {
  id: "radio-paradise",
  src: "https://stream.radioparadise.com/mp3-128",
  title: "Radio Paradise",
};

export default function Radio() {
  const player = usePlayer({ session: "radio", mode: "detached" });
  const { state } = player;
  const toggle = useAction(async () => {
    if (!state.current) await player.setQueue([station]);
    await player.toggle();
  });
  const volume = useAction(player.setVolume);
  const error = state.error ?? (toggle.status === "error" ? toggle.error : null);
  return (
    <Screen title="Radio">
      <Field label={station.title}>{state.streamTitle ?? "No title"}</Field>
      <Button onPress={() => toggle.run()} disabled={!state.ready}>
        {state.playWhenReady ? "Pause" : "Play"}
      </Button>
      <Button onPress={() => volume.run(state.volume === 1 ? 0.3 : 1)} disabled={!state.ready}>
        {state.volume === 1 ? "Lower volume" : "Full volume"}
      </Button>
      {error && <Field label="Error">{error.message}</Field>}
    </Screen>
  );
}
