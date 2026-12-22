# Web Platform Tests

`@ink/network` provides `URL`, `URLSearchParams` and streams. This suite runs the [Web Platform Tests](https://github.com/web-platform-tests/wpt) for them on either engine. Each test file is bundled with `@ink/network` and run by `AppRuntime`, as an app is.

## Run the suite

```sh
bun run test web-platform --engine quickjs
bun run test web-platform --engine compiled
```

The suite is not part of the default suites. Add `--filter TEXT` to run the files whose path contains the text.

A run fails when a test that is not listed in [`expected/`](expected) fails, or when a listed test passes. To update the lists, add `--update` to `bun test/web-platform/run.ts`, then move new entries under a heading that says why they fail.

## Vendored files

The files in `wpt/` come from commit `8c17bfeb3e66a2986be16b0e004f85ace68db647` of `web-platform-tests/wpt`, under the [3-Clause BSD License](wpt/LICENSE.md). They are not modified. They cover `url/` and `streams/`, without the tests that need a document, several realms, `postMessage` or garbage collection control.

[`harness.js`](harness.js) replaces `testharness.js`, and [`percent-encoding.any.js`](percent-encoding.any.js) adapts `url/percent-encoding.window.js`, which reads its results from a document. Two files are not from the Web Platform Tests: [`reachability.any.js`](reachability.any.js) checks that release bundles keep every API they can reach, and [`url-conversions.any.js`](url-conversions.any.js) checks how `URL.parse()` and `URL.canParse()` treat arguments they cannot convert.
