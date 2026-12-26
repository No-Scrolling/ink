import { notifications } from "@ink/notifications";
import { Button, Field, Screen, Text, useAction } from "ink";

export default function Alert() {
  const dismiss = useAction(() => notifications.cancel("example-alert"));

  return (
    <Screen title="Alert">
      <Text>{dismiss.status === "success" ? "Dismissed" : "Time is up"}</Text>
      <Button onPress={() => dismiss.run()}>Dismiss</Button>
      {dismiss.status === "error" && <Field label="Error">{dismiss.error.message}</Field>}
    </Screen>
  );
}
