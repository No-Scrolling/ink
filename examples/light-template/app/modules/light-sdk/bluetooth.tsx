import { lightos } from "@ink/lightos";
import { Button, Field, Screen, Text, useAction } from "ink";

export default function Bluetooth() {
  const settings = useAction(lightos.openBluetoothSettings);
  return (
    <Screen title="Bluetooth">
      <Text>Open the LightOS Bluetooth settings to pair headphones or a speaker.</Text>
      <Button onPress={() => settings.run()}>Open Settings</Button>
      {settings.status === "error" && <Field label="Error">{settings.error.message}</Field>}
    </Screen>
  );
}
