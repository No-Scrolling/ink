# Compiled programs

A release app contains no JavaScript engine. Ink compiles each JavaScript bundle to C with [Porffor](../../../vendor/porffor/INK-PATCH.md), then the Android NDK compiles that C into `libink_android.so`.

```sh
bun crates/ink-runtime/program/compile.js <bundle.js> <output.c> <name>
```

The output is one self-contained C file. It exports `const InkProgram ink_program_<name>` and nothing else.

- [`ink_program.h`](ink_program.h) defines the calls between a program and the Rust runtime. [`src/program.rs`](../src/program.rs) mirrors it.
- `compile.js` runs Porffor and adds the C entry points.
- `runtime/` holds the globals Ink provides, such as timers and `AbortController`. Porffor links only the ones a bundle uses.

All of a program's state is static. An app, a worker and an overlay are separate programs, so each has its own heap and globals. One program cannot run twice at the same time.
