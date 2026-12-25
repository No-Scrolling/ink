# Random programs

This suite writes random TypeScript programs, runs each one on QuickJS and on the compiled engine, and reports every program whose output differs. It finds combinations of language features that nobody thought to write a test for.

## Run the suite

```sh
bun test/random/run.ts                          # one minute, with a new seed
bun test/random/run.ts --seconds 600 --seed 42  # ten minutes, from a seed you choose
bun test/random/run.ts --release                # with the C flags of release apps
bun test/random/run.ts --seed 42 --print        # print a program
```

`components.ts` writes programs of components and functions instead, and checks that [`specialise.ts`](../../crates/ink-runtime/native/specialise.ts) does not change what they show, and finds every element that they show. It takes a few seconds, because it needs no engine but Bun's:

```sh
bun test/random/components.ts                    # 20,000 programs, with a new seed
bun test/random/components.ts --seed 7 --print   # print a program
```

`members.ts` writes programs over classes of a module of Ink's own, which reach members by name, by destructuring, by string and through `super`. It checks that leaving out the members that nothing reads does not change what they show:

```sh
bun test/random/members.ts --programs 100000
```

`wide.ts` writes JavaScript programs without types, from what the other programs leave out: generators, async functions, private members, accessors, destructuring, `finally`, proxies, typed arrays, regular expressions and names that are worked out. The runner compares them with Bun, or with the program that `--reference` names, because an engine can have a mistake of its own:

```sh
bun test/random/run.ts --wide
bun test/random/run.ts --wide --reference node
bun test/random/run.ts --specialised              # only what specialise.ts does, without a C compiler
```

To look for mistakes with memory and types at the same time, set `INK_CHECK=1`. Refer to [Check memory and types](../../crates/ink-runtime/native/README.md#check-memory-and-types).

The suites are not part of the default suites, because each run is different. Add `--programs N` to `run.ts` to run a fixed number of programs in place of `--seconds`.

## Read a failure

The runner shrinks each failure to a small program and prints it with both outputs. It also writes it to `target/random/<seed>.ts`.

Fix the rule that is wrong, then add a small test for that rule to the suite which covers it. Do not commit the random program.

## Change what programs contain

[`generate.ts`](generate.ts) and [`wide.ts`](wide.ts) make every decision by asking `Choices` for a number, and 0 always means the simplest option. To shrink a failure, the runner removes and lowers numbers and generates the program again, so every smaller program is also valid.

Programs must give one right answer:

- They end. Loops have small bounds, and `tick` stops a program that runs for too long.
- They do not read the clock, a time zone, a locale or a random number.
- They only log the name of an error, because engines word messages differently.
- They leave out rules where the compiled engine differs on purpose. [`expected/compiled.txt`](../conformance/expected/compiled.txt) lists those.

Programs carry TypeScript types, and values match them. TypeScript itself reports a few errors, such as comparisons that are always false.
