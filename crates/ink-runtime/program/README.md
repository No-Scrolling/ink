# Compiled programs

A release app contains no JavaScript engine. Ink compiles each JavaScript bundle to C with [Porffor](../../../vendor/porffor/INK-PATCH.md), then the Android NDK compiles that C into `libink_android.so`.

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

## Shared code

For an app with a worker or overlay, `ink-compiler` also links the entries into chunks that they share, and `compile.js` takes the `program.json` it writes instead of the bundles. Each module is compiled once. An instance evaluates its entry's modules in the order that the entry's own bundle would, which the order of the chunks does not give. Porffor's module linker keeps the entries' names apart.

An app which loads a module on demand has no `program.json`, so its bundles are compiled side by side and share only the runtime and built-ins.

## Stopping

A program ends when the host stops it, even inside a loop that never yields. Every function and loop compares the stack pointer with the instance's limit, and `interrupt` raises the limit from another thread.

## Instances

`create` returns an instance of a program. Everything a run writes, from globals to the collector's tables, belongs to it, so any number of instances can run one program at once. [`state.js`](state.js) moves each of the C's variables into the instance's block, which keeps the variable's name. It refuses to compile a variable it cannot move, such as a function's `static`.

On arm64 the running instance's block is in `x28` and its heap in `x27`. Every file linked with a program is compiled with `-ffixed-x27 -ffixed-x28`, and every entry from the host sets both registers and restores them. Other hosts use thread-local variables.
