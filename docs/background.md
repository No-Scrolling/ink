---
title: "Background work"
description: "Schedule work to run after the app closes."
---

Use `@ink/background` to schedule work after the app closes.

## Define a task

Define tasks in a worker file, separate from your UI:

```ts
// workers.ts
import { defineTask } from "@ink/background";
import { drainOutbox } from "./messages";

export const syncMessages = defineTask({
  id: "messages.sync",
  decode: decodeAccountInput,
  async run({ input, signal }) {
    await drainOutbox(input.accountId, { signal });
    return { status: "success" };
  },
});
```

`decodeAccountInput` must validate `{ accountId: string }`, including input saved by older app versions. `drainOutbox` is your message-sending function.

Register the worker file in `ink.toml`:

```toml
[background]
entry = "./workers.ts"
```

## Schedule a task

Import the task into your app and enqueue it:

```ts
import { syncMessages } from "./workers";

await syncMessages.enqueue({ accountId }, {
  key: `messages.sync:${accountId}`,
  constraints: { network: "connected" },
});
```

Ink bundles the worker separately from the UI. Scheduling saves the task ID and JSON input, not a function or the screen’s state.

## How tasks run

Each run starts a fresh JavaScript runtime with decoded input and a cancellation signal. Open storage and account services inside the worker.

### Results and retries

Return `success`, `retry` with an optional delay, or `failed` with a reason. Uncaught exceptions are logged as failures; return `retry` for errors that should be tried again.

### Timing and duplicate runs

Android chooses when tasks run. Periodic tasks have a minimum interval of 15 minutes. Network and charging constraints do not guarantee a start time. A task can run more than once if the process stops before saving completion.

Scheduling the same `key` combines pending requests. If the task is already running, Ink keeps a follow-up run. The server must still handle repeated requests safely.

### Limits and available APIs

Workers run for up to two minutes and accept at most 8 KiB of encoded input. Retry delays set the earliest retry time, not a deadline.

Workers can use:

- `fetch`, including response streams and multipart uploads, and `WebSocket`.
- Store and task scheduling or state.
- [Tool Manager shared files](/tool-manager).
- Notification scheduling, cancellation and status.
- One-off location reads with permission already granted.

Import `"@ink/network"` in workers that use web globals. Workers do not inherit the foreground app’s imports.

For helpers shared with workers, import `resource` from `ink/resource`,
`notifications` from `@ink/notifications/commands`, and `decodePushDelivery` or
`setPushTask` from `@ink/lightos/push/delivery`. These entry points omit UI hooks.
The existing imports from `ink`, `@ink/notifications` and `@ink/lightos/push` remain available.

Permission prompts, UI controllers, camera, microphone and NFC are unavailable. Native calls have their own timeouts and are cancelled when the worker stops.

## Persist before scheduling

Save outgoing changes before scheduling a task. Recover any unscheduled changes when the app opens or a task runs: saving data and scheduling can fail separately.

Give each operation a stable ID so the server can recognise retries. Mark it complete only after the server confirms acceptance.

## Cancel a task

Cancel using the key passed when scheduling:

```ts
import { cancel } from "@ink/background";

await cancel(`messages.sync:${accountId}`);
```

Cancellation removes pending work and signals running work to stop. It cannot undo a completed server request.

## Observe tasks

Read scheduling information and the latest outcome for up to 256 task keys:

```ts
import { jobs } from "@ink/background";

const currentJobs = await jobs.get();
```

### Watch for changes

Use the shared source in a component. Ink starts observation when subscribed and cancels it when the last subscriber leaves:

```ts
import { jobs } from "@ink/background";
import { useSnapshot } from "ink";

const snapshot = useSnapshot(jobs);
```

The snapshot is `loading`, `ready` with job data, or `error`. For non-React consumers, `watchJobs({ signal })` remains available as an async iterable.

States are `queued`, `running`, `retrying`, `succeeded`, `failed` or `cancelled`. `scheduled` and `periodic` describe pending work, so a periodic task can be both successful and still scheduled.

Task history survives app restarts. Save your app’s progress and results in [Store](/store).

## Continuous work

Use [Audio](/audio) for playback and [Downloads](/downloads) for file transfers. A JavaScript loop cannot keep an app running in the background. [LightOS push](/light-sdk#background-push-tasks) can schedule a task; validate its payload and handle duplicate deliveries.

## Run a calculation while the app is open

Use `defineCompute` for a calculation that would interrupt typing or scrolling. Ink runs the calculation on a separate worker and cancels it when the app runtime closes. Use a scheduled task for work that must continue after the app closes.

Register the worker file in the `[background]` section of `ink.toml` as described in [Define a task](#define-a-task). Export the calculation from that file.

```ts
// workers.ts
import { defineCompute } from "@ink/background";

export const median = defineCompute("readings.median", (values: number[]) => {
  if (!values.length) throw new Error("Provide at least one reading");
  values.sort((a, b) => a - b);
  const middle = Math.floor(values.length / 2);
  return values.length % 2 ? values[middle] : (values[middle - 1] + values[middle]) / 2;
});
```

Import the calculation in your app. The following call returns `12`. Call `controller.abort()` to cancel a pending calculation.

```ts
import { median } from "./workers";

const controller = new AbortController();
const result = await median.run([12, 8, 31], {
  signal: controller.signal,
  timeoutMs: 5000,
});
```

Use `median.runLatest(values)` when a new input replaces a previous calculation. A superseded call resolves to `undefined`. Calls to `runLatest` on the same calculation share this behavior across screens. Use `run` for independent requests. Both methods accept `signal` and `timeoutMs`.

Each calculation starts a fresh JavaScript runtime. Pass JSON data as input and return JSON data. Keep each message under 1 MiB. Calculations cannot render screens or call Android services.

Ink runs one calculation at a time and queues up to four more. A full queue rejects the call with a retryable `busy` error. The default timeout is 30 seconds, including time in the queue.
