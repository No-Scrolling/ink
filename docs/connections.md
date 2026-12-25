---
title: "Persistent connections"
description: "Keep a WebSocket connection open across screens and in the background."
---

Use `@ink/network/connections` to keep a WebSocket connection open while your app runs, including when no screen is open. Ink owns the socket on Android, reconnects after failures and runs your handlers in a separate JavaScript runtime.

## Define a connection

Define the connection in a module that your [background entry](/background) imports:

```ts
// connections.ts
import { defineConnection } from "@ink/network/connections";
import { notifications } from "@ink/notifications/commands";
import { secureStore } from "@ink/secure-store";
import { inbox } from "./inbox";

type ServerEvent = { type: "message"; id: string; from: string; text: string };
type ClientCommand = { type: "subscribe"; cursor: string | null };

export const messages = defineConnection({
  id: "messages",
  async connect() {
    const token = await secureStore.get("token");
    if (!token) return null;
    return { url: "wss://chat.example.com/events", headers: { Authorization: `Bearer ${token}` } };
  },
  encode: (command: ClientCommand) => JSON.stringify(command),
  decode: (frame): ServerEvent => decodeServerEvent(JSON.parse(String(frame))),
  async onOpen({ send }) {
    await send({ type: "subscribe", cursor: (await inbox.get()).cursor });
  },
  async onMessage({ data }) {
    await inbox.update(state => addMessage(state, data));
    await notifications.show({ id: data.id, title: data.from, body: data.text });
  },
});
```

`inbox` is a [Store](/store). `decodeServerEvent` validates server data and `addMessage` updates your saved state.

Import the definition in the background entry:

```ts
// workers.ts
import "./connections";
```

Register the entry in `ink.toml`:

```toml
[background]
entry = "./workers.ts"
```

Ink packages the connection service when the app uses `@ink/network/connections`. Without a background entry, `start()` rejects.

## Start and stop a connection

Import the definition into your app and start it:

```ts
import { messages } from "./connections";

await messages.start();
```

`start()` saves that the connection should stay open and returns before it opens. Calling it again has no effect. When Android stops the process, Ink restores started connections the next time your app opens, or earlier with a [foreground service](#keep-running-in-the-background).

`stop()` closes the socket, discards messages that handlers have not processed and forgets the saved intent. It does not run `onClose`.

`reconnect()` closes the current socket and connects again immediately, without a retry delay. Use it after signing in again, or to leave the `suspended` status. It rejects if the connection is not started.

## Choose where to connect

Give a fixed `url`, or a `connect` function that returns the URL, headers and subprotocols. Ink runs `connect` in the handler runtime before every attempt, with the number of failed attempts and a cancellation signal.

Return `null` to suspend the connection, such as when the user has signed out. Ink waits until you call `reconnect()`. An exception counts as a failed attempt and Ink retries.

Connections require `wss://`. Unencrypted `ws://` is limited to loopback hosts in debug builds or with [`allow_cleartext`](/network). Ink sets the WebSocket handshake headers, including `Sec-WebSocket-*`, `Connection`, `Upgrade` and `Host`.

## Send messages

```ts
await messages.send({ type: "subscribe", cursor: null });
```

Handlers can use the `send` in their context. `encode` converts a message into a string, `ArrayBuffer` or typed array. Strings are sent as text frames. Without `encode`, `send` accepts those types directly.

`send` resolves when the message is queued on the socket. It rejects with a `NativeError` of kind `unavailable` when the connection is not open, and of kind `busy` when 512 KiB is already waiting to be sent. Ink does not keep or resend messages. Save outgoing changes and send them again from `onOpen` until your server confirms them.

## Receive messages

Handlers run one at a time, in the order Ink received them. A text frame arrives as a string and a binary frame as a `Uint8Array`. Use `decode` to validate and convert frames; its return type sets the type of `data`.

| Handler | Runs when |
| --- | --- |
| `onOpen({ protocol, send, signal })` | The socket opens, before its messages. |
| `onMessage({ data, send, signal })` | A message arrives. Required. |
| `onClose({ code, reason, error })` | An open socket closes, after its messages. |

Each handler has 60 seconds to finish. Ink then aborts its `signal`, records an error and continues with the next message. If a handler or `decode` throws, Ink logs and records the error, and continues with the next message.

### Share data with screens

Handlers run in their own runtime, separate from your screens. Save results in a [Store](/store); subscribed screens update when a handler changes it. Handlers can use the same APIs as [background tasks](/background#limits-and-available-apis), including [Secure storage](/secure-store), [Encryption](/crypto) and notifications from `@ink/notifications/commands`.

All connections share one handler runtime. Ink starts it with the first started connection and stops it when the last one stops. While no messages arrive, the runtime and the socket wait without polling.

### Queue limits

Up to 256 messages or 4 MiB can wait for handlers. If handlers fall behind beyond that, Ink keeps the messages it has queued, closes the socket and reconnects. Messages larger than 256 KiB close the connection.

Messages that have arrived but not been handled are lost if the connection stops or the process ends. Use message IDs or a server cursor to fetch missed messages after reconnecting, and handle repeated messages.

## Show the connection status

```tsx
import { Screen, Text, useSnapshot } from "ink";
import { messages } from "./connections";

export default function Status() {
  const snapshot = useSnapshot(messages);
  if (snapshot.status !== "ready") return <Screen title="Status"><Text>Loading</Text></Screen>;
  return <Screen title="Status"><Text>{snapshot.data.status}</Text></Screen>;
}
```

Use `await messages.get()` outside React.

| Status | Meaning |
| --- | --- |
| `stopped` | Not started, or stopped. |
| `connecting` | Running `connect` or opening the socket. |
| `open` | Open and receiving messages. |
| `retrying` | Waiting until `retryAt` to try again. |
| `offline` | Waiting for a network. |
| `suspended` | `connect` returned `null`, or the background entry does not define the connection. |

The state also includes `attempt`, the times `changedAt`, `openedAt`, `closedAt` and `lastMessageAt`, and `foreground`, which is `true` while the foreground service runs for the connection. `lastMessageAt` updates in the snapshot at most once per second.

`error` describes the latest problem, or is `null`. Opening the socket clears it.

| Error kind | Cause |
| --- | --- |
| `network` | The connection failed, timed out or lost its network. |
| `handshake` | The server rejected the upgrade; `code` is the HTTP status. |
| `closed` | The server closed the socket; `code` is the close code. |
| `connect` | `connect` threw or returned an invalid target. |
| `handler` | A handler or `decode` failed, or the handler runtime stopped. |
| `queue` | Handlers fell behind and Ink reconnected. |
| `foreground` | The foreground service could not start. |

## Reconnection

After a failure or a closed socket, Ink retries with exponential backoff and random jitter. The first retry waits 0.5–1 seconds, and the delay doubles up to 2.5–5 minutes. The delay resets once a connection stays open for 30 seconds, or when the network changes.

Ink watches the default network. Without a usable network, the connection waits in `offline` instead of retrying. When the default network changes, such as from Wi-Fi to mobile data, Ink closes the old socket and connects on the new network. Each attempt resolves the host name on that network.

By default, Ink sends a WebSocket ping every 60 seconds. To change the interval, return `pingIntervalMs` from `connect`. Use a whole number of milliseconds between 1,000 and 2,147,483,647. Choose an interval shorter than the idle timeout of your server and any proxies. If the server does not reply before the next ping, Ink closes the socket and reconnects.

Retry delays do not advance while the device is asleep.

## Keep running in the background

Add `foreground` to keep the connection running in a foreground service, with an ongoing notification:

```ts
export const messages = defineConnection({
  id: "messages",
  foreground: { title: "Messages", text: "Receiving new messages" },
  // ...
});
```

Ink shows one notification while any connection with `foreground` is started, using the first connection's title and text. Tapping it opens your app. Titles take 1–64 characters and text up to 240.

| Permission | Required for |
| --- | --- |
| `notifications` | Showing the ongoing notification. Without it, the service still runs and the notification is hidden. |

Request notification access with [`lightos.requestPermission("notifications")`](/notifications#permissions). Ink also declares Android's foreground service, special-use service type and boot permissions. It adds them when a definition includes `foreground`, or is not an object literal.

Start foreground connections while your app is on screen. Android does not allow apps to start a foreground service from the background, so `start()` from a background task records a `foreground` error and the connection runs without the service.

## Android limitations

Android does not guarantee that a connection stays open.

- **Without a foreground service**, the connection only receives messages while Android runs your app's process. After you leave the app, Android can pause the process within seconds and stop it later.
- **With a foreground service**, Android can still stop the process when memory is low. It usually restarts the service, which reconnects, but this can take time and does not always happen.
- **Doze** can suspend network access while the device is idle, including for connections in a foreground service. The connection shows `offline` or `retrying` and reconnects when Android allows network access again.
- **App Standby** limits network access for apps the user has not used recently, unless a foreground service is running.
- **Battery restrictions** set by the user can prevent the foreground service from starting or keep it from running.
- **Force stop** from settings ends the connection and the service. Android does not restart them until the user opens your app.
- **After a reboot or app update**, Ink restarts foreground connections. Other connections start when your app opens.

Use [LightOS push](/light-sdk#background-push-tasks) or [background tasks](/background) for work that must happen when the connection is not open.

## Limits

| Resource | Limit |
| --- | --- |
| Message size | 256 KiB |
| Outgoing queue | 512 KiB |
| Messages waiting for handlers | 256 messages or 4 MiB |
| Handler duration | 60 seconds per message |
| Connection ID | 1–128 letters, digits, `.`, `_` or `-`, starting with a letter or digit |
