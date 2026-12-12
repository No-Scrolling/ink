// Only a closed screen with a single integer state can skip React safely.
// Leave the whole component intact if a value, handler or child can escape.
export function compileNativeActions(ts, path, contents) {
  if (!contents.includes("use native")) return contents;
  const file = ts.createSourceFile(path, contents, ts.ScriptTarget.Latest, true);
  const [directive, ...statements] = file.statements;
  if (!directive || !ts.isExpressionStatement(directive) || !ts.isStringLiteral(directive.expression)
    || directive.expression.text !== "use native" || file.parseDiagnostics.length) return contents;

  const component = statements.pop();
  if (!component || !ts.isFunctionDeclaration(component) || !component.body || component.parameters.length
    || component.asteriskToken || component.modifiers?.some(m => m.kind === ts.SyntaxKind.AsyncKeyword)
    || component.body.statements.length !== 2) return contents;
  const imports = new Map();
  for (const statement of statements) {
    if (!ts.isImportDeclaration(statement)) return contents;
    const bindings = statement.importClause?.namedBindings;
    if (statement.importClause?.isTypeOnly || !bindings || !ts.isNamedImports(bindings)) continue;
    for (const item of bindings.elements) {
      if (!item.isTypeOnly && !item.propertyName) imports.set(item.name.text, statement.moduleSpecifier.text);
    }
  }
  if (imports.get("useState") !== "react") return contents;
  const [state, view] = component.body.statements;
  if (!ts.isVariableStatement(state) || !(state.declarationList.flags & ts.NodeFlags.Const)
    || state.declarationList.declarations.length !== 1 || !ts.isReturnStatement(view) || !view.expression) return contents;
  const { name, initializer } = state.declarationList.declarations[0];
  const integer = node => ts.isNumericLiteral(node) && Number.isSafeInteger(Number(node.text));
  if (!ts.isArrayBindingPattern(name) || name.elements.length !== 2
    || !name.elements.every(item => ts.isBindingElement(item) && ts.isIdentifier(item.name) && !item.initializer && !item.dotDotDotToken)
    || !initializer || !ts.isCallExpression(initializer) || initializer.expression.getText(file) !== "useState"
    || initializer.arguments.length !== 1 || !integer(initializer.arguments[0])) return contents;
  const [value, setter] = name.elements.map(item => item.name.text);
  if (imports.has(value) || imports.has(setter) || imports.has(component.name?.text)) return contents;

  const unwrap = node => ts.isParenthesizedExpression(node) ? unwrap(node.expression) : node;
  const arrow = (node, arity) => ts.isArrowFunction(node) && !node.modifiers?.length && node.parameters.length === arity;
  function step(handler) {
    if (!arrow(handler, 0)) return;
    const call = unwrap(handler.body);
    if (!ts.isCallExpression(call) || call.expression.getText(file) !== setter || call.arguments.length !== 1) return;
    const update = unwrap(call.arguments[0]);
    if (!arrow(update, 1)) return;
    const [parameter] = update.parameters;
    const body = unwrap(update.body);
    if (!ts.isIdentifier(parameter.name) || parameter.dotDotDotToken || parameter.initializer
      || !ts.isBinaryExpression(body) || body.left.getText(file) !== parameter.name.text || !integer(body.right)) return;
    if (body.operatorToken.kind === ts.SyntaxKind.PlusToken) return Number(body.right.text);
    if (body.operatorToken.kind === ts.SyntaxKind.MinusToken) return -Number(body.right.text);
  }

  let prefix = "__Ink";
  while (contents.includes(prefix)) prefix += "_";
  const edits = [];
  const edit = (node, text) => edits.push([node.getStart(file), node.end, text]);
  let labels = 0, actions = 0;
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
        const delta = step(unwrap(attr.expression));
        if (delta === undefined) return false;
        edit(opening.tagName, prefix + "Button");
        edit(node.closingElement.tagName, prefix + "Button");
        edit(prop, `value={${value}} step={${delta}}`);
        actions++;
      } else if (!ts.isStringLiteral(attr.expression) && !integer(attr.expression)) return false;
    }
    return node.children.every(child => {
      if (ts.isJsxText(child)) return true;
      if (kind === "Text" && ts.isJsxExpression(child) && child.expression?.getText(file) === value) {
        edit(child, `<${prefix}Text value={${value}} />`);
        labels++;
        return true;
      }
      return element(child);
    });
  }
  if (!element(unwrap(view.expression)) || !labels || !actions) return contents;
  edit(state, `const ${value} = ${prefix}Value(${initializer.arguments[0].text});`);
  edits.push([directive.end, directive.end, `\nimport { useLiveValue as ${prefix}Value, LiveButton as ${prefix}Button, LiveText as ${prefix}Text } from "ink";`]);
  for (const [start, end, text] of edits.sort((a, b) => b[0] - a[0])) contents = contents.slice(0, start) + text + contents.slice(end);
  return contents;
}
