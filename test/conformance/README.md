# Language conformance

Compiled apps do not contain a JavaScript engine, so this suite uses [test262](https://github.com/tc39/test262), the ECMAScript conformance suite, to record which parts of the language Ink supports.

## Run the suite

Fetch the pinned test262 commit, then run the suite on each engine:

```sh
bun test/conformance/fetch.ts
bun run test conformance
bun run test conformance --engine quickjs
```

The suite is not part of the default suites. On a 12-core Mac, QuickJS takes under a minute. The compiled engine takes two to three minutes. Later runs are faster in every worktree of the repository, because only tests whose generated C changed are built and run again. When none changed, a run takes about 30 seconds.

Add `--filter TEXT` to run the tests whose path contains the text.

The runner uses as many jobs as there are processors. To change that, add `--jobs N` to `bun test/conformance/run.ts`. Each job is a process, [`worker.ts`](worker.ts), that compiles, builds and runs one group of tests after another. Compiled tests share a library in groups of up to 60, because macOS takes a while to check each new library. The slowest groups start first, so that no job is left with one at the end.

The tests in `test/intl402` need locale data, so they pass only on macOS.

## What the suite checks

- [`slice.ts`](slice.ts) lists what is in the slice, and gives a reason for every exclusion.
- [`expected/`](expected) lists the tests that fail on each engine, under a `#` line that gives the reason.
- A run fails when a test that is not listed fails, or when a listed test passes. The lists only change on purpose.

Thirty compiled tests share a program, because most of a program is the runtime. Each test is an entry of it, as the worker of an app is, with a heap and a process of its own. A test that fails in a shared program runs again alone, and that result counts.

Sharing can hide a mistake in what the compiler leaves out, because one test can bring in what another lacks. The tests in `expected/` and one other in 20 are therefore always alone. To run every test alone, add `--alone`:

```sh
bun test/conformance/run.ts --alone
```

Each test runs in its own process, so a crash or a hang fails only that test. Both engines run tests as strict code, which is how they run apps.

Compiled tests build with `-O0` and the fastest of clang's code generators to save time. The same one in 20 also builds with the flags of release apps, and a run fails if a test gives another result with those. Add `--release` to build every test with the release flags:

```sh
bun test/conformance/run.ts --release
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
bun test/conformance/run.ts --update
```

This removes the tests that now pass and adds new failures under `# Unsorted`. Move those to a group that says why they fail.

Do not exclude a test from the slice because it fails.

## Treat the tests as untrusted

Git ignores `test262/`. Do not commit the tests, and only run them through the scripts in this folder.
