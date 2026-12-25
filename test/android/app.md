# Full Android SDK contracts

Run `bun run test android-app --serial emulator-5554`. It tests a release APK. Add `--engine quickjs` to run the same contracts against a development one.

The runner builds a genuine app through the Ink CLI, installs the unique `com.vandam.ink.sdkcontracts` package and launches the production activity. Public SDK operations travel through the app's JavaScript, run by QuickJS or compiled to machine code, then Rust/JNI and the actual Kotlin adapters. Observations return through production console messages in PID-filtered logcat; assertions live independently in the host runner.

The contracts cover:

- App Rust and Ink sharing one packaged library, with a real app JNI call through it.
- A date, a time in another zone, money and a relative time from the device's own locale data, and the device's time zone.
- Times without a locale following the device's 24-hour setting while it changes. The runner puts the setting back.
- Sorting accented names with the device's ICU, for its own locale, Swedish and Traditional Chinese, and agreement between ICU and Ink's own comparison of ASCII. It expects a device in English, and then sets the app to Swedish.
- Committed schema migration, competing SDK updates, sibling subscription refresh, rejection of older schema readers and persistence after a process restart.
- Binary HTTP uploads and responses, redirect replay and rewriting, incremental response reading through EOF, cancellation, pre-aborted requests, redirect policies, HTTP error responses, cookie isolation, credentials across origins, timeouts and stream uploads.
- Clipboard, connectivity, signed-out accounts and a stored secret, whose adapters are packaged only in apps which import them.
- Durable downloads (including 1,100 queued jobs and key conflicts), multipart managed-file slices, and WebSocket protocol negotiation, text and binary messages and clean closure.
- Background jobs: input and network access, retries, failure reasons, cancelling a worker which waits or one which never yields, and a retry which starts a new process.
- An overlay running beside the app and its worker, updating, hiding and reopening with a new runtime.
- Persistent connections whose handlers run in the background runtime with Secure storage credentials and a shared store: idempotent starts, ordered sends, binary decoding, recovery after a server close, `reconnect`, `stop`, rejected offline sends, delivery from the foreground service after pressing Home, and restoration after a force stop.

For a release, the runner copies the fixture to `.test-output/`, generates a throwaway signing key there and builds a release APK. It also checks that the light template, which uses every part of Ink, builds as a release, that the APK ships no JavaScript, and that a job queued by a QuickJS build runs the compiled worker after `adb install -r` updates the app. That earlier build is a development APK signed with the throwaway key.

The fixture's `ink.toml` sets `[network] allow_cleartext = true`, so both engines can reach the local server. This is the ordinary per-app setting and changes no other app's network policy.

The runner allows the fixture to display over other apps with `appops`, and leaves the app with the Home key before killing its process.

The controlled HTTP peer is a real local Bun server. Its expected request bytes are explicit, and response bytes are authored separately from the fixture's observations. The runner maps device loopback port 18765 to a dynamic host port, refuses an existing mapping or fixture installation, and uses the same per-device lock as the adapter suite. Request records, the process observations and build/device logs remain in ignored `.test-output/android-app/`.

The fixture APK, reverse mapping, local server and lock are removed in `finally`. Build caches and logs remain ignored. A forcibly terminated runner may require explicit cleanup before retrying. The runner does not start or stop the emulator.

It does not establish release network policy, cross-process subscriptions, microphone/camera behaviour, physical Light Phone performance or renderer pixels. Stream tests verify content and EOF, without depending on network chunk boundaries. The concurrent-update test checks preservation of both writes without promising that a particular run must force a CAS conflict; the host data contracts separately exercise competing CAS attempts with the embedded backend.
