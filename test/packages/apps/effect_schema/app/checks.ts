import { DateTime, Effect, Exit, Option, Schema } from "effect";

const User = Schema.Struct({
  id: Schema.Int,
  name: Schema.NonEmptyString,
  tags: Schema.Array(Schema.String),
  joined: Schema.DateTimeUtcFromString,
  nickname: Schema.optionalKey(Schema.String),
  role: Schema.Literals(["admin", "member"]),
});

class Point extends Schema.Class<Point>("Point")({ x: Schema.Finite, y: Schema.Finite }) {
  get length() { return Math.hypot(this.x, this.y); }
}

class NotFound extends Schema.TaggedError<NotFound>()("NotFound", { path: Schema.String }) {}

const Shape = Schema.Union([
  Schema.TaggedStruct("Circle", { radius: Schema.Number }),
  Schema.TaggedStruct("Square", { side: Schema.Number }),
]);

interface Tree { readonly value: number; readonly children: ReadonlyArray<Tree> }
const Tree: Schema.Codec<Tree> = Schema.Struct({ value: Schema.Number, children: Schema.Array(Schema.suspend((): Schema.Codec<Tree> => Tree)) });

const input = { id: 1, name: "Ada", tags: ["a", "é", "𝕏"], joined: "2024-03-01T12:00:00.000Z", role: "admin" };

const failure = (schema: Schema.ConstraintDecoder<unknown>, value: unknown) => {
  const exit = Schema.decodeUnknownExit(schema)(value, { errors: "all" });
  if (Exit.isSuccess(exit)) return "decoded";
  const reason = exit.cause.reasons[0];
  return reason._tag === "Fail" ? String((reason.error as Error).message) : reason._tag;
};

export const checks = {
  decodeEncode: () => {
    const user = Schema.decodeUnknownSync(User)(input);
    const encoded = Schema.encodeSync(User)(user);
    return [user.tags, DateTime.toEpochMillis(user.joined), "nickname" in user, JSON.stringify(encoded)];
  },
  transformations: () => [
    Schema.decodeUnknownSync(Schema.NumberFromString)("3.5"),
    Schema.encodeSync(Schema.NumberFromString)(12),
    String(Schema.decodeUnknownSync(Schema.BigIntFromString)("123456789012345678901234567890")),
    Schema.decodeUnknownSync(Schema.fromJsonString(Schema.Struct({ a: Schema.Number })))('{"a":1}'),
    Schema.encodeSync(Schema.fromJsonString(Schema.Struct({ a: Schema.Number })))({ a: 2 }),
    Schema.decodeUnknownSync(Schema.Trimmed)("x"),
    Option.isNone(Schema.decodeUnknownSync(Schema.OptionFromNullOr(Schema.String))(null)),
  ],
  classes: () => {
    const point = Schema.decodeUnknownSync(Point)({ x: 3, y: 4 });
    let invalid = false;
    try { new Point({ x: Number.NaN, y: 0 }); } catch { invalid = true; }
    const error = new NotFound({ path: "/a" });
    return [point instanceof Point, point.length, JSON.stringify(point), invalid, error._tag, error instanceof Error, error.path,
      Effect.runSync(Effect.fail(error).pipe(Effect.catchTag("NotFound", e => Effect.succeed(e.path))))];
  },
  unions: () => [
    Schema.decodeUnknownSync(Shape)({ _tag: "Square", side: 2 }),
    failure(Shape, { _tag: "Triangle" }),
    Schema.decodeUnknownSync(Tree)({ value: 1, children: [{ value: 2, children: [] }] }),
  ],
  messages: () => [
    failure(Schema.String, 1),
    failure(Schema.Struct({ a: Schema.Number }), {}),
    failure(Schema.Struct({ a: Schema.Struct({ b: Schema.Array(Schema.Number) }) }), { a: { b: [1, "2"] } }),
    failure(Schema.Int, 1.5),
    failure(Schema.String.check(Schema.isMinLength(3)), "ab"),
    failure(Schema.Literals(["a", "b"]), "c"),
  ],
  standardSchema: async () => {
    const standard = Schema.toStandardSchemaV1(Schema.Struct({ n: Schema.Number }));
    const good = await standard["~standard"].validate({ n: 1 });
    const bad = await standard["~standard"].validate({ n: "1" });
    return [standard["~standard"].version, "value" in good && good.value, bad.issues?.map(issue => issue.path?.map(String))];
  },
  jsonSchema: () => Schema.toJsonSchemaDocument(Schema.Struct({ a: Schema.String, b: Schema.optionalKey(Schema.Boolean) })).schema,
  large: () => {
    const items = Array.from({ length: 5000 }, (_, id) => ({ id, name: `user ${id}`, tags: ["x"], joined: input.joined, role: "member" }));
    const users = Schema.decodeUnknownSync(Schema.Array(User))(items);
    return [users.length, users.reduce((sum, user) => sum + user.id, 0), users[4999].name];
  },
};
