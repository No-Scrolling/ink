import { z } from "zod";

const User = z.object({
  id: z.number().int(),
  name: z.string().min(1),
  email: z.email().optional(),
  role: z.enum(["admin", "member"]).default("member"),
  joined: z.coerce.date(),
});

export const checks = {
  parse: () => {
    const user = User.parse({ id: 1, name: "Ada", joined: "2024-03-01T12:00:00Z", extra: true });
    return [user.id, user.role, user.joined.toISOString(), "extra" in user];
  },
  issues: () => {
    const result = User.safeParse({ id: 1.5, name: "", email: "nope", joined: "x" });
    return result.success ? [] : result.error.issues.map(issue => [issue.code, issue.path.join(".")]);
  },
  message: () => z.string().safeParse(5).error!.issues[0].message,
  pipeline: async () => {
    const Length = z.string().transform(text => text.length).pipe(z.number().max(3));
    const async = z.string().refine(async text => text === "ok", "not ok");
    return [Length.parse("abc"), Length.safeParse("abcd").success, (await async.safeParseAsync("no")).error!.issues[0].message];
  },
  union: () => {
    const Shape = z.discriminatedUnion("kind", [
      z.object({ kind: z.literal("circle"), radius: z.number() }),
      z.object({ kind: z.literal("square"), side: z.number() }),
    ]);
    return [Shape.parse({ kind: "square", side: 2 }), Shape.safeParse({ kind: "line" }).success];
  },
  jsonSchema: () => z.toJSONSchema(z.object({ a: z.string() })).properties,
};
