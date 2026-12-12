# Measure display latency and animation wakeups on the Light Phone III

Ink uses Vulkan for scrolling. The device runner can isolate the time Android takes to present prepared pixels. It also checks how often the app wakes when those pixels stay still.

## Run the tests

Use an unlocked, connected arm64 device running Android 14 or later at 1080 × 1240. Set `ANDROID_NDK_HOME` to the installed NDK directory. Set `SERIAL` to the device serial number. Run these commands from the repository root.

```sh
out=.test-output/display-buffers
bun test/performance/device-run.ts --phase build --display buffers --output "$out"
bun test/performance/device-run.ts --phase run --display buffers --serial "$SERIAL" --output "$out"
```

Choose a new output directory for each test. Replace `--display buffers` in both commands with one of the following options.

| Option | What the test measures |
| --- | --- |
| `--display scroll` | Change the position of a single taller layer. The buffer test alternates two prepared images instead. Both check the same 64-pixel shift and restore the original screen. |
| `--motion-only --motion-hz 60 --samples 32` | Send gallery swipes through Android's input dispatcher. Repeat with 120 to change the input rate. The display refresh rate stays independent of the input rate. |
| `--animation-only` | Play a looping GIF through the network loader and Android decoder. Count frame callbacks across ten image changes. Check that a scrolling title pauses and then moves. |

The runner saves `result.json`, logs and screenshots. It removes the test package and its port mapping at the end of the run. The two layer tests build a separate native library for the fixture.

## Findings on one Light Phone III

- **Earlier deadlines.** Across 64 paced swipes, 1,069 of 1,078 motion callbacks offered an earlier timeline. Every earlier deadline had passed when the callback ran.
- **Prepared pixels.** After five warm-up submissions, the median time from the end of a transaction to its presentation fence was about 18 ms for both methods. Across two runs per method, the 95th percentile was about 19 ms for buffers and 35 ms for layer movement. The final shifted and restored screenshots matched the expected pixels. A fence can cover multiple transactions, so check for duplicate timestamps when counting refreshes.
- **Front buffers.** Android reported no support for an 80 × 80 RGBA front buffer with GPU sampling and either CPU writes or GPU color output. The result was the same with and without the compositor overlay flag. The probe checks support without writing to a displayed buffer.
- **Animation.** Scheduling work at the next decode deadline reduced frame callbacks from 309 to 20 across ten GIF changes. The measured mean interval between submissions was about 514 ms before and 516 ms after. The test checks the initial black, white and black frames and their image revisions. A separate scrolling title produced zero callbacks during the measured second of its initial pause.

The layer results exclude drawing, layout and touch processing. The [motion test](device-observations.ts) matches input events with driver timestamps. Use a [high-speed camera](https://www.yecl.org/publications/yun2017www.pdf) to check physical touch-to-light delay and tearing. Callback counts measure work and cannot establish battery savings.

## What Ink already does

[Ink’s Android host](../../platform/android/app/src/main/kotlin/com/vandam/ink/InkHost.kt) schedules touch updates against the preferred frame deadline. It reserves 4–16 ms based on recent callback time, including a 1.5 ms allowance for GPU work. It keeps the original frame time for flings.

The [Vulkan renderer](../../crates/ink-renderer-vulkan/src/compact.rs) reuses prepared drawing data. It only passes changed regions to the [per-image redraw logic](../../crates/ink-renderer-vulkan/src/gpu.rs) when the view stays the same and the scroll bar is absent.

## What the studies found

- [Yun and colleagues, sections 3 and 5](https://www.yecl.org/publications/yun2017www.pdf) modified Android 5 on a Nexus 6. Scheduling input and buffer transfers just in time cut mean latency across drawing benchmarks from 72.7 ms to 54.4 ms. Allowing writes to the displayed buffer when changes stayed within a small region around the touch point brought it to 41.0 ms.
- [Antoine and colleagues, figure 9](https://storage.googleapis.com/gweb-research2023-media/pubtools/5705.pdf) found that estimating the pointer’s position for a time 4–6 ms before refresh reduced jitter across several display rates with 125 Hz input.
- [Anglada and colleagues](https://webs.um.es/jlaragon/papers/anglada_HPCA19a.pdf) simulated a mobile GPU that skipped unchanged tiles. Android application traces showed a mean speed-up of 1.74× and 43% lower GPU and memory energy use.

## Android 14 limits

On [Android 14 (API 34)](https://developer.android.com/tools/releases/platforms#14), Java can submit a buffer with [`SurfaceControl.Transaction.setBuffer`](https://developer.android.com/reference/android/view/SurfaceControl.Transaction#setBuffer(android.view.SurfaceControl,%2520android.hardware.HardwareBuffer,%2520android.hardware.SyncFence,%2520java.util.function.Consumer%3Candroid.hardware.SyncFence%3E)). Wait for any valid release fence before writing to that buffer again. A [commit callback](https://developer.android.com/reference/android/view/SurfaceControl.Transaction#addTransactionCommittedListener(java.util.concurrent.Executor,%20android.view.SurfaceControl.TransactionCommittedListener)) signals readiness for presentation. Java’s [`setFrameTimeline`](https://developer.android.com/reference/android/view/SurfaceControl.Transaction#setFrameTimeline(long)) and [`addTransactionCompletedListener`](https://developer.android.com/reference/android/view/SurfaceControl.Transaction#addTransactionCompletedListener(java.util.concurrent.Executor,%2520java.util.function.Consumer%3Candroid.view.SurfaceControl.TransactionStats%3E)) require API 35.

On API 34, [`ASurfaceTransaction_fromJava`](https://developer.android.com/ndk/reference/group/native-activity#asurfacetransaction_fromjava) gives native code access to a live Java transaction. The [native transaction API](https://developer.android.com/ndk/reference/group/native-activity#asurfacetransaction_setframetimeline) can request a presentation target from API 33. SurfaceFlinger tries to meet it and ignores stale IDs. The [presentation fence from the native completion callback](https://developer.android.com/ndk/reference/group/native-activity#asurfacetransactionstats_getpresentfencefd) can be unavailable.

[Front-buffer rendering](https://developer.android.com/develop/ui/views/touch-and-input/stylus-input/advanced-stylus-features#front-buffer_rendering) can tear because the display reads pixels while the app writes them. Android recommends small updates. Reserve it for experiments with isolated strokes.

## Verify pixel reuse on the emulator

The Vulkan renderer keeps fixed regions when only the scroll offset changes. During a scrollbar fade it redraws the thumb and track lane. Each acquired image can contain an older frame, so the renderer combines the regions that changed since it last used that image. It skips artwork and glyphs outside the resulting rows.

To test on a Light Phone III emulator without driver presentation timestamps, use an unlocked 1080 × 1240 emulator and set `SERIAL` to its serial number.

```sh
out=.test-output/gallery-scroll
bun test/performance/device-run.ts --phase build --output "$out"
bun test/performance/device-run.ts --phase run --serial "$SERIAL" --output "$out" \
  --motion-only --motion-hz 60 --samples 16 --submission-only
```

Use 16, 32 or 48 swipes so the gallery returns to the start. The test requires at least 12 submitted moves per swipe on average and compares the settled screenshots pixel for pixel. Omit `--submission-only` to require driver presentation times.

Across three runs per build, two at 60 input events per second and one at 120, the following counts include only frames with a nonzero render area in `motion.rendererPerf`.

| Measure | Before | After |
| --- | ---: | ---: |
| Rendered frames | 1,248 | 1,260 |
| Mean draw calls per frame | 12.15 | 4.87 |
| Mean instances per frame | 56.44 | 33.94 |
| Mean screen area redrawn | 100% | 87.61% |

The counts measure rendering work. They do not predict a change in phone latency. All 12 screenshots matched. The [offscreen tests](../../crates/ink-renderer-vulkan/tests/glyph_atlas.rs) also compare intermediate frames against full redraws, including fractional movement, direction changes, cropped images and disappearing scrollbars.

Copying the moving content by whole rows would change text at fractional offsets. In an offscreen trial with 18 lines of text, a 38-pixel shift reproduced the overlap exactly. Rounding a 37.88889-pixel shift to 38 changed 50,662 of 1,038,960 overlapping pixels. Ink keeps the original offset and redraws the moving content.

## Further work

For input smoothing, measure spatial jitter and reversal errors alongside delay. The pointer study used different hardware and input rates. Its timing offset needs validation on this phone.
