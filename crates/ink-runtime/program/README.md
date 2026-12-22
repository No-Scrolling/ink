# Compiled programs

A release app contains no JavaScript engine. Ink compiles each JavaScript bundle to C with [Porffor](../../../vendor/porffor/INK-PATCH.md), then the Android NDK compiles that C into `libink_android.so`.

```sh
bun crates/ink-runtime/program/compile.js <bundle.js> <output.c> <name> [--interruptible]
```

`<name>` is a C identifier of at most 11 characters. An `--interruptible` program ends when the host stops it, even inside a loop that never yields. It checks the host's flag in every loop and function call, so Ink uses it for workers and overlays, which stop while the app's process lives on.

The bundle runs in strict mode, as the modules it comes from do.

The output is one self-contained C file. It exports `const InkProgram ink_program_<name>` and nothing else.

- [`ink_program.h`](ink_program.h) defines the calls between a program and the Rust runtime. [`src/program.rs`](../src/program.rs) mirrors it.
- `compile.js` runs Porffor and adds the C entry points.
- `runtime/` holds the globals Ink provides, such as timers and `AbortController`. Porffor links only the ones a bundle uses.

The host compiles the output with one C compiler and no extra libraries but `libm`. On arm64 it must pass `-ffixed-x27 -ffixed-x28`. A program uses at most 128 MiB of heap and 1 MiB of stack below the frame that entered it.

An app, a worker and an overlay are separate programs, named `app`, `worker` and `overlay`, so each has its own heap and globals and they run at once on different threads.

## Instances

`create` returns an instance of a program. Everything a run writes, from globals to the collector's tables, belongs to it, so any number of instances can run one program at once. [`state.js`](state.js) moves each of the C's variables into the instance's block, which keeps the variable's name. It refuses to compile a variable it cannot move, such as a function's `static`.

On arm64 the running instance's block is in `x28` and its heap in `x27`. Every file linked with a program is compiled with `-ffixed-x27 -ffixed-x28`, and every entry from the host sets both registers and restores them. Other hosts use thread-local variables.
