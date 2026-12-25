# Package tests

Run popular npm packages through Ink's compiler and runtime:

```sh
bun run test packages
bun run test packages
```

Each directory in `apps/` is an Ink app. It runs checks and posts each result, and the harness compares them with `expected.json`. Expected results come from each package's documentation, a specification or a calculation by hand. Do not copy them from a run.

Dependencies are pinned in this directory's `package.json` and `bun.lock`, so they stay out of Ink's workspace. The suite installs them without lifecycle scripts.

## Apps

The packages differ in how they use JavaScript.

| App | Package | What it exercises |
| --- | --- | --- |
| `effect_core`, `effect_concurrency`, `effect_stream`, `effect_schema`, `effect_react` | Effect | Generators, fibres, scopes, transactions, streams, schemas and a React component |
| `zod`, `zod_published` | Zod | Schemas, and Zod's own test files |
| `valibot` | Valibot | Function composition |
| `immer` | Immer | Proxies, `Map`, `Set` and patches |
| `zustand`, `xstate`, `mobx` | Zustand, XState, MobX | Stores, state machines, and classes with standard decorators |
| `query` | TanStack Query | Promises, timers and private fields |
| `rxjs` | RxJS | Class hierarchies and schedulers |
| `date_fns` | date-fns | `Date` and time zones |
| `lodash` | lodash | CommonJS written for ES5 |
| `markdown`, `htmlparser`, `entities`, `linkify` | markdown-it, htmlparser2, entities, linkify-it | Regular expressions and wide characters |
| `hashes`, `curves`, `decimal` | @noble/hashes, @noble/curves, decimal.js | Typed arrays, BigInt and number arithmetic |
| `fflate` | fflate | Bit manipulation on typed arrays |
| `ids` | uuid, nanoid | Randomness |
| `time_zones` | Luxon, Day.js, @date-fns/tz, Effect | Time zones and languages that packages read from `Intl`. Runs on macOS only, whose ICU library Ink uses. |
| `polyglot` | node-polyglot | Messages and plurals |
| `fuse` | Fuse.js | Fuzzy search |
| `dayjs` | Day.js | Methods found by names put together as the app runs |
| `jszip` | JSZip | Scripts in the UMD style, and timers that stand in for `setImmediate` |
| `markdown_ast` | micromark, remark | Packages with different files for a page and for a worker |
| `io_ts` | io-ts, fp-ts | Curried functions, and classes that bind their own methods |
| `flexsearch` | FlexSearch | `import()` of a Node.js module |
| `immutable` | Immutable.js | Tries, hashing and lazy sequences |
| `graphql` | GraphQL.js | A parser, a type system and asynchronous execution |
| `chevrotain` | Chevrotain | Parsers that run their own rules to learn the grammar |
| `redux` | Redux Toolkit | Immer, thunks and middleware |
| `d3` | d3-array, d3-scale, d3-shape | Functions that carry their settings as methods |
| `longevity` | Effect and React | Repeated work over a long time |

`zod_published` runs Zod's test files through a small stand-in for Vitest in `vitest.js`. `expected.json` lists each test that fails, by reason. A listed test that passes fails the suite, so remove it from the list.

## Memory over time

`test/native/tests/longevity.rs` asks one app for 200 rounds of fibres, subscriptions, timers, promises, map churn, strings, typed arrays and React updates. The process's memory late in the run must be within 24 MiB of its memory early in the run. To run more rounds and read the round and pause times:

```sh
bun test/native/prepare.ts packages
INK_ROUNDS=4000 cargo test --profile ink-dev -p ink-test --test longevity -- --nocapture
```

## What does not work

Ink's runtime is neither Node.js nor a browser.

- A package that needs Node's APIs does not run.
- `crypto`, `URL`, `Buffer` and `File` are not provided. `@ink/network` provides `URL`. Packages that need randomness must be given a source of it.
- `Intl` has no `ListFormat`, `Segmenter`, `DisplayNames`, `Locale` or `DurationFormat`. For example, `Duration.toHuman()` in Luxon needs `Intl.ListFormat` and throws.
- Compiled apps cannot evaluate strings, so `eval` and `new Function` throw. This affects `_.template` in lodash, `compile` in `@messageformat/core`, `z.compile` in Zod, Ajv, Nunjucks, AlaSQL, and Handlebars templates that are not compiled beforehand.
- Release bundles are minified, which renames classes and functions. Do not rely on `constructor.name`.
