---
title: "Measure startup and reduce JavaScript work"
description: "Measure the initial layout, set build limits and update labels without rendering their React components again."
---

Run `ink analyse` from your app directory to measure how long Ink takes to start the runtime and lay out the initial screen on your computer.

```sh
ink analyse
ink analyse --samples 50 --json
```

Ink compiles the release entry in `.ink/analysis` and loads its assets into memory. It discards three warm-up runs, then starts a fresh runtime and layout engine for each sample. The default is 20 samples. The timer stops when the entry has run and Ink has applied the first screen update at 1080 × 1240.

The report includes the median and the 95th percentile (p95). At least 95% of the recorded launches finished within the p95 time. Compare runs on the same computer with the same build of the CLI.

The test does not start Android, answer platform requests, draw pixels or wait for the display. If your app shows a loading screen while it reads the library, the test measures the loading screen. If the app waits for a platform reply before creating any screen, the test times out after five seconds.

## Set limits in CI

```sh
ink analyse --json --samples 50 --max-bytes 200000 --max-p95-ms 5
```

The command exits with a non-zero status when it exceeds either limit. The JSON report lists each failure and includes raw times in nanoseconds. Choose limits from several runs on your CI machine.

`--max-bytes` applies to the packaged entry script. The report lists icons and the optional web runtime separately. Use the APK size to check download size.

## Update a label without rendering its owner

Use `useLiveValue` for a safe integer that changes independently of the surrounding screen. Call `set` to replace it from JavaScript. A `LiveButton` applies a signed step on the input thread, even when JavaScript is busy. The default step is 1.

```tsx
import { live, LiveButton, LiveText, useLiveValue } from "ink";

export function PlaybackTime() {
  const elapsed = useLiveValue(7);
  const duration = useLiveValue(125);
  const remaining = live.max(0, live.subtract(duration, elapsed));

  return (
    <>
      <LiveText value={remaining} format="duration" prefix="Left " />
      <LiveButton value={elapsed} step={15}>Advance 15 seconds</LiveButton>
    </>
  );
}
```

The label starts at `Left 1:58`. A press changes it to `Left 1:43`. This example changes the displayed counter only. To seek in a player, use the [audio controls](/audio) and call `elapsed.set(seconds)` when the player reports its position.

`LiveText` displays an integer by default. The `duration` format treats the value as seconds and displays minutes and two-digit seconds. Use `prefix` and `suffix` for fixed text.

`live.add`, `live.subtract`, `live.multiply`, `live.min` and `live.max` accept two integers, live values or expressions. Each operation clamps its result to the JavaScript safe integer range. Keep state in React if other components or side effects need to read the result.

## Compile a self-contained screen

Add `"use native"` at the start of a page to let the release compiler convert eligible state updates into native actions. Development builds keep the React component.

```tsx
"use native";
import { useState } from "react";
import { Button, Screen, Text } from "ink";

export default function Counter() {
  const [count, setCount] = useState(0);
  return (
    <Screen title="Counter">
      <Text>Count: {count}</Text>
      <Button onPress={() => setCount(value => value + 1)}>Increase</Button>
    </Screen>
  );
}
```

The compiler recognises a function with no arguments, literal integer initialisers, text expressions using `+`, `-` and `*`, and buttons that add or subtract an integer with a functional updater. Use named imports and literal properties on `Screen`, `Stack`, `Text` and `Button`. Native arithmetic uses the same safe integer limits as live values.

If the default entry contains only this page in `app/index.tsx`, with imports from `ink` and `react` alone, Ink can package the initial screen as data and skip starting QuickJS. Additional routes keep the router. Unsupported expressions, custom children and effects keep the ordinary React implementation.

```sh
ink analyse --require-native
```

The command fails if the entry still needs QuickJS. A native entry can still include the JavaScript engine in the APK.
