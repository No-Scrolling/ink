# Full Android SDK contracts

Run `bun run test android-app --serial emulator-5554`.

The runner builds a genuine development app through the Ink CLI, installs the unique `com.vandam.ink.sdkcontracts` package and launches the production activity. Public SDK operations travel through compiled JavaScript, QuickJS, Rust/JNI and the actual Kotlin adapters. Observations return through production console messages in PID-filtered logcat; assertions live independently in the host runner.

Twenty-seven contracts cover app Rust and Ink sharing one packaged library, a real
app JNI call through that library, committed schema migration, competing SDK
updates, sibling subscription refresh, rejection of older schema readers,
persistence after a process restart, binary HTTP uploads and responses, redirect
replay and rewriting, incremental response reading through EOF, cancellation,
pre-aborted requests, manual and error redirect policies, HTTP error responses,
cookie isolation, credentials across origins, timeouts, stream uploads, durable
downloads (including 1,100 queued jobs and key conflicts), multipart managed-file slices, WebSocket protocol negotiation,
text and binary messages, and clean closure. Persistent connection contracts run
handlers in the background runtime with Secure storage credentials and a shared
store, check idempotent starts, ordered sends, binary decoding, recovery after a
server close, `reconnect`, `stop`, rejected offline sends, delivery from the
foreground service after pressing Home, and restoration after a force stop.

The controlled HTTP peer is a real local Bun server. Its expected request bytes are explicit, and response bytes are authored separately from the fixture's observations. The runner maps device loopback port 18765 to a dynamic host port, refuses an existing mapping or fixture installation, and uses the same per-device lock as the adapter suite. Request records, both process observations and build/device logs remain in ignored `.test-output/android-app/`.

The fixture APK, reverse mapping, local server and lock are removed in `finally`. Build caches and logs remain ignored. A forcibly terminated runner may require explicit cleanup before retrying. The runner does not start or stop the emulator.

This exercises development-app contracts. It does not establish release network policy, cross-process subscriptions, microphone/camera behaviour, physical Light Phone performance or renderer pixels. Stream tests verify content and EOF, without depending on network chunk boundaries. The concurrent-update test checks preservation of both writes without promising that a particular run must force a CAS conflict; the host data contracts separately exercise competing CAS attempts with the embedded backend.
