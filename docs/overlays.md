---
title: "Overlays"
description: "Display an Ink window over other apps and the lock screen."
---

Use `@ink/overlays` to display an opaque, interactive window over other apps. The window has its own React runtime and remains available when the main app screen closes. One overlay is visible at a time.

## Choose a host

The host decides where the window appears and what the user must allow:

| Host | Appears over | User allows | While visible |
| --- | --- | --- | --- |
| `application` (default) | Other apps | **Display over other apps** | Ink shows an ongoing notification with a **Close overlay** action. |
| `accessibility` | Other apps and the lock screen | The app's accessibility service | No notification. |

Use the accessibility host for a window that must appear on the lock screen, such as a custom lock screen. Android warns users that accessibility services can control the device; explain why your app needs it before you ask.

## Configure the entry point

Add the module with `ink add @ink/overlays`, then register a file in `ink.toml`:

```toml
[overlays]
entry = "./overlays.tsx"
host = "accessibility" # Optional. Defaults to "application".
```

Import every overlay definition from this entry point. Ink bundles the definitions separately from the app's pages. With `host = "accessibility"`, Ink adds an accessibility service named after the app.

## Define an overlay

Build overlays with the same components as app pages. A `Stack` at the root fills the window, so its alignment and gestures apply to the whole overlay:

```tsx
// overlays.tsx
import { useEffect, useState } from "react";
import { Stack, Text } from "ink";
import { defineOverlay } from "@ink/overlays";

function LockScreen({ battery }: { battery: number }) {
  const [time, setTime] = useState(() => new Date().toLocaleTimeString([], { timeStyle: "short" }));
  useEffect(() => {
    const timer = setInterval(() => setTime(new Date().toLocaleTimeString([], { timeStyle: "short" })), 1000);
    return () => clearInterval(timer);
  }, []);
  return (
    <Stack justify="center" align="center" gap={16}
      onSwipe={direction => { if (direction === "up") void lockScreen.hide(); }}>
      <Text size={96} tabularNumbers>{time}</Text>
      <Text>{`Battery ${battery}%`}</Text>
    </Stack>
  );
}

export const lockScreen = defineOverlay({ id: "app.lock", component: LockScreen });
```

Use a stable, unique ID. Props must be JSON data; a complete request is limited to 8 KiB. Functions and the main screen's React state cannot be passed into the overlay.

`Stack`, `Text` and Canvas `Rectangle` accept `onSwipe` and `onDoubleTap`; see [Swipe and double tap](/screens/#swipe-and-double-tap). Overlays follow the system's dark theme setting, and `useColourScheme()` returns `light` or `dark` to match it. Call `setColourScheme()` inside the overlay to choose a scheme yourself.

## Request access

Request access from the main app screen when the user opens the feature:

```ts
import { overlays } from "@ink/overlays";

if (!await overlays.isAllowed()) {
  await overlays.requestPermission();
}
const allowed = await overlays.isAllowed();
```

`requestPermission()` opens **Display over other apps** or **Accessibility** settings, depending on the host, and completes when the app resumes. Check access again before showing the window. The request does not grant access itself.

## Show, update and hide

From an app page, an action or the overlay itself:

```ts
import { lockScreen } from "../overlays";

await lockScreen.show({ battery: 80 }, { fullScreen: true });
await lockScreen.update({ battery: 79 });
await lockScreen.update(undefined, { touchable: false });
await lockScreen.hide();
```

`show()` completes when the window is visible. Ink renders the overlay before it adds the window, and Android shows the window only with its first frame, so it never appears blank. Showing another ID replaces the visible overlay.

`update()` replaces the visible overlay's props, its window options, or both, and preserves its local React state. Pass `{ touchable }` alone to change only the touch mode. Updating an overlay that is not visible fails; hiding an overlay that is not visible has no effect.

### Window options

Pass `{ fullScreen: true }` or a sized window. Both accept `touchable`.

| Option | Default | Description |
| --- | --- | --- |
| `fullScreen` | | Cover the whole display, including the status bar area. Cannot be combined with the size options. |
| `height` | | Height in Ink layout units. Required for a sized window. |
| `width` | Display width | Width in Ink layout units. |
| `position` | `bottom` | `top`, `center` or `bottom`. Sized windows are horizontally centred. |
| `offset` | `0` | Distance from the top or bottom edge, in layout units. |
| `touchable` | `true` | Set to `false` to let touches pass through the window to what is behind it. |

With the application host, the status bar stays above the window. With the accessibility host, the window can cover it.

### Read the state

`await overlays.getState()` returns `{ visible, id }`. Use `useSnapshot(overlays)` to keep a screen updated:

```tsx
import { overlays } from "@ink/overlays";
import { Field, useSnapshot } from "ink";

function OverlayStatus() {
  const state = useSnapshot(overlays);
  return (
    <Field label="Overlay">
      {state.status === "ready" ? (state.data.id ?? "None") : state.status}
    </Field>
  );
}
```

The snapshot also updates when the overlay hides itself, the user closes it from the notification, or access is revoked.

## Use native code

App-local Kotlin in `android/kotlin/` can show the overlay and receive calls from it; see [Native modules](/architecture/#native-modules). Define these optional functions, like `createAppNativeAdapters`, in the `com.vandam.ink` package. Ink uses a default when a function is missing.

### Show the overlay from Kotlin

Call `InkOverlays` on the main thread. It accepts the same props and options as JavaScript and works while the main app screen is closed:

```kotlin
import com.vandam.ink.InkOverlayOptions
import com.vandam.ink.InkOverlays
import org.json.JSONObject

InkOverlays.show("app.lock", JSONObject().put("battery", 80), InkOverlayOptions.FullScreen())
InkOverlays.update("app.lock", JSONObject().put("battery", 79))
InkOverlays.update("app.lock", touchable = false)
InkOverlays.hide("app.lock")
```

Use `InkOverlayOptions.Window(height = 40.0, position = InkOverlayOptions.Position.Top)` for a sized window. Invalid IDs, props or options, and a missing host, throw `IllegalStateException`. Failures after a call returns are logged. `InkOverlays.isVisible(id)` reads the state.

### Run code in the accessibility service

With `host = "accessibility"`, define `createAppAccessibility` to run code inside Ink's service, for example to show a lock screen when the screen turns on:

```kotlin
package com.vandam.ink

import android.accessibilityservice.AccessibilityService
import android.view.KeyEvent
import org.json.JSONObject

internal fun createAppAccessibility(service: AccessibilityService): AppAccessibility = object : AppAccessibility {
    override fun onScreenOn() = InkOverlays.show("app.lock", JSONObject().put("battery", 80), InkOverlayOptions.FullScreen())
    override fun onUserPresent() = InkOverlays.hide("app.lock")
    override fun onKeyEvent(event: KeyEvent): Boolean = false // Return true to consume the key.
}
```

`AppAccessibility` also has `eventTypes` and `onAccessibilityEvent` for accessibility events, and `onScreenOff` and `onDestroy`. When the app defines `createAppAccessibility`, the service may filter hardware keys, and Android lists that in the service's description.

### Call app adapters from the overlay

Define `createAppOverlayAdapters` to make native adapters available to the overlay's `callNative`:

```kotlin
internal fun createAppOverlayAdapters(context: Context): Map<String, NativeAdapter> =
    mapOf("lockscreen" to LockScreenAdapter(context))
```

```ts
import { callNative } from "ink/native";

await callNative("lockscreen", "flashlight", {});
```

To push changes such as the battery level, call `InkOverlays.update(id, props)`.

## Behaviour and limits

The window leaves keyboard focus with the app behind it. Text input, transparency, and activity-owned camera, map, video and media controllers are not supported. Use local components rather than routes from the main app.

Overlays can use local React state, bundled images, Store, secure storage, authentication, networking, connectivity and the app's overlay adapters. Network and managed-file image sources are not supported in this version.

`hide()` removes the window. With the accessibility host, the overlay's runtime stays loaded until the service stops, so showing it again only adds the window. With the application host, hiding releases the runtime and stops the service.

Android can stop the process; Ink does not automatically restore a dismissed or terminated overlay. After the phone restarts, Android starts the accessibility service only once the user unlocks the phone for the first time.

During `ink dev`, the overlay loads the latest compiled overlay code when its runtime starts. To reload it, hide the overlay with the application host, or turn the accessibility service off and on with the accessibility host.

## Try the template

Open **Modules > Overlays** in the template app, which uses the accessibility host. Select **Show lock screen**, then turn the screen off and on: the overlay appears above the locked keyguard. Swipe or double tap to see the gesture, and swipe up to close. **Pass touches through message** lets taps reach the template screen behind the message overlay.

<img src="/images/patterns/overlay.png" alt="Ink's interactive overlay displayed over Android settings." width="1080" height="1240" />
