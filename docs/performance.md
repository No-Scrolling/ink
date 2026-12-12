---
title: "Measure startup and reduce JavaScript work"
description: "Measure the initial layout, set build limits and update labels without rendering their React components again."
---

Rebuild your app with the updated Ink SDK to pick up automatic optimisations for [lists](#search-sort-and-refresh-lists), [artwork](#load-list-artwork) and [self-contained screens](#compile-a-self-contained-screen).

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

## Load list artwork

When a screen opens with a multi-row `List`, Ink waits up to 100 ms for visible `Row` thumbnails to appear together. The screen opens as soon as those images are ready. Scrolling never waits for thumbnails. To reuse covers across launches, [keep them offline](/images#keep-images-offline).

Standalone rows and avatars reserve space so text can appear first. A plain, non-interactive `Image` can also load after the screen appears if text is visible in the body and the image takes up at most a third of both the content width and height. A screen title alone does not count.

Set `loading="blocking"` to wait for an image or `loading="progressive"` to show the rest of the screen first. Ink can wait up to one second for visible images when opening a screen.

## Search, sort and refresh lists

In release builds, Ink recognises common operations on arrays of plain records. These include a case-insensitive search on one field and numeric or text ordering with `sort` or `toSorted`.

```ts
export function search(albums: { title: string; year: number }[], query: string) {
  return albums
    .filter(album => album.title.toLowerCase().includes(query.toLowerCase()))
    .sort((a, b) => b.year - a.year || a.title.localeCompare(b.title));
}
```

Repeated searches can reuse text that Ink prepares in the background. Ink checks the records before reusing the text. If a comparison uses a custom function or the array contains getters or gaps, Ink can run the original JavaScript instead.

When a compiled list replaces at least 512 rows, Ink can handle input between batches of 256 rows. The previous list stays visible until the update is complete.

## Reopen a large collection

Save a collection after importing or editing its records. On the next launch, open the saved copy with the same key and search fields. Ink reads the records it needs for the first page. A new search or sort can still scan the collection.

```ts
import { openSavedCollection, saveCollection } from "@ink/store";

type Album = { id: string; title: string };

const albums = await openSavedCollection<Album>("albums", {
  key: "id",
  searchFields: ["title"],
});
try {
  const page = await albums.query({ limit: 20 });
  if (page.total === 0) {
    await albums.upsert([{ id: "1", title: "First album" }]);
    await saveCollection("albums", albums);
  }
} finally {
  await albums.close();
}
```

An absent snapshot opens as an empty collection. Each save writes the full snapshot and replaces the previous copy atomically. Existing readers keep their current version. Use `deleteSavedCollection("albums")` from `@ink/store` to remove the saved copy. Names accept 1–128 ASCII letters, digits, hyphens or underscores.

## Keep input responsive during a calculation

Use `runInSlices` for a calculation that needs access to JavaScript state. It calls a synchronous function with consecutive ranges and gives Ink a chance to handle input between slices.

```ts
import { runInSlices } from "ink";

async function sum(values: readonly number[], signal: AbortSignal) {
  let total = 0;
  await runInSlices(values.length, (start, end) => {
    for (let i = start; i < end; i++) total += values[i]!;
  }, { signal });
  return total;
}
```

Keep the input stable until the promise settles. Ink checks the time after each batch of 256 items and yields after about 1 ms. A batch always runs to completion. Reduce `batchSize` for expensive items. Aborting the signal rejects the promise and prevents the next batch.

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

In release builds, Ink can automatically package a static page as data. Eligible apps have a single `app/index.tsx` entry, use the default router and import only from `ink` and `react`. A list can qualify when the items are literal records and the row reads their fields directly. Interactive rows and lists that need JavaScript to populate the next window keep QuickJS.

In apps with one or more routes, Ink can update a counter and its labels without calling JavaScript on each press. Use ordinary React state. Development builds keep the React component.

```tsx
import { useState } from "react";
import { Button, Screen, Text } from "ink";

export default function Counter() {
  const [count, setCount] = useState(0);
  const total = count * 4;
  return (
    <Screen title="Counter">
      <Text>Count: {count}</Text>
      <Text>{`Total: ${total}`}</Text>
      <Button onPress={() => setCount(value => value + 1)}>Increase</Button>
    </Screen>
  );
}
```

The compiler recognises a function with no arguments, literal integer initialisers and text expressions using `+`, `-` and `*`. A press on a `Button` or `Text` can add or subtract an integer with a functional updater. Use named imports and literal properties on `Screen`, `Stack`, `Text` and `Button`.

An interval can update the same counter without rendering the component again. In a `useEffect` with an empty dependency array, start one `setInterval` with a literal delay and return a cleanup function that calls `clearInterval`. The callback must only increment or decrement the counter. JavaScript still runs the timer.

For a clock label, Ink recognises `Math.floor(seconds / 60)` and `String(seconds % 60).padStart(2, "0")` separated by a colon in the same template literal.

Automatic updates preserve JavaScript number rounding and formatting. Pages that explicitly use the `"use native"` directive keep the safe integer limits of live values.

Apps with multiple routes keep the JavaScript router. Ink checks each page separately. Pages with unsupported expressions, custom children or other effects keep the ordinary React implementation.

To check whether the entire app can start without QuickJS, run the following command from the app directory.

```sh
ink analyse --require-native
```

The command fails if the entry still needs QuickJS. A native entry can still include the JavaScript engine in the APK.
