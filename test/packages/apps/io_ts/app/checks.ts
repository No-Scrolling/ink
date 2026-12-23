import * as E from "fp-ts/Either";
import { pipe } from "fp-ts/function";
import * as N from "fp-ts/number";
import * as O from "fp-ts/Option";
import * as RA from "fp-ts/ReadonlyArray";
import * as TE from "fp-ts/TaskEither";
import * as t from "io-ts";
import { PathReporter } from "io-ts/PathReporter";

const User = t.type({ name: t.string, age: t.union([t.number, t.null]) });

export const checks = {
  decode: () => [E.isRight(User.decode({ name: "Ada", age: null })), User.name, PathReporter.report(User.decode({ name: 1, age: 2 }))],
  recursive: () => {
    interface Tree { value: number; children: Tree[] }
    const Tree: t.Type<Tree> = t.recursion("Tree", () => t.type({ value: t.number, children: t.array(Tree) }));
    return [Tree.is({ value: 1, children: [{ value: 2, children: [] }] }), Tree.is({ value: 1, children: [{ value: "2", children: [] }] })];
  },
  pipes: async () => [
    pipe([3, 1, 2], RA.sort(N.Ord), RA.filterMap(each => each > 1 ? O.some(each * 2) : O.none)),
    pipe(E.right<string, number>(1), E.chain(each => each > 5 ? E.right(each) : E.left("small")), E.match(each => each, () => "large")),
    await pipe(TE.right<string, number>(20), TE.map(each => each + 1), TE.chain(each => TE.left(`no ${each}`)), TE.match(each => each, () => "yes"))(),
  ],
};
