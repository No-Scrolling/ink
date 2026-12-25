# Native compiler

This compiler turns an app's JavaScript into C that is small and fast. The result links into the app's library, so an app contains no JavaScript engine.

```sh
bun crates/ink-runtime/native/compile.ts <app.js> <output.c> <name> [worker=<bundle.js>] [overlay=<bundle.js>]
```

`<name>` is a C identifier of at most 11 characters. The first argument can also be the `program.json` that `ink-compiler` writes for an app whose worker or overlay shares modules with it. [`program/README.md`](../program/README.md) describes the calls and values between a program and the Rust runtime.

The output only runs on arm64, and every file linked with it must be compiled with `-ffixed-x27 -ffixed-x28`. Compile the output itself with `-fno-strict-float-cast-overflow` too, because the program relies on what arm64 does with a number that no integer can hold.

## How it works

| File | What it does |
| --- | --- |
| [`specialise.ts`](specialise.ts) | Leaves out of a bundle what its own calls show can never happen. `ink-compiler` runs it, and learns from it which native code the app needs |
| [`flow.ts`](flow.ts) | Follows every value through a program, for `specialise.ts` to learn what an expression can be and which functions never run |
| [`members.ts`](members.ts) | Finds the names that a script reads, so that `specialise.ts` can leave out the members of Ink's own classes that none of them names. A method that is only called by a name made at run time is left out |
| [`compile.ts`](compile.ts) | Runs the steps below and writes one C file |
| [`link.ts`](link.ts) | Joins the bundles, or the chunks that they share, and the globals in `modules/` into one script |
| [`scope.ts`](scope.ts) | Finds what each name refers to, where its value lives and what each closure captures |
| [`lower.ts`](lower.ts) | Finds the types of variables, parameters and results, and writes the C of each function |
| [`library.ts`](library.ts) | Links the parts of the runtime that the program uses |
| [`spelled.ts`](spelled.ts) | Finds which built-in members a program can name with text that it joins as it runs, such as `date["set" + part]`, so that `library.ts` links those too |
| [`constructors.ts`](constructors.ts) | Finds whether a program only looks at the constructors that it gets from `constructor`, so that `library.ts` can leave out their code |
| [`regexp.ts`](regexp.ts) | Compiles each regular expression literal to a program which the app holds as constant data |
| [`parse.ts`](parse.ts) | Parses JavaScript with [Oxc](https://oxc.rs) |
| [`emoji.ts`](emoji.ts) | Lists the strings of properties such as `\p{RGI_Emoji}`, from [`emoji.json`](emoji.json) |
| [`modules/`](modules) | The globals that Ink writes in JavaScript, such as `AbortController`, `structuredClone` and `Intl` |
| [`runtime/`](runtime) | Values, memory, objects and built-in functions, in C |

- A component or function whose every use is in sight is only given what is written there. A property that no element sets is `undefined`, so what depends on it goes, and with it the native code for a picture in a row or a link in a text.
- `flow.ts` starts from nothing, and adds what a function can be given once something that runs calls it. It goes through the program again until a whole pass adds nothing, and only then does what it says hold. It must know everything that can set a value, so an object that code out of sight can reach counts as holding anything.
- In `flow.ts`, an empty value removes code, so it needs a reason. A built-in, property or piece of syntax without a rule gives anything. A rule that gives nothing for a call that has arguments counts as giving anything too, unless `passing` lists it. To add a rule, state everything that the function can give, holes included. `test/compiler/flow-rules.ts` calls every built-in in Bun and compares.
- A value is 64 bits: a double, or a tag and a pointer. See [`runtime/ink.h`](runtime/ink.h).
- Objects made alike share a shape, which says where their properties are.
- The heap does not move objects. It finds pointers on the stack by looking at every word, so C code can hold values in ordinary variables.
- Generators and async functions run on stacks of their own, so their code is compiled like any other function. Calls to the host always run on the thread's own stack.
- Types are worked out for the whole program from what the code does. TypeScript types are not used, because nothing checks them when the app runs.
- A condition that the types settle, such as `typeof Map === "function"`, is answered by the compiler, and code that it rules out is not in the app.
- A component compiled by React Compiler reads and writes its memo slots like variables. `__inkSlots` in [`compiler-runtime.ts`](../../../packages/ink/src/compiler-runtime.ts) promises that nothing else holds the array.
- The program names its functions, object literals and strings by number, and tables in the output say what each one is. A number is one instruction, where an address takes two.
- Calls that read a property go through a register, `js_read` in [`runtime/ink.h`](runtime/ink.h). They are the commonest calls, and this makes them the same instruction, which compresses well.
- A built-in member is linked if its name is in the program, or fits text that the program joins. A name that comes from elsewhere, such as from a file, finds only members that something else names.
- `value.constructor` can give the constructor of any built-in object. A program that only compares it, or reads its `name` or `prototype`, gets one without code. A call to a constructor that such a program finds by a name from elsewhere throws a `TypeError`.
- `localeCompare` asks the host, which has the device's ICU. A call that can have a locale or options also links [`modules/collator.js`](modules/collator.js), which works out what they mean.
- `import()` of a module that is not in the bundle gives a promise that rejects.
- A global from `modules/` is linked if the program names it, or may look for it on the global object. `link.ts` follows `globalThis` through variables. Where it cannot, as when a function takes the object, the program may look for any global that it has as text or as the name of a property.
- `Intl` has only the constructors that the program may look for, which `link.ts` finds in the same way. To add one, write a module in `modules/` and list its name in `intlMembers`.
- `toLocaleString` and its like are C functions that call JavaScript in `modules/dates.js` and `modules/numbers.js`. A program that names only `toLocaleTimeString` is linked without numbers, and one that never mentions `Date` without dates. `ink-compiler` asks `link.ts` the same question to choose the Kotlin of a release.
- A regular expression goes back and tries again, as most engines do. A search that has gone back far more often than its text is long starts to keep track of the states it has been in, so that a pattern such as `/(a+)+$/` does not take for ever. A state has at most 126 bits, so a pattern with many back references can still take that long. The host can stop it.
- An app cannot compile code while it runs. `new Function` and `eval` throw an error when they are given source code.

To see why a program contains something, set `INK_WHY` to a function of the runtime, a property such as `.normalize` or a prototype such as `PROTO_REGEXP`. The compiler prints the chain of references that leads to it. Set `INK_TIME=1` for `ink check` or `ink build` to print how long each step took.

## Errors

- Making an error scans the stack for words that follow a call in the library, and keeps up to 32 of them. A release has neither unwind tables nor frame pointers, so some of those words are left over from earlier calls.
- `error.stack` writes them as `at ink <build ID> <places>`. A place is the address over 4, above 12 bits of how many words into the stack it was.
- `ink trace` reads them with [`symbols.ts`](../../ink-cli/src/symbols.ts). The symbols of a release hold the call frame information, which shows which of the places are calls that were running.
- A value that is not an error has nowhere to keep places, so the instance holds those of the last one that was thrown.
- `ink-compiler` writes `<bundle>.sources.json`, which says which line of the app each part of a bundle comes from. `lower.ts` ends each line of C with `//@` and a place in the program, and `compile.ts` turns that into `#line`. It also gives functions back the names that the bundler numbered or shortened.
- `runtime/show.c` writes what `console` says of a value. `src/host.js` does the same for development builds. A program that never names `console` is linked without it.

## Write runtime code

`library.ts` reads the C files as a list of top-level definitions and keeps those that the program reaches. This has some consequences:

- Do not write prototypes. The linker adds one for each function.
- Start each definition in the first column, and end it on a line that ends with `}` or `;`.
- Name a property key `A_name`, a string constant `TEXT(name)` and a well-known symbol `SYM_name`. The linker makes the ones that are used. For text that is not an identifier, use `str_latin`.
- End a line with `//? MAP` to leave it out of programs that cannot make an object with the prototype `PROTO_MAP`. Use this wherever shared code handles one kind of object. End it with the name of a runtime function to keep it only in programs that link that function.
- Do not give a local variable the name of a runtime function, because the linker would link that function.
- Do not use `S` or `js_read` in a callback of the C library, such as `qsort`. The library may use their registers.
- Call the host with `HOST(name, …)`.

A comment above a function says which property it is. The function is linked once the program contains that property's name:

```c
//: Array.prototype.at(1) *
static Value array_at(Function* f, Value self, u32 argc, const Value* argv) {
```

The number is the function's `length`. The letters after it are the kinds of value it can return, which the compiler relies on: `U` undefined, `N` null, `B` boolean, `I` a whole number that fits 32 bits, `D` any number, `S` string, `Y` symbol, `G` BigInt, `A` array, `F` function, `O` another object, and `*` anything. A subclass of `Array` is an `A`. The linker stops at any other letter.

| Comment | Meaning |
| --- | --- |
| `//: get Map.prototype.size(0) I` | A getter |
| `//: new Map(0) MAP` | A constructor, and the prototype of what it makes |
| `//: new String(1) STRING S` | The same, with what it returns without `new` |
| `//: ARRAY_ITERATOR.next(0) O` | A method of a prototype without a constructor |
| `//= Math.PI 3.141592653589793` | A constant: a number, a string in quotes, or `@iterator` for a symbol |

Built-in functions follow these rules:

- `argv` always has at least four values, and as many as the function's `length`. Missing ones are undefined. `argc` is how many the caller passed.
- `self` is `this`. In a constructor it is `HOLE` when the function is called with `new`. Call `js_take_new_target()` first, and use `shape_for(target, PROTO_X)` for the new object so that classes can extend the constructor.
- Throw with `js_type_error("…")` or `js_error(PROTO_RANGE_ERROR, "…")`. Throwing does not return.
- Any call into the program can collect garbage, throw, or change the object that you are working on. Values in local variables are safe. Read lengths and pointers to elements again after each call.
- An allocation of more than 8 KB that does not fit throws a `RangeError`, which the program can catch. Allocate before you change an object, so that it is whole if that happens. To grow a cell, call `gc_replace` with the old one, which then does not count towards what is in use.
- Memory from `gc_alloc` is zeroed, and zero is the number `0`. Set each `Value` field that must be undefined.
- An object with fields that hold values needs a line in `mark_kind` in [`runtime/heap.c`](runtime/heap.c).

Prefer one shared function to several copies of the same steps. Size matters most for code that every app links, and speed matters most for what apps do in loops.

## Test

```sh
bun run test conformance --filter built-ins/Array
bun test/random/run.ts --seconds 60
bun test/random/run.ts --specialised --seconds 60
bun test/random/components.ts
bun test/random/members.ts
```

`--specialised` compares each program with what `specialise.ts` makes of it. Run it after a change to `specialise.ts` or `flow.ts`, because the plain run and the conformance suite compile programs that have not been specialised.

### Check memory and types

Set `INK_CHECK=1` to build the programs of the conformance suite and of `test/random/run.ts` with checks:

```sh
INK_CHECK=1 bun test/random/run.ts --wide --seconds 600
INK_CHECK=1 INK_COLLECT=7 bun test/conformance/run.ts --every 20
```

These programs stop when:

- They read or write memory that is not in use, or do something that C does not define. AddressSanitizer and UndefinedBehaviorSanitizer find these.
- They use an object that the collector freed. The program collects garbage after every 101 allocations, or as many as `INK_COLLECT` says, and fills what it frees. With much alive, it waits until a 64th of that has been allocated.
- A value is not of a kind that the compiler worked out. `js_expect` checks each one, which includes the letters after `//:` that the compiler trusts.

The runtime has its own heap and stacks, so AddressSanitizer cannot see what is in use. `ALLOW` and `FORBID` in [`runtime/ink.h`](runtime/ink.h) tell it. A new allocator or a new way to leave a stack must use them too.
