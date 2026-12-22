import { resolve } from "node:path";

// A compiled program carries only the web APIs its bundle can reach. The lazy globals of
// `@ink/network` make a name reachable wherever it is written, so every identifier, property name
// and string counts. A library which only asks `typeof URL` gets a function which does nothing.
export function webEntry(ts, bundle, webGlobals, directory) {
  const modules = new Map();
  for (const [, names, module] of webGlobals.matchAll(/^export \{ (.+) \} from "(.+)";$/gm)) {
    for (const name of names.split(", ")) modules.set(name, module);
  }
  const used = new Set(), tested = new Set();
  const note = (node, set) => {
    if (ts.isIdentifier(node) || ts.isStringLiteralLike(node)) set.add(node.text);
  };
  function visit(node) {
    if (ts.isTypeOfExpression(node)) {
      const operand = node.expression;
      if (ts.isIdentifier(operand)) return note(operand, tested);
      if (ts.isPropertyAccessExpression(operand) && operand.expression.getText() === "globalThis") return note(operand.name, tested);
    }
    note(node, used);
    ts.forEachChild(node, visit);
  }
  visit(ts.createSourceFile("app.js", bundle, ts.ScriptTarget.Latest, true, ts.ScriptKind.JS));

  const from = module => JSON.stringify(resolve(directory, module));
  const lines = [];
  for (const [name, module] of modules) {
    if (used.has(name)) lines.push(`export { ${name} } from ${from(module)};`);
    else if (tested.has(name)) lines.push(`export function ${name}() {}`);
  }
  // These install the parts of ReadableStream which need another class.
  if (["WritableStream", "TransformStream", "pipeTo", "pipeThrough"].some(name => used.has(name))) {
    lines.push(`import ${from("./streams/writable")};`);
  }
  // A byte stream cannot be asked for without writing one of these.
  if (used.has("ReadableStream") && (used.has("bytes") || used.has("byob"))) {
    lines.push(`import ${from("./streams/bytes")};`);
  }
  return lines.join("\n") + "\n";
}
