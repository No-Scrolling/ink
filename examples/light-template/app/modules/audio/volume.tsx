import { useDeviceVolume } from "@ink/audio/volume";
import { Button, Field, Screen, useAction } from "ink";

export default function Volume() {
  const { volume, setVolume } = useDeviceVolume();
  const change = useAction(setVolume);
  const step = (by: number) => change.run(Math.min(1, Math.max(0, (volume ?? 0) + by)));
  return (
    <Screen title="Volume">
      <Field label="Device volume">
        {volume === null ? "Reading" : `${Math.round(volume * 100)}%`}
      </Field>
      <Button onPress={() => step(0.1)} disabled={volume === null}>
        Louder
      </Button>
      <Button onPress={() => step(-0.1)} disabled={volume === null}>
        Quieter
      </Button>
      {change.status === "error" && <Field label="Error">{change.error.message}</Field>}
    </Screen>
  );
}
