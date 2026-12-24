---
title: "JavaScript support"
description: "Find out which JavaScript and web APIs an Ink app can use, and how releases differ from development builds."
---

`ink dev` runs your app's JavaScript with QuickJS-ng, so that edits appear at once. `ink build` compiles it to machine code. Both support the same language and libraries, apart from the differences on this page.

Test a release build on a phone before you publish it.

## APIs that are not available

These globals are `undefined` in development builds and releases:

| API | Use instead |
| --- | --- |
| `Intl`, `Temporal` | Write formats in your code. See [Format dates and numbers](#format-dates-and-numbers). |
| `crypto` | [`@ink/crypto`](/crypto) encrypts text. It does not replace the Web Crypto API. |
| `window`, `document`, `DOMParser` | [Ink components](/screens) |
| `localStorage`, `indexedDB` | [Store](/store) or [Data](/data) |
| `XMLHttpRequest`, `EventSource` | [`fetch`](/network), including response streams |
| `Worker`, `MessageChannel`, `BroadcastChannel` | [Background work](/background) |
| `requestAnimationFrame`, `setImmediate` | `setTimeout` |
| `navigator`, `process`, `Buffer`, `WebAssembly` | None |

`process.env.NODE_ENV` and variables that start with `INK_PUBLIC_` work, because Ink replaces them with their values when it builds the app.

`TextDecoder` decodes UTF-8 only. Any other encoding throws a `RangeError`.

[React differences](/architecture) lists what Ink's React runtime does not support. `ink check` and `ink build` fail if your app uses a React export that Ink does not have, and print a warning if a package does.

## Format dates and numbers

Without `Intl`, these methods ignore the locale and options that you pass:

| Method | Result |
| --- | --- |
| `date.toLocaleDateString()` | `01/05/2026`, with the month first |
| `date.toLocaleTimeString()` | `02:03:09 PM` |
| `number.toLocaleString()` | `1234567.891`, without separators |

Write the format yourself:

```ts
const twoDigits = (value: number) => String(value).padStart(2, "0");

export function formatTime(date: Date) {
  return `${twoDigits(date.getHours())}:${twoDigits(date.getMinutes())}`;
}
```

## Sort text

`localeCompare` sorts text in the order that readers of a language expect. Without a locale, it uses the device's language:

```ts
const names = ["Zoe", "Édith", "adam"];
names.sort((a, b) => a.localeCompare(b)); // adam, Édith, Zoe
```

Pass a locale, options or both to change the order:

```ts
const tracks = ["Track 10", "Track 9"];
tracks.sort((a, b) => a.localeCompare(b, undefined, { numeric: true })); // Track 9, Track 10

const words = ["ö", "z", "o"];
words.sort((a, b) => a.localeCompare(b, "sv")); // o, z, ö
```

To find text that differs only in case or accents, use `{ sensitivity: "base" }`. The result is `0` for a match:

```ts
"Édith".localeCompare("edith", undefined, { sensitivity: "base" }); // 0
```

`localeCompare` supports the options and [language tags](https://developer.mozilla.org/en-US/docs/Web/JavaScript/Reference/Global_Objects/Intl/Collator/Collator) of `Intl.Collator`. An invalid tag or option throws a `RangeError`.

The order comes from Android's own language data, so it does not add that data to your app. It can change slightly between Android versions. Do not save it or depend on it for identifiers. [Design exports](/design-export) and tests that run on your computer use US English.

## Differences in releases

| Code | `ink dev` | Release |
| --- | --- | --- |
| `eval(text)` and `new Function(text)` | Run the text | Throw an `EvalError` |
| `SharedArrayBuffer`, `Atomics` | Available | `undefined` |
| Replacing a built-in function, such as `Date.now = () => 0` | Takes effect | Can have no effect on code that calls it |
| `error.stack` | The functions that were called, with their lines | The error's name and message |
| `someFunction.toString()` | The source code | `function name() { [native code] }` |
| A web API whose name your code assembles, such as `globalThis["Web" + "Socket"]` | Available | `undefined` |

To set the time or random numbers in tests, pass them to your code as arguments instead of replacing `Date.now` or `Math.random`.

A release removes code that it can prove never runs, and the permissions that only this code needs. [See what permissions a release has](/build-app).

## Memory

JavaScript values can use up to 64 MiB in a development build and 128 MiB in a release. A release that needs more stops.
