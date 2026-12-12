// Only closed screens with independent integer states can skip React safely.
// Leave the whole component intact if a value, handler or child can escape.
export function compileNativeActions(ts, path, contents, closedScreen) {
  if (!contents.includes("use native")) return contents;
  const file = ts.createSourceFile(path, contents, ts.ScriptTarget.Latest, true);
  const [directive, ...statements] = file.statements;
  if (!directive || !ts.isExpressionStatement(directive) || !ts.isStringLiteral(directive.expression)
    || directive.expression.text !== "use native" || file.parseDiagnostics.length) return contents;

  const component = statements.pop();
  if (!component || !ts.isFunctionDeclaration(component) || !component.body || component.parameters.length
    || component.asteriskToken || component.modifiers?.some(m => m.kind === ts.SyntaxKind.AsyncKeyword)
    || !component.body.statements.length) return contents;
  const imports = new Map();
  let closed = true;
  for (const statement of statements) {
    if (!ts.isImportDeclaration(statement)) return contents;
    if (!["ink", "react"].includes(statement.moduleSpecifier.text)) closed = false;
    const bindings = statement.importClause?.namedBindings;
    if (statement.importClause?.isTypeOnly || !bindings || !ts.isNamedImports(bindings)) continue;
    for (const item of bindings.elements) {
      if (!item.isTypeOnly && !item.propertyName) imports.set(item.name.text, statement.moduleSpecifier.text);
    }
  }
  if (imports.has(component.name?.text)) return contents;
  const states = [...component.body.statements];
  const view = states.pop();
  if (!ts.isReturnStatement(view) || !view.expression) return contents;

  let prefix = "__Ink";
  while (contents.includes(prefix)) prefix += "_";
  const edits = [];
  const edit = (node, text) => edits.push([node.getStart(file), node.end, text]);
  const integer = node => ts.isNumericLiteral(node) && Number.isSafeInteger(Number(node.text));
  const values = new Set();
  const setters = new Map();
  for (const state of states) {
    if (imports.get("useState") !== "react" || !ts.isVariableStatement(state)
      || !(state.declarationList.flags & ts.NodeFlags.Const) || state.declarationList.declarations.length !== 1) return contents;
    const { name, initializer } = state.declarationList.declarations[0];
    if (!ts.isArrayBindingPattern(name) || name.elements.length !== 2
      || !name.elements.every(item => ts.isBindingElement(item) && ts.isIdentifier(item.name) && !item.initializer && !item.dotDotDotToken)
      || !initializer || !ts.isCallExpression(initializer) || initializer.expression.getText(file) !== "useState"
      || initializer.arguments.length !== 1 || !integer(initializer.arguments[0])) return contents;
    const [value, setter] = name.elements.map(item => item.name.text);
    if (imports.has(value) || imports.has(setter)) return contents;
    values.add(value);
    setters.set(setter, value);
    edit(state, `const ${value} = ${prefix}Value(${initializer.arguments[0].text});`);
  }

  const unwrap = node => ts.isParenthesizedExpression(node) ? unwrap(node.expression) : node;
  const arrow = (node, arity) => ts.isArrowFunction(node) && !node.modifiers?.length && node.parameters.length === arity;
  function step(handler) {
    if (!arrow(handler, 0)) return;
    const call = unwrap(handler.body);
    if (!ts.isCallExpression(call) || call.arguments.length !== 1) return;
    const value = setters.get(call.expression.getText(file));
    if (!value) return;
    const update = unwrap(call.arguments[0]);
    if (!arrow(update, 1)) return;
    const [parameter] = update.parameters;
    const body = unwrap(update.body);
    if (!ts.isIdentifier(parameter.name) || parameter.dotDotDotToken || parameter.initializer
      || !ts.isBinaryExpression(body) || body.left.getText(file) !== parameter.name.text || !integer(body.right)) return;
    if (body.operatorToken.kind === ts.SyntaxKind.PlusToken) return { value, delta: Number(body.right.text) };
    if (body.operatorToken.kind === ts.SyntaxKind.MinusToken) return { value, delta: -Number(body.right.text) };
  }

  const operators = new Map([
    [ts.SyntaxKind.PlusToken, "add"],
    [ts.SyntaxKind.MinusToken, "subtract"],
    [ts.SyntaxKind.AsteriskToken, "multiply"],
  ]);
  function expression(node, depth = 0) {
    if (depth > 16) return;
    node = unwrap(node);
    if (ts.isIdentifier(node) && values.has(node.text)) return node.text;
    if (integer(node)) return node.text;
    if (!ts.isBinaryExpression(node)) return;
    const op = operators.get(node.operatorToken.kind);
    if (!op) return;
    const left = expression(node.left, depth + 1);
    const right = expression(node.right, depth + 1);
    if (left && right) return `${prefix}Math.${op}(${left},${right})`;
  }

  function element(node) {
    if (!ts.isJsxElement(node)) return false;
    const opening = node.openingElement;
    const kind = opening.tagName.getText(file);
    if (imports.get(kind) !== "ink" || !["Screen", "Stack", "Text", "Button"].includes(kind)) return false;
    const seen = new Set();
    for (const prop of opening.attributes.properties) {
      if (!ts.isJsxAttribute(prop)) return false;
      const name = prop.name.text;
      if (seen.has(name) || ["ref", "href", "url", "step", "value", "children"].includes(name)) return false;
      seen.add(name);
      const attr = prop.initializer;
      if (!attr || ts.isStringLiteral(attr)) continue;
      if (!ts.isJsxExpression(attr) || !attr.expression) return false;
      if (kind === "Button" && name === "onPress") {
        const action = step(unwrap(attr.expression));
        if (!action) return false;
        const { value, delta } = action;
        edit(opening.tagName, prefix + "Button");
        edit(node.closingElement.tagName, prefix + "Button");
        edit(prop, `value={${value}} step={${delta}}`);
      } else if (!ts.isStringLiteral(attr.expression) && !integer(attr.expression)) return false;
    }
    return node.children.every(child => {
      if (ts.isJsxText(child)) return true;
      if (kind === "Text" && ts.isJsxExpression(child) && child.expression && !child.dotDotDotToken) {
        if (integer(unwrap(child.expression)) || ts.isStringLiteral(child.expression)) return true;
        const value = expression(child.expression);
        if (!value) return false;
        edit(child, `<${prefix}Text value={${value}} />`);
        return true;
      }
      return element(child);
    });
  }
  if (!element(unwrap(view.expression))) return contents;
  if (closed && component.modifiers?.some(m => m.kind === ts.SyntaxKind.DefaultKeyword)) closedScreen?.();
  if (!edits.length) return contents;
  edits.push([directive.end, directive.end, `\nimport { live as ${prefix}Math, useLiveValue as ${prefix}Value, LiveButton as ${prefix}Button, LiveText as ${prefix}Text } from "ink";`]);
  for (const [start, end, text] of edits.sort((a, b) => b[0] - a[0])) contents = contents.slice(0, start) + text + contents.slice(end);
  return contents;
}

// Called only for the default entry of a closed, single-route app. Run the
// normal renderer so JSX whitespace, host defaults and node order stay exact.
export async function captureNativeScreen(code) {
  const { runInNewContext } = await import("node:vm");
  const jobs = [];
  const commits = [];
  let platformCall = false;
  try {
    runInNewContext(code, {
      __inkPost() { platformCall = true; },
      __inkCommit(ops) { commits.push(ops); },
      queueMicrotask: fn => jobs.push(fn),
      setTimeout: fn => jobs.push(fn),
      clearTimeout() {},
    }, { timeout: 1000 });
    for (let i = 0; jobs.length && i < 32; i++) jobs.shift()();
    if (platformCall || jobs.length || commits.length !== 1) return;
    const [ops] = commits;
    if (!ops.length || !ops.every(op => op.op === "create" || op.op === "insert")) return;
    const plan = JSON.stringify(ops);
    if (Buffer.byteLength(plan) > 1024 * 1024) return;
    return `/*ink-screen-v1*/__inkCommit(${plan});globalThis.__inkReceive=()=>{};`;
  } catch {
    // Environment-dependent code still runs in the normal runtime.
    return;
  }
}
