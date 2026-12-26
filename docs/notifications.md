---
title: "Notifications"
description: "Local reminders and routes back into the app."
---

Use `@ink/notifications` to show a notification or schedule a local reminder. Tapping it can open a screen in your app.

## Permissions

| Permission | Required for |
| --- | --- |
| `notifications` | Showing notifications and scheduling reminders. |

```ts
import { lightos } from "@ink/lightos";

const permission = await lightos.requestPermission("notifications");
```

Use `lightos.getPermission("notifications")` to check without a prompt. See [Request a permission](/permissions-guide) for the returned statuses.

Ink checks and requests notification access through LightOS on hosts with Light SDK server 0.2.4 or later. Older hosts, including server 0.1.1, and devices without LightOS use Android.

## Show a notification

```ts
import { notifications } from "@ink/notifications";

await notifications.show({
  id: `download-${downloadId}`,
  title: "Download complete",
  body: "Your episode is ready offline",
  href: "/downloads",
  data: JSON.stringify({ downloadId }),
});
```

Reuse an `id` to update or replace a notification. `href` names a registered screen; `data` is a string.

## Schedule a reminder

Schedule a reminder for ten minutes from now:

```ts
import { notifications } from "@ink/notifications";

await notifications.schedule({
  id: "tea",
  at: Date.now() + 10 * 60 * 1_000,
  title: "Tea is ready",
  body: "Your timer has finished",
});
```

`at` is a timestamp in milliseconds. Delivery time is approximate by default. Add `exact: true` to deliver on time. Exact reminders need no further permission.

### Cancel a reminder

```ts
await notifications.cancel("tea");
```

## Alerts

An alert opens a screen of your app when its time arrives, including over the lock screen. Use alerts for alarms and timers that the user must respond to. Add `alert: true` and the `href` to open:

```ts
await notifications.schedule({
  id: "wake-up",
  at: alarm.getTime(),
  title: "Wake up",
  body: "07:00",
  href: "/alarm",
  alert: true,
});
```

Alerts are always exact and need only notification access. Each `id` is a separate alert.

An alert stays until you cancel it. Until then, LightOS returns to your app each time the screen turns off, and a restart shows the alert again. Cancel it from the screen that it opens, or schedule the same `id` again to snooze it. Call `back()` afterwards to leave the screen:

<div className="pattern-example">
<div>

```tsx app/alarm.tsx
import { notifications } from "@ink/notifications";
import { Screen, Text, back, useAction } from "ink";

export default function Alarm() {
  const snooze = useAction(async () => {
    await notifications.schedule({
      id: "wake-up",
      at: Date.now() + 9 * 60 * 1_000,
      title: "Wake up",
      body: "Snoozed",
      href: "/alarm",
      alert: true,
    });
    back();
  });
  const stop = useAction(async () => {
    await notifications.cancel("wake-up");
    back();
  });

  return (
    <Screen centered back={false} footerActions={[
      { label: "Snooze", onPress: () => snooze.run() },
      { label: "Stop", onPress: () => stop.run() },
    ]}>
      <Text size={48}>Wake up</Text>
      {snooze.status === "error" && <Text size={18}>{snooze.error.message}</Text>}
      {stop.status === "error" && <Text size={18}>{stop.error.message}</Text>}
    </Screen>
  );
}
```

</div>
<div className="pattern-preview">
<img src="/images/patterns/notification-alarm.png" alt="An alarm with large Snooze and Stop actions and no Back button." width="1080" height="1240" />
</div>
</div>

While an alert is active, the user can use your app without unlocking the phone. Set `back={false}` to prevent them from going back to the rest of your app. Opening an alert does not send a tap to `useNotificationTap()`.

Ink plays no sound for an alert. An alarm clock plays its own from the opened screen, with [`usePlayer({ usage: "alarm" })`](/audio).

Alerts require a LightOS version that supports them (Light SDK 0.4). Elsewhere, an alert is an ordinary silent notification, which opens the screen when tapped.

## Handle notification taps

`useNotificationTap()` provides the tapped ID and data. Call `consume()` to clear the tap. Validate the data and load saved records when a notification starts the app.

### Pass screen parameters

For an app with a `/departures` screen:

```ts
await notifications.show({
  id: "departure-station-7",
  title: "Bus arriving",
  body: "Your bus arrives in five minutes",
  href: { path: "/departures", params: { stopId: "station-7" } },
});
```

Read parameters with `useRouteParams()` after a tap, including when the app starts from closed.

Parameters must be JSON values totalling at most 8 KiB. The complete notification request is limited to 12 KiB. `data` is a separate string payload.

Handle duplicate taps and records that have since been deleted. Update reminders when events or time zones change.

## Push notifications

Use [`@ink/lightos/push`](/light-sdk#push-notifications) for remote push notifications. LightOS does not deliver push bodies: your server queues version-1 event envelopes, then sends a wake-up signal to the registered endpoint. Ink fetches events from your server inbox, displays or clears notifications and acknowledges the deliveries.

Register your subscription server URL. Ink fetches and acknowledges deliveries automatically. Use encryption for private content. See the [inbox GET and acknowledgement contract](/light-sdk#retrieve-notifications-after-a-wake-up), [show and clear event format](/light-sdk#send-a-notification), and [encrypted `ink1.` envelopes](/light-sdk#encrypted-notifications).

A force-stopped app receives no pushes until you open it again, including after `adb shell am force-stop`.

### Private content

Notification content can be visible outside the app. Offer limited previews for private messages. LightOS may restrict how notifications and actions appear.
