import { buildSchema, graphql, parse, print } from "graphql";

const schema = buildSchema(`
  type Query { greet(name: String = "you"): String! friends: [Friend] }
  type Friend { id: ID! height: Float }
`);
const rootValue = { greet: ({ name }: { name: string }) => `hi ${name}`, friends: [{ id: 1, height: 1.5 }, null] };

export const checks = {
  query: () => graphql({ schema, rootValue, source: "query Q($name: String) { greet(name: $name) friends { id ...More } } fragment More on Friend { tall: height }", variableValues: { name: "Ada" } }),
  unknownField: async () => {
    const { data, errors } = await graphql({ schema, rootValue, source: "{ greet\n  zz }" });
    return [data === undefined, errors!.length, errors![0].message, errors![0].locations];
  },
  thrown: () => graphql({ schema, rootValue: { greet() { throw new Error("boom"); } }, source: "{ greet }" }),
  print: () => print(parse("query A($x:Int=3,$y:[Int!]!){a(b:{c:[1,2.5e3,$x]},s:\"q\")@include(if:true){...on B{z}}}")),
};
