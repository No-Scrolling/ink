import { resolve } from "node:path";

// A compiled program carries only the web APIs its bundle can reach. The lazy globals of
// `@ink/network` make a name reachable wherever it is written, so every identifier, property name
// and string counts. A library which only asks `typeof URL` gets a function which does nothing.
export function webEntry(ts, bundle, read, webGlobals, directory) {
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
  // These install the parts of the other APIs which an app must name to reach.
  const install = (module, names) => { if (names.some(name => used.has(name))) lines.push(`import ${from(module)};`); };
  install("./streams/writable", ["WritableStream", "TransformStream", "pipeTo", "pipeThrough"]);
  install("./streams/tee", ["tee", "clone"]);
  install("./form", ["formData"]);
  // Streams of bodies and blobs are made only for those who ask. `body` is also a key of what `fetch` is
  // given, so only reading it counts, or a `Request`, which can be given in that place.
  if (read.has("body") || used.has("Request")) lines.push(`import ${from("./body-stream")};`);
  if (read.has("stream")) lines.push(`import ${from("./blob-stream")};`);
  // A byte stream cannot be asked for, and `from` cannot be called, without naming the class.
  if (used.has("ReadableStream")) {
    install("./streams/bytes", ["bytes", "byob"]);
    install("./streams/from", ["from"]);
  }
  return lines.join("\n") + "\n";
}
