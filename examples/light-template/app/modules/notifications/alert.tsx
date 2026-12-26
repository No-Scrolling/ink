import { notifications } from "@ink/notifications";
import { Screen, Text, back, useAction } from "ink";

export default function Alert() {
  const dismiss = useAction(async () => {
    await notifications.cancel("example-alert");
    back();
  });
  const snooze = useAction(async () => {
    await notifications.schedule({
      id: "example-alert",
      title: "Ink alert",
      body: "Dismiss this alert in the app.",
      at: Date.now() + 15_000,
      href: "/modules/notifications/alert",
      alert: true,
    });
    back();
  });
  const error =
    dismiss.status === "error"
      ? dismiss.error
      : snooze.status === "error"
        ? snooze.error
        : undefined;

  return (
    <Screen
      centered
      back={false}
      footerActions={[
        { label: "Snooze", onPress: () => snooze.run() },
        { label: "Dismiss", onPress: () => dismiss.run() },
      ]}
    >
      <Text size={48}>Time is up</Text>
      {error && <Text size={18}>{error.message}</Text>}
    </Screen>
  );
}
