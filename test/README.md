# Tests

Run host correctness checks from the repository root with the installed Rust toolchain, Bun and workspace dependencies:

```sh
bun run test
bun run test compiler
bun run test runtime scene --profile release
bun run test scene --filter prepending
bun run test android --serial emulator-5554
bun run test android-app --serial emulator-5554
bun run test visual --serial emulator-5554
bun run test conformance --engine compiled
bun run test web-platform --engine compiled
```

The default suites are `unit`, `compiler`, `sdk`, `runtime`, `scene`, `audio` and `packages`. `--profile` selects `ink-dev` (default) or `release`; `--filter` selects a Rust test-name substring or Bun test-name regular expression. A host suite selecting no tests fails. `--engine compiled` runs the `runtime`, `scene` and `packages` suites on apps compiled to machine code instead of QuickJS. Device suites are opt-in and require an explicit serial. The [conformance](conformance/README.md) and [Web Platform Tests](web-platform/README.md) suites are also opt-in. Run `bun run test --help` for available options.

Android suites also work with a headless emulator. Start `emulator -avd Light_Phone_III -writable-system -no-window`, wait for boot, then run the same commands with `--serial`. ADB still supplies input and captures rendered screenshots. The test runners leave emulator startup and shutdown to the caller.

| Suite | Production path and limits |
| --- | --- |
| `unit` | Existing Rust module checks, physically stored in `test/unit`. Private access remains attached to the owning crate. |
| `compiler` | Real JSX, routing and icon transforms; emitted output uses Ink's genuine helpers. Bun execution does not establish QuickJS behaviour. |
| `sdk` | Portable SDK data/validation contracts executed in Bun. Native IO and Android lifecycle require the integration suites. |
| `runtime` | Fixtures compiled by Ink's compiler, executed by `AppRuntime` in real QuickJS, including source/bytecode loading, lazy split-web loading, Rust database workers with the host embedded SQLite backend, encryption and direct runtime transport/lifetime checks. |
| `scene` | Compiled fixtures through QuickJS, React commits, `ReactTree`, layout and interaction, including navigation. No Vulkan, Android activity lifetime or physical display measurements. |
| `packages` | Popular npm packages through Ink's compiler and runtime, and memory over a long run. See `packages/README.md`. |
| `audio` | Production level/pitch processors with analytically known signal inputs. No microphone or playback-device claims. |
| `android` | Selected production Kotlin adapters on Android, using a separate fixture APK. See `android/README.md` for prerequisites and cleanup. |
| `android-app` | Public store, network, background and overlay SDKs through a real Android app, Rust/JNI and Kotlin, run by QuickJS or, with `--engine compiled`, from a release APK. Uses SQLite, a local HTTP server and process restarts. See `android/app.md`. |
| `conformance` | A slice of test262 on either engine, through Ink's compiler and `AppRuntime`. See [conformance/README.md](conformance/README.md). |
| `random` | Random programs that must give the same output on both engines. They run on their own with `bun test/random/run.ts` and `bun test/random/components.ts`. See [random/README.md](random/README.md). |
| `web-platform` | The Web Platform Tests for URLs and streams, bundled with `@ink/network` and run by `AppRuntime` on either engine. See [web-platform/README.md](web-platform/README.md). |
| `visual` | Saved pixels from the real Android renderer, compared with explicitly reviewed references. Requires prior approval; see `visual/README.md`. |

Native fixtures are compiled afresh before their selected suites. Rust profiles select native optimisation settings; fixture preparation uses production JavaScript bundling, compiling the web fixture with `INK_SPLIT_WEB=0` and `1`, and the other host fixtures with `0`. Device suites build development APKs, except `android-app --engine compiled`, which builds a release APK. The runner continues independent suites and Cargo targets after failures and returns a non-zero status if preparation or a suite fails.

`bun test` runs only the TypeScript suites; use `bun run test` to include Rust and QuickJS/scene integration. Direct Cargo integration runs require prepared fixtures:

```sh
bun test/native/prepare.ts runtime scene --profile ink-dev
cargo test --profile ink-dev -p ink-test --test runtime
```

Run logs, selected commands, source hashes and tracked changes go into ignored `.test-output/`. Fixture bundles remain in ignored `.ink/` directories; Cargo output remains in ignored `target/`. A dirty-tree hash inventory identifies inputs but is not a recoverable source snapshot: commit the source before making reproducibility claims. Generated evidence is not committed automatically.

Tests remove temporary compiler directories. The Android runner uninstalls its fixture APK and removes its device lock in `finally`. Build caches, fixture bundles and run logs remain ignored for reuse and diagnosis; they are not deleted after each run.

Each test must protect an observable contract, catch a realistic defect and use independently derived expectations. Suite notes record coverage and limitations. Existing checks were reviewed during migration; see `unit/README.md` and `compiler/README.md`.

These are correctness suites. They do not infer speed from elapsed test duration, and they do not add benchmark thresholds or unreviewed screenshot references.

Run `bun run bench` for the separate release-mode QuickJS/scene performance suite. It measures bound/React updates, list scaling and realistic rows, navigation/startup, conversation updates and typing under load, native playback clocks and idle behaviour. See [performance/README.md](performance/README.md) for measurement boundaries, contracts, saved baselines and alternating comparisons.

After approving visual references, select every suite explicitly:

```sh
bun run test unit compiler sdk runtime scene audio android android-app visual --serial emulator-5554
```
