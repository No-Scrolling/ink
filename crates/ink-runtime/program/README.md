# Compiled programs

A release app contains no JavaScript engine. Ink compiles its JavaScript to C with the [native compiler](../native/README.md), then the Android NDK compiles that C into `libink_android.so`.

This directory defines what a program must provide, and holds the previous compiler, which uses [Porffor](../../../vendor/porffor/INK-PATCH.md). Set `INK_COMPILER=porffor` to use it.

```sh
bun crates/ink-runtime/program/compile.js <app.js> <output.c> <name> [worker=<bundle.js>] [overlay=<bundle.js>]
```

`<name>` is a C identifier of at most 11 characters.

The bundle runs in strict mode, as the modules it comes from do.

To see why a function is in a program, set `INK_WHY` to its name, or to a prefix followed by `*`. The compiler prints the chain of references from the top level to each match.

```sh
INK_WHY='__Porffor_regex*' bun crates/ink-runtime/program/compile.js <bundle.js> <output.c> app
```

The output is one self-contained C file. It exports `const InkProgram ink_program_<name>` and nothing else.

- [`ink_program.h`](ink_program.h) defines the calls between a program and the Rust runtime. [`src/program.rs`](../src/program.rs) mirrors it.
- `compile.js` runs Porffor and adds the C entry points.
- `runtime/` holds the globals Ink provides, such as timers and `AbortController`. Porffor links only the ones a bundle uses.

The host compiles the output with one C compiler and no extra libraries but `libm`. On arm64 it must pass `-ffixed-x27 -ffixed-x28`. A program uses at most 128 MiB of heap and 1 MiB of stack below the frame that entered it.

A release compiles the app, its worker and its overlay into one program, so that they share the runtime and the built-ins. `create` takes the entry to evaluate, and each instance evaluates only that entry's code, with its own heap and globals. A patch to a built-in prototype in one bundle costs the others the fast paths that depend on it, but they do not see the patch.

## Values

Commits, events, native calls and every other message between a program and the Rust runtime are values in a binary form. [`ink-protocol`](../../ink-protocol/src/binary.rs) reads and writes it, and so do the native compiler's [`values.c`](../native/runtime/values.c) and [`runtime/values.js`](runtime/values.js). A value is a tag byte, then:

| Tag | Value | What follows |
| --- | --- | --- |
| 1, 2, 3 | `null`, `false`, `true` | Nothing |
| 4 | Integer from 0 to 2^53 | The integer as a varint |
| 5 | Integer from -2^53 to -1 | `-n - 1` as a varint |
| 6 | Any other finite number | An f64, little-endian |
| 7 | String | Its length in bytes as a varint, then UTF-8 |
| 8 | Array | Each item's value, then a 0 byte |
| 9 | Object | For each property, its name's length plus one as a varint, the name in UTF-8 and its value, then a 0 byte |

A varint holds seven bits in each byte, lowest first, and sets the top bit of every byte but the last. Values nest at most 512 deep.

A value holds what `JSON.stringify` followed by `JSON.parse` would give. A writer applies `toJSON`, leaves out properties which are `undefined`, functions or symbols, writes them as `null` in arrays, writes non-finite numbers as `null` and replaces unpaired surrogates with U+FFFD. A BigInt or a cycle throws a `TypeError`.

## Shared code

For an app with a worker or overlay, `ink-compiler` also links the entries into chunks that they share, and `compile.js` takes the `program.json` it writes instead of the bundles. Each module is compiled once. An instance evaluates its entry's modules in the order that the entry's own bundle would, which the order of the chunks does not give. Porffor's module linker keeps the entries' names apart.

An app which loads a module on demand has no `program.json`, so its bundles are compiled side by side and share only the runtime and built-ins.

## Stopping

A program ends when the host stops it, even inside a loop that never yields. Every function and loop compares the stack pointer with the instance's limit, and `interrupt` raises the limit from another thread.

## Instances

`create` returns an instance of a program. Everything a run writes, from globals to the collector's tables, belongs to it, so any number of instances can run one program at once. [`state.js`](state.js) moves each of the C's variables into the instance's block, which keeps the variable's name. It refuses to compile a variable it cannot move, such as a function's `static`.

On arm64 the running instance's block is in `x28` and its heap in `x27`. Every file linked with a program is compiled with `-ffixed-x27 -ffixed-x28`, and every entry from the host sets both registers and restores them. Other hosts use thread-local variables.
