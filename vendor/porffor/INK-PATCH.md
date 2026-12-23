# Ink's Porffor copy

Source: https://github.com/CanadaHonk/porffor at `728a70c372c220cd3ec22f6e274879825e5198c5`, licensed under MIT.

Only `compiler/` is kept. Ink supplies its own runtime modules and C entry points
from `crates/ink-runtime/program`, so Porffor's Node.js runtime, its command line,
and its uWebSockets and Ada integrations are left out.

After changing a file in `compiler/builtins`, regenerate `builtins_precompiled.js`:

```sh
bun vendor/porffor/compiler/precompile.js
```

`compiler/index.js` is Ink's own. It replaces Porffor's driver with the one function
that `precompile.js` calls.

## Changes

Changes marked "library" apply only with `Prefs.library`, which `compile.js` sets.

### Output that links into a library

- Library: functions and `porf_static_end` are `static`, so several programs link together.
- Library: there is no `main`. Data is never mapped from the executable's file, and
  the collector does not take `__executable_start` for the program's image.
- `PORF_HEAP_LIMIT` can be set before the runtime.
- Library: every function checks the stack, so deep recursion throws a `RangeError`
  instead of crashing.
- Library: the top level does not drain the promise queue. The host runs the jobs.
- With `Prefs.interruptible`, every loop calls `porf_interrupt_check`, which the host
  defines, so it can end a program that never yields.
- The arena gives the heap it maps to `PORF_MAP`, so a host which keeps `porf_mem` in a
  register can set it. The flag that stops an uncaught error reporting itself
  is a file variable, so a host can give each instance of a program its own.
- With the `segments` parse option, a comment naming a segment starts it. A program's
  `_entries` lists the segments of each entry in order, and the program evaluates the
  entry that `ink_entry` holds. Statements outside a segment run for every entry.

### Globals that match the previous engine

- Library: `console` and `performance` come from Ink's runtime modules.
- Library: `navigator` does not exist.
- The `noPolyfills` parse option leaves out the `Temporal` and `Intl` polyfills.
- `String.prototype.localeCompare` compares NFC forms by code point, and
  `String.prototype.normalize` normalises. Before, one compared UTF-16 code units and
  the other returned its input. Both call functions that `program/unicode.c` defines,
  so this copy of Porffor no longer builds them on its own.

### Fixes for bundles

- The `classicScript` parse option treats the entry as a script, not a CommonJS
  module. A bundle that mentions `module.exports` no longer gets `module`, `exports`
  or Node's module system.
- The `keepMembers` parse option keeps every object and class member in runtime
  modules. The linker removed members that only the host or `JSON.stringify` reads.
- `RegExp.prototype.source` escapes patterns with characters above U+00FF. It read them
  as one byte each, which broke patterns built from another pattern's source.
- Library: `Function` never compiles its argument strings. It compiled literal ones, so a probe
  such as `new Function("")` succeeded and the program then failed on the first other string.
- Arithmetic on values of unknown type no longer makes a local a number in a program that
  uses BigInt. Such a local passed to a function arrived as a number, so curve25519
  signatures failed to verify.
- `Date.prototype.toLocaleString`, `toLocaleDateString` and `toLocaleTimeString` write the
  numeric en-US forms. They repeated `toString`, so an app showed weekdays and time zones.
- `compile.js` compiles a bundle as strict code, as QuickJS runs it. Before, a write
  to a frozen object was silently ignored.
- Frozen arrays refuse writes, deletes and redefinitions of their elements, and
  arrays which are not extensible refuse new indices. Before, `array[0] = value`
  changed a frozen array.
- `Reflect.set` returns false for a refused write and lets a setter throw. Before,
  it returned true for a read-only property and caught every exception.
- A regular expression group under `+`, `*` or `{n,}` repeats without limit.
  Before, it stopped after 65,535 times and the match silently failed.
- A test comparing two literals with `==` or `!=` is folded with those operators.
  Before, `if (true == 1)` compiled to its `else` branch.
- `BigInt()` ignores whitespace around a string and reads an empty one as zero,
  and `JSON.stringify` calls `BigInt.prototype.toJSON`. Both threw before.
- A BigInt literal used as a property key names it by its decimal digits.
  Before, the compiled program crashed.
- `Reflect.construct` reads an array-like argument list as `Reflect.apply` does.
  Before, one that was not an array could crash the program.
- `(a?.b)()` compiles, and calls `b` with `a` as `this`. Before, the compiler
  itself failed on it.
- A template tag receives the same frozen strings object each time its call site
  runs, so libraries can cache by it. Before, every call built a new one.
- `BigInt.asIntN` and `BigInt.asUintN` wrap exactly at any width. Before,
  `asIntN(64, 2n ** 63n)` stayed positive and widths past 53 bits lost digits.
- `Reflect.set` on a typed array returns true for any integer index, in range or
  not.
- A top-level or function-body function in strict code is hoisted like a `var`.
  Before, sharing its name with a `var` threw at run time or kept the function.
- A negative BigInt is truthy. Before, `-5n ? a : b` chose `b`.
- A function declared after a `var` of the same name is kept. Before, calling it
  threw a `TypeError`.
- An indexed write to an array with an underlying object stays inline unless the
  array is frozen or closed, or the element is an accessor or read-only.
- A function value cached for an activation has a key of its own. It was the function's
  source position, or its index without one, so two functions could share a cache and one
  was read as the other. mobx's decorators failed with `Target is a non-object` when the
  layout of the program changed.
- A class or lexical binding in a loop which a closure reads before its declaration is
  boxed when its block is entered. Before, a constructor which used its class's name,
  or a function which used a later `const`, class or function-captured binding of the
  loop body, saw undefined and threw a `TypeError`. Destructured bindings are boxed like
  plain ones, so a closure no longer reads a previous iteration's value or misses a write.
- A class generated twice, as `for`-`in` does with its body, adds its field
  initialisers to the constructor once. Before, a class with private members threw.
- A private method of a class in a loop is filled into the snapshots which its
  constructor and other private methods took before it existed.
- `Set` and `Map` store a `-0` key as `+0`. Before, it could be read back as `-0`.

### Smaller programs

- Library: `porf_thk` only dispatches. A function which no code names directly takes
  its signature and needs no wrapper, and no body is inlined into it, so the C compiler's
  time grows with the program instead of faster. `porf_thk` checks the stack for them.
- A compiled store into a container tests one bound on the value's type and calls the
  write barrier. Each store held the whole barrier and a test of five types.
- A read such as `value.buffer` or `value.size` on a value of unknown type includes each
  prototype getter only when its type is used. Each was included in every program, and
  what it returns then became a used type too.
- A function which no code outside the dropped ones names or makes a value of is not
  written. Such functions, mostly the methods of builtin objects nothing creates, stayed
  because `porf_thk` named them.
