# Compiled programs

A release app contains no JavaScript engine. Ink compiles its JavaScript to C with the [native compiler](../native/README.md), then the Android NDK compiles that C into `libink_android.so`.

This directory defines what a program must provide. The compiler's output is one self-contained C file which exports `const InkProgram ink_program_<name>` and nothing else. [`ink_program.h`](ink_program.h) defines the calls between it and the Rust runtime, and [`src/program.rs`](../src/program.rs) mirrors them.

A program finds the host's functions in a table. A release links the program and the runtime into one library, so it compiles the program with `INK_LINKED`. The program then calls `ink_host_<name>` directly, and the linker leaves out the functions that no program calls.

The host compiles the output with one C compiler and no extra libraries but `libm`. On arm64 it must pass `-ffixed-x27 -ffixed-x28`. A program uses at most 128 MiB of heap and 1 MiB of stack below the frame that entered it. It runs in strict mode, as the modules it comes from do.

A single request for memory that does not fit, such as a very long string, throws a `RangeError` that the program can catch. When small objects fill the heap, the program ends, and the reason says that the app ran out of memory. If there is no room for the answer to a native call, the call fails with a `NativeError` of kind `memory`. Any other message without room is left out, and an app that uses `console` logs that.

A release compiles the app, its worker and its overlay into one program, so that they share the runtime and the built-ins. `create` takes the entry to evaluate, and each instance evaluates only that entry's code, with its own heap and globals. A patch to a built-in prototype in one bundle costs the others the fast paths that depend on it, but they do not see the patch.

## Values

Events, native calls and every other message between a program and the Rust runtime, except a commit, are values in a binary form. [`ink-protocol`](../../ink-protocol/src/binary.rs) reads and writes it, and so does the native compiler's [`values.c`](../native/runtime/values.c). A value is a tag byte, then:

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

## Commits

A React commit is a list of operations and then a 0 byte. An operation is a byte for its kind, and then its fields in this order:

| Kind | Operation | Fields |
| --- | --- | --- |
| 1 | Create an element | Its ID, its type as a string and its properties |
| 2 | Update an element | Its ID and its properties |
| 3 | Create or change a canvas path | Its ID, a byte that is 1 to create it, its points and its properties |
| 4 | Change texts | Their number, then the ID and string of each |
| 5 | Insert an element | Its ID, the ID of its parent and that of the sibling to put it before, or 0 to put it last |
| 6 | Remove an element | Its ID and the ID of its parent |
| 7 | Show or hide an element | Its ID and a byte that is 1 to hide it |

IDs and numbers are varints. A string is its length in bytes as a varint, then UTF-8, without a tag. Points are one more than the number of pairs as a varint, then each pair as two little-endian f32s. A varint of 0 keeps the points that the path has.

Properties are a byte for the name and then a value, for each property, and then a 0 byte. The byte is the name's place in [`props.json`](../../ink-protocol/src/props.json), counted from 1. The compiler numbers the names that a program contains, and a program leaves out those that are not in the list. A name that a program makes while it runs, such as a key of parsed JSON, is the byte 255 and then a string.

## Formats for a locale

A program formats dates and numbers with `intl`, which takes an operation, a request and a value, and answers with text or `null`. JavaScript in [`modules/`](../native/modules) checks what an app asks for and makes the request, for QuickJS too. `locale`, `orders`, `collator` and `compare` in [`ink_program.h`](ink_program.h) serve language tags and sorting, which need no Kotlin. `android.icu` answers on a phone and the system's ICU library on macOS. Other hosts have no locale data, and [`plain.rs`](../src/intl/plain.rs) answers in one plain English form.

| Operation | Request | Value | Answer |
| --- | --- | --- | --- |
| 0 | | | The device's locale and time zone, on a line each. If its owner chose a clock, the locale ends in `-u-hc-h12` or `-u-hc-h23` |
| 3 | A locale | A numbering system, or nothing for the locale's own | Its name, if it has ten digits |
| 4 | A locale | | The locale's calendar |
| 5 | A time zone | | Its name as the data spells it |
| 6 | A locale | A skeleton, or a digit from 0 (full) to 3 (short), or `-`, for the date's style and then the time's | A date pattern |
| 7 | A currency | | How many digits its fractions have |
| 8 | A locale | `cardinal` or `ordinal` | The plural categories, separated by spaces |
| 10, 11 | Zone and pattern | Milliseconds since 1970 | A date as text, or its parts |
| 12 | Zone and skeleton | Two times | The parts of a range, or `null` if both ends look the same |
| 13, 14 | Number skeleton | A decimal number | A number as text, or its parts |
| 15, 16 | A digit for the style, then `always` or `auto` | A digit for the unit, from year to second, then a number | A relative time as text, or its parts |
| 17 | `cardinal` or `ordinal`, then a number skeleton | A decimal number | The plural category |

A request from operation 10 on has a line for each part. It starts with the device's locale and time zone that it was made for, or two empty lines, and the locale to format in. If the device's settings have changed since, the answer is `null`, and the program asks for them and tries again. This keeps a format to one call.

Parts are runs of a letter and a length in UTF-16, then a new line and the text. The letters of dates are those of patterns, and `l` is a literal. In a range, `<`, `>` or `=` before a run says that it is from the start, the end or both.

## Shared code

For an app with a worker or overlay, `ink-compiler` also joins the entries into one script, and the compiler takes the `program.json` it writes instead of the bundles. Each module is compiled once, without what no entry can make happen. An instance evaluates its entry's modules in the order that the entry's own bundle would, which the order of the chunks does not give.

An app which loads a module on demand has no `program.json`, so its bundles are compiled side by side and share only the runtime and built-ins.

## Stopping

A program ends when the host stops it, even inside a loop that never yields. Every function and loop compares the stack pointer with the instance's limit, and `interrupt` raises the limit from another thread.

## Instances

`create` returns an instance of a program. Everything a run writes, from globals to the collector's tables, belongs to it, so any number of instances can run one program at once.

On arm64 the running instance's block is in `x28` and its heap in `x27`. Every file linked with a program is compiled with `-ffixed-x27 -ffixed-x28`, and every entry from the host sets both registers and restores them. Other hosts use thread-local variables.
