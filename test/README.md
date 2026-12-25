# Tests

Run host correctness checks from the repository root with the installed Rust toolchain, Bun and workspace dependencies:

```sh
bun run test
bun run test changed
bun run test compiler
bun run test runtime scene --profile release
bun run test scene --filter prepending
bun run test android --serial emulator-5554
bun run test android-app --serial emulator-5554
bun run test visual --serial emulator-5554
bun run test conformance
bun run test web-platform
bun run test leave-out
```

The default suites are `unit`, `compiler`, `sdk`, `runtime`, `scene`, `audio` and `packages`. `--profile` selects `ink-dev` (default) or `release`; `--filter` selects a Rust test-name substring or Bun test-name regular expression. A host suite selecting no tests fails. Suites that run an app compile it to machine code with the C flags of a release. `--engine quickjs` runs them on the engine of development builds instead. Device suites are opt-in and require an explicit serial. The [conformance](conformance/README.md), [Web Platform Tests](web-platform/README.md) and `leave-out` suites are also opt-in. Run `bun run test --help` for available options.

`bun run test changed` runs only the suites that the branch can break: those that read a file which differs from where the branch started, committed or not. In a worktree the branch starts at its closest commit in the main checkout or `origin/main`, and in the main checkout at its closest commit in its upstream or `origin/main`. `--base REF` names another. A suite that already passed on the same files, in any worktree of the repository, does not run again. The command includes `leave-out` and `web-platform`, and names `conformance` and the Android suites without running them when they may be affected. [`changed.ts`](changed.ts) lists what each suite reads; add the paths of a new suite or fixture there. A file that the list does not name runs every suite.

Android suites also work with a headless emulator. Start `emulator -avd Light_Phone_III -writable-system -no-window`, wait for boot, then run the same commands with `--serial`. ADB still supplies input and captures rendered screenshots. The test runners leave emulator startup and shutdown to the caller.

| Suite | Production path and limits |
| --- | --- |
| `unit` | Existing Rust module checks, physically stored in `test/unit`. Private access remains attached to the owning crate. |
| `compiler` | Real JSX, routing and icon transforms; emitted output uses Ink's genuine helpers. Bun execution does not establish QuickJS behaviour. |
| `sdk` | Portable SDK data/validation contracts executed in Bun. Native IO and Android lifecycle require the integration suites. |
| `runtime` | Fixtures compiled by Ink's compiler, executed by `AppRuntime`, including lazy split-web loading in development builds, Rust database workers with the host embedded SQLite backend, encryption and direct runtime transport/lifetime checks. |
| `scene` | Compiled fixtures through React commits, `ReactTree`, layout and interaction, including navigation. No Vulkan, Android activity lifetime or physical display measurements. |
| `packages` | Popular npm packages through Ink's compiler and runtime, and memory over a long run. See `packages/README.md`. |
| `audio` | Production level/pitch processors with analytically known signal inputs. No microphone or playback-device claims. |
| `android` | Selected production Kotlin adapters on Android, using a separate fixture APK. See `android/README.md` for prerequisites and cleanup. |
| `android-app` | Public store, network, background and overlay SDKs through a real Android app, Rust/JNI and Kotlin, from a release APK or, with `--engine quickjs`, a development one. Uses SQLite, a local HTTP server and process restarts. See `android/app.md`. |
| `conformance` | A slice of test262 on either engine, through Ink's compiler and `AppRuntime`. See [conformance/README.md](conformance/README.md). |
| `random` | Random programs that must give the same output on both engines. They run on their own with `bun test/random/run.ts` and `bun test/random/components.ts`. Add `--specialised` to `run.ts` to compare programs before and after `specialise.ts`. See [random/README.md](random/README.md). |
| `leave-out` | Many small apps with one element or property each, bundled as releases. Each runs with everything and then without what its release leaves out, and must draw and do the same. It compares scenes and events, not pixels. It takes about 20 seconds. |
| `web-platform` | The Web Platform Tests for URLs and streams, bundled with `@ink/network` and run by `AppRuntime` on either engine. See [web-platform/README.md](web-platform/README.md). |
| `visual` | Saved pixels from the real Android renderer, compared with explicitly reviewed references. Requires prior approval; see `visual/README.md`. |

Native fixtures are bundled and compiled to C afresh before their selected suites, as many at a time as there are processors. [`native/machine-code.ts`](native/machine-code.ts) keeps what the C compiler makes in `/tmp`, for every checkout, and compiles a program again only if its C, the flags or the C compiler changed. Rust profiles select native optimisation settings; fixture preparation uses production JavaScript bundling, compiling the web fixture with `INK_SPLIT_WEB=0` and `1`, and the other host fixtures with `0`. Device suites build development APKs, except `android-app`, which builds a release APK unless it is given `--engine quickjs`. The runner continues independent suites and Cargo targets after failures and returns a non-zero status if preparation or a suite fails.

Runs of the tests share the processors, from every checkout on the computer. Each piece of work waits for a turn, of which there are as many as processors, and a suite that shares out processors itself waits for four and takes the others that are free. A run that has waited for five seconds says so. [`turns.ts`](turns.ts) holds the turns as file locks, which end with their process. Run a new suite's heavy work through `withTurn`, and pass `env: process.env` to the processes it starts. Android suites take turns for their builds, and wait for the device while another run has it. Benchmarks take no turns.

Direct `bun test`, Cargo and `ink build` commands take no turns either, unless `bun run turn` starts them:

```sh
bun run turn cargo build --profile ink-dev -p ink-cli
bun run turn --jobs 2 --minutes 30 bun test/random/components.ts
```

It runs the command at the root of the repository once `--jobs` turns are free, which is 4 by default, and tells Cargo and Gradle to use no more. It stops the command and what it started after `--minutes`, which is 15 by default. `bun run test` and `test/random/run.ts` take turns themselves, so start them directly.

Install [mbx](https://mr-boxington.jdx.dev) to compile each Rust crate once for all worktrees. `bun run test` and `bun run turn` use it through [`scripts/cache/cargo`](../scripts/cache/cargo), only for what runs on this computer. Android builds do without it, because it would replace the wrapper that makes releases target the Light Phone.

`bun test` runs only the TypeScript suites; use `bun run test` to include Rust and scene integration. Direct Cargo integration runs require prepared fixtures:

```sh
bun test/native/prepare.ts runtime scene --profile ink-dev
cargo test --profile ink-dev -p ink-test --test runtime
```

Run logs, selected commands, source hashes and tracked changes go into ignored `.test-output/`. Fixture bundles remain in ignored `.ink/` directories; Cargo output remains in ignored `target/`. A dirty-tree hash inventory identifies inputs but is not a recoverable source snapshot: commit the source before making reproducibility claims. Generated evidence is not committed automatically.

Tests remove temporary compiler directories. The Android runner uninstalls its fixture APK in `finally`. Build caches, fixture bundles and run logs remain ignored for reuse and diagnosis; they are not deleted after each run.

Each test must protect an observable contract, catch a realistic defect and use independently derived expectations. Suite notes record coverage and limitations. Existing checks were reviewed during migration; see `unit/README.md` and `compiler/README.md`.

These are correctness suites. They do not infer speed from elapsed test duration, and they do not add benchmark thresholds or unreviewed screenshot references.

Run `bun run bench` for the separate release-mode performance suite. It measures bound/React updates, list scaling and realistic rows, navigation/startup, conversation updates and typing under load, native playback clocks and idle behaviour. See [performance/README.md](performance/README.md) for measurement boundaries, contracts, saved baselines and alternating comparisons.

After approving visual references, select every suite explicitly:

```sh
bun run test unit compiler sdk runtime scene audio android android-app visual --serial emulator-5554
```
