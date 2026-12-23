# Language conformance

Compiled apps do not contain a JavaScript engine, so this suite uses [test262](https://github.com/tc39/test262), the ECMAScript conformance suite, to record which parts of the language Ink supports.

## Run the suite

Fetch the pinned test262 commit, then run the suite on each engine:

```sh
bun test/conformance/fetch.ts
bun run test conformance --engine quickjs
bun run test conformance --engine compiled
```

The suite is not part of the default suites. On a 12-core Mac, QuickJS takes under a minute. The compiled engine takes about 80 minutes the first time. Later runs take about 20 minutes, because only tests whose generated C changed are built and run again.

Add `--filter TEXT` to run the tests whose path contains the text.

The runner uses five jobs. Add `--jobs N` to `bun test/conformance/run.ts` to change that. Compiled tests share a library in groups of ten, because macOS takes a while to check each new library. Each test still compiles on its own, the way an app does, and runs its own program in its own process.

## What the suite checks

- [`slice.ts`](slice.ts) lists what is in the slice, and gives a reason for every exclusion.
- [`expected/`](expected) lists the tests that fail on each engine, under a `#` line that gives the reason.
- A run fails when a test that is not listed fails, or when a listed test passes. The lists only change on purpose.

Each test runs in its own process, so a crash or a hang fails only that test. Both engines run tests as strict code, which is how they run apps.

Most compiled tests build with `-O0` to save time. One test in 20 also builds with the flags of release apps, and a run fails if the two builds disagree. Add `--release` to build every test with the release flags:

```sh
bun test/conformance/run.ts --engine compiled --release
```

## Check what a release leaves out

[`specialise.ts`](../../crates/ink-runtime/native/specialise.ts) leaves out of a bundle what its own calls show can never happen. Run the same slice in Bun before and after that pass, which takes under a minute:

```sh
bun test/conformance/specialise.ts
```

Every test that Bun passes must still pass after it.

## Change the expected failures

After you fix a rule, or change the pinned commit, update the lists:

```sh
bun test/conformance/run.ts --engine compiled --update
```

This removes the tests that now pass and adds new failures under `# Unsorted`. Move those to a group that says why they fail.

Do not exclude a test from the slice because it fails.

## Treat the tests as untrusted

Git ignores `test262/`. Do not commit the tests, and only run them through the scripts in this folder.
