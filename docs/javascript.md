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
| `Temporal` | `Date`, and `Intl` to [format dates](#format-dates-and-numbers) |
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

## Find code that cannot run

`ink check` and `ink build` find the names in the table above, other browser and Node.js globals, Node.js modules such as `fs`, and `eval` and `new Function`. They name the file and the line:

```txt
error: app/index.tsx:12: Ink has no Buffer
```

In your app's code, this is an error. In a package, it is a warning, because your app may never reach that code. If you see a warning, test the features that use the package in a release.

To share code with a browser or Node.js, ask for the global first. Ink accepts code that a check protects:

```ts
const agent = typeof navigator === "undefined" ? "Ink" : navigator.userAgent;
```

Style sheets do nothing in Ink, so importing one from your app's code is an error.

## Format dates and numbers

`toLocaleString`, `toLocaleDateString` and `toLocaleTimeString` follow the locale and options that you pass. Without them, they use the device's language, time zone and 12-hour or 24-hour clock:

```ts
const date = new Date("2026-05-01T13:05:00Z");

date.toLocaleDateString("en-GB", { dateStyle: "long", timeZone: "UTC" }); // 1 May 2026
date.toLocaleTimeString("en-GB", { timeStyle: "short", timeZone: "America/New_York" }); // 09:05
(1234.5).toLocaleString("en-GB", { style: "currency", currency: "GBP" }); // £1,234.50
```

To format many values in the same way, keep a formatter from `Intl`:

```ts
const days = new Intl.RelativeTimeFormat("en", { numeric: "auto" });

days.format(-1, "day"); // yesterday
```

`Intl` has these members:

| Member | Not available |
| --- | --- |
| `Collator` | None |
| `DateTimeFormat` | None |
| `NumberFormat` | `formatRange`, `formatRangeToParts` |
| `PluralRules` | `selectRange` |
| `RelativeTimeFormat` | None |
| `getCanonicalLocales` | None |

`Intl.DisplayNames`, `Intl.DurationFormat`, `Intl.ListFormat`, `Intl.Locale`, `Intl.Segmenter` and `Intl.supportedValuesOf` are `undefined`. An invalid locale, time zone or option throws a `RangeError`.

The text comes from Android's own language data, so it does not add that data to your app. This has some effects:

- Spaces, punctuation and abbreviations can change between Android versions. Do not save the text, compare it or read values back from it.
- The clock follows the device's **Use 24-hour format** setting only if you do not pass a locale, `hour12` or `hourCycle`. With a locale, or if the owner has not changed the setting, the language decides between a 12-hour and a 24-hour clock.
- `toLocaleString` and `toLocaleTimeString` follow a change to the setting while your app runs. An `Intl.DateTimeFormat` keeps the clock that it was created with.
- For Thai, Persian and other languages with a calendar of their own, Android uses the Gregorian calendar. To choose another, add it to the locale, for example `th-u-ca-buddhist`.

[Design exports](/design-export) and tests that run on your computer use US English unless you pass a locale. On Linux, there is no language data, so dates and numbers have one plain English form and only the computer's own time zone and UTC are correct.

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
