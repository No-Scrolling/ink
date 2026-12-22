import * as v from "valibot";

const User = v.object({
  name: v.pipe(v.string(), v.trim(), v.minLength(1, "Required")),
  age: v.optional(v.pipe(v.number(), v.integer()), 30),
  tags: v.array(v.picklist(["a", "b"])),
});

export const checks = {
  parse: () => v.parse(User, { name: "  Ada ", tags: ["b"], other: 1 }),
  issues: () => {
    const result = v.safeParse(User, { name: " ", age: 1.5, tags: ["a", "c"] });
    return result.issues?.map(issue => [v.getDotPath(issue), issue.message]);
  },
  variants: () => {
    const Shape = v.variant("type", [
      v.object({ type: v.literal("n"), value: v.number() }),
      v.object({ type: v.literal("s"), value: v.string() }),
    ]);
    return [v.is(Shape, { type: "s", value: "x" }), v.is(Shape, { type: "s", value: 1 })];
  },
  transforms: async () => {
    const Count = v.pipe(v.string(), v.transform(Number), v.number(), v.maxValue(10));
    const Async = v.pipeAsync(v.string(), v.checkAsync(async value => value.startsWith("x"), "No x"));
    const flat = v.flatten(v.safeParse(User, { name: 1, tags: [] }).issues!);
    return [v.parse(Count, "7"), v.safeParse(Count, "70").success, (await v.safeParseAsync(Async, "y")).issues?.[0].message, flat.nested];
  },
};
