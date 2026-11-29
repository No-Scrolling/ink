---
title: "Android first frame"
description: "Cold-launch time to first content on the Light Phone III."
---

Ink apps now show their first frame sooner on the Light Phone III. The Counter example presents first content **22 ms sooner** after process start, and its content becomes visible **45 ms sooner** after the system splash appears.

Baseline: `main`, `736ffcd1`. Both builds use the same source, signing key, release settings and presentation instrumentation.

## Results

Measured on 29 November 2026 on the Light Phone III (Android 14). Values are medians and 95th percentiles of alternating cold launches.

| Metric | Launches per build | `main` p50 | Branch p50 | `main` p95 | Branch p95 |
| --- | ---: | ---: | ---: | ---: | ---: |
| Process start to first content presented | 20 | 157 ms | 135 ms | 178 ms | 150 ms |
| Splash visible to content visible | 10 | 181 ms | 136 ms | 209 ms | 152 ms |
| Android `TotalTime` | 20 | 204 ms | 192 ms | 220 ms | 210 ms |

For comparison, an equivalent Counter screen built with plain Android views took 181 ms (p50) from process start to its first frame on the same phone.

- **Process start to first content presented** runs from the first log line of the new process to the first `Presented` log with a non-zero scene revision. `Presented` records the result of `vkQueuePresentKHR`, not physical scan-out.
- **Splash visible to content visible** comes from screen recordings. It runs from the first frame in which the launcher has been covered by the black starting window to the first frame that shows Counter's **Increase** label. Android shows the starting window before any app code runs, so the interval measures what a person sees.

Neither build logged a `SurfaceSyncGroup` timeout during the 40 measured launches.

## Changes

- **Window surface.** Apps without native views over Ink (maps, text input, video, camera sessions or app-native code) render into the activity window's own surface through `Window.takeSurface`. This removes the `SurfaceView` child surface and the window's own software draw. Ink presents its first frame inside the window's first draw and holds the draw report until that frame exists, for up to 1 second. Every later draw request queues a new frame, followed by one more on the next vsync, so the window manager's draw sync completes. Other apps keep a `SurfaceView` under a touch view.
- **Early preparation.** `InkApplication` starts a display-priority thread for foreground launches. It loads the native library, starts Vulkan preparation for the first engine to adopt, and allocates a 1 × 1 hardware buffer so the window's first swapchain skips allocator service lookups. An unused preparation is released after 5 seconds.
- **Surface formats.** On Android, attaching an `R8G8B8A8_SRGB` renderer no longer queries surface formats. Android's Vulkan loader always offers that format, and the query probed gralloc for every other format.
- **Preparation polling.** While Vulkan preparation finishes, the UI thread polls every millisecond with asynchronous messages, so window traversal barriers no longer delay the attach.
- **Splash screen.** The activity uses the platform splash attributes instead of AndroidX `core-splashscreen`, and no longer installs an exit listener. Without the listener, the system removes the starting window when the first frame arrives instead of transferring it into the app.

## Pixels and checks

Saved screenshots match `main` at all 1,339,200 pixels (1080 × 1240) for Counter's first frame on the phone and the emulator, and for the template app's first frame and its settings tab on the phone. The template app uses maps, so it exercises the `SurfaceView` path. On Counter, two taps changed only the count row. Resuming from the background and reopening after **Back** reproduced the first frame exactly.

The screen recordings show no system bar in the top 60 pixels at any frame during launch. Content appears in a single frame without a fade.

`bun run test` passed all host suites. `bun run test android android-app --serial emulator-5554` passed all 51 Android contracts.

## Reproduce

Build the Counter probe from each checkout with [`build-probes.ts`](../android-vulkan-startup-2026-11-07/build-probes.ts), then run both measurements against a connected phone:

```sh
bun docs/benchmarks/android-first-frame-2026-11-29/measure.ts <device-serial> /tmp/ink-first-frame 20 \
  main=/tmp/ink-apks/main/counter.apk branch=/tmp/ink-apks/branch/counter.apk

bun docs/benchmarks/android-first-frame-2026-11-29/visible.ts <device-serial> /tmp/ink-first-frame-video 10 \
  main=/tmp/ink-apks/main/counter.apk branch=/tmp/ink-apks/branch/counter.apk
```

Both scripts install each APK over the previous one, so they leave the probe package installed. Uninstall `com.vandam.ink.vulkanprobe.counter` afterwards. Keep the phone unlocked and awake for the whole run. `visible.ts` needs `ffmpeg` and reads regions specific to the LightOS launcher and Counter.

## Limits

Most of the remaining time belongs to Android. In system traces, the plain-views app receives its window surface about 133 ms after fork. Ink renders into that surface within a few milliseconds, so a 90 ms target from process start is not reachable on this phone. Process start here is the first log line of the new process, which follows the fork by roughly 15–20 ms.

These are process-cold launches with warm file caches and an existing Vulkan pipeline cache. Apps with maps, text input, video or camera sessions keep the `SurfaceView` path and gain only from early preparation, the format query and the splash change. Their launch times were not separately measured.
