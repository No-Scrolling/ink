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

The host compiles the output with one C compiler and no extra libraries but `libm`. A program uses at most 128 MiB of heap and 1 MiB of stack below the frame that entered it.

All of a program's state is static. An app, a worker and an overlay are separate programs, named `app`, `worker` and `overlay`, so each has its own heap and globals and they run at once on different threads. One program cannot run twice at the same time.
