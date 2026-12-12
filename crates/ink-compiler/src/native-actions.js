// A closed page can replace local state when every read and update is known.
// Explicit "use native" pages retain the live API's safe-integer arithmetic.
export function compileNativeActions(ts, path, contents, { closedScreen, routed, nativeSteps, partial }) {
  const infer = closedScreen || routed && contents.includes("useState");
  const mixed = partial && nativeSteps && contents.includes("useState") && contents.includes("onPress");
  if (!infer && !mixed && !contents.includes("use native")) return contents;
  const file = ts.createSourceFile(path, contents, ts.ScriptTarget.Latest, true);
  if (file.parseDiagnostics.length || contents.includes("@jsx")) return contents;
  const statements = [...file.statements];
  const first = statements[0];
  const pragma = first && ts.isExpressionStatement(first) && ts.isStringLiteral(first.expression) && first.expression.text;
  const directive = pragma === "use native" ? statements.shift() : undefined;
  if (routed && pragma === "use lazy") statements.shift();

  let prefix = "__Ink";
  while (contents.includes(prefix)) prefix += "_";
  const imports = new Map();
  let insertion;
  for (const statement of statements) {
    if (!ts.isImportDeclaration(statement)) continue;
    insertion = statement.end;
    const bindings = statement.importClause?.namedBindings;
    if (statement.importClause?.isTypeOnly || !bindings || !ts.isNamedImports(bindings)) continue;
    for (const item of bindings.elements) {
      if (!item.isTypeOnly && !item.propertyName) imports.set(item.name.text, statement.moduleSpecifier.text);
    }
  }

  const options = { prefix, imports, infer, directive, routed, nativeSteps, closedScreen };
  // Prefer a closed page. A mixed component must keep its React owner alive.
  const page = directive || infer
    ? compileComponent(ts, file, statements.at(-1), options, statements.slice(0, -1))
    : undefined;
  const edits = page?.edits ?? [];
  if (!page && mixed && !directive && imports.get("useState") === "react") {
    for (const statement of statements) {
      let component = statement;
      if (ts.isVariableStatement(statement) && statement.declarationList.flags & ts.NodeFlags.Const
        && statement.declarationList.declarations.length === 1) {
        const { name, initializer } = statement.declarationList.declarations[0];
        if (!ts.isIdentifier(name) || !/^[A-Z]/.test(name.text) || !initializer || !ts.isArrowFunction(initializer)) continue;
        component = initializer;
      } else if (!ts.isFunctionDeclaration(statement) || !/^[A-Z]/.test(statement.name?.text ?? "")) continue;
      if (!component.body?.getText(file).includes("useState")) continue;
      const result = compileComponent(ts, file, component, options);
      if (result) edits.push(...result.edits);
    }
  }
  if (!edits.length) return contents;
  if (page) insertion = directive?.end ?? statements.at(-1).getStart(file);
  const actionImport = nativeSteps
    ? `import { compiledStep as ${prefix}Step${page?.timer ? `, compiledTick as ${prefix}Tick` : ""} } from "ink/internal/live";`
    : `import { LiveButton as ${prefix}Button } from "ink";`;
  edits.push({ start: insertion, end: insertion, text: `\n${actionImport}\nimport { live as ${prefix}Math, useLiveValue as ${prefix}Value, LiveText as ${prefix}Text } from "ink";` });
  for (const { start, end, text } of edits.sort((a, b) => b.start - a.start)) {
    contents = contents.slice(0, start) + text + contents.slice(end);
  }
  return contents;
}

function compileComponent(ts, file, component, options, statements) {
  const { prefix, imports, infer, directive, routed, nativeSteps, closedScreen } = options;
  const mixed = !statements;
  if (!component || !(ts.isFunctionDeclaration(component) || mixed && ts.isArrowFunction(component))
    || !component.body || !ts.isBlock(component.body) || !component.body.statements.length
    || component.asteriskToken || component.modifiers?.some(m => m.kind === ts.SyntaxKind.AsyncKeyword)
    || imports.has(component.name?.text)) return;
  const local = new Set();
  if (component.parameters.length) {
    const [props] = component.parameters;
    if (!mixed || component.parameters.length !== 1 || props.initializer || props.dotDotDotToken
      || !ts.isObjectBindingPattern(props.name)) return;
    for (const item of props.name.elements) {
      if (item.initializer || item.propertyName || item.dotDotDotToken || !ts.isIdentifier(item.name)
        || imports.has(item.name.text)) return;
      local.add(item.name.text);
    }
  }
  const arrays = new Set();
  const integer = node => ts.isNumericLiteral(node) && Number.isSafeInteger(Number(node.text));
  const unwrap = node => ts.isParenthesizedExpression(node) ? unwrap(node.expression) : node;
  const negated = node => ts.isPrefixUnaryExpression(node) && node.operator === ts.SyntaxKind.ExclamationToken;
  const literal = node => ts.isStringLiteral(node) || integer(node)
    || node.kind === ts.SyntaxKind.TrueKeyword || node.kind === ts.SyntaxKind.FalseKeyword;
  function records(node) {
    if (ts.isAsExpression(node) || ts.isSatisfiesExpression(node)) return records(node.expression);
    return ts.isArrayLiteralExpression(node) && node.elements.every(row => literal(row)
      || ts.isObjectLiteralExpression(row) && row.properties.every(prop => ts.isPropertyAssignment(prop)
        && (ts.isIdentifier(prop.name) || ts.isStringLiteral(prop.name))
        && prop.name.text !== "__proto__" && literal(prop.initializer)));
  }
  function arrayDeclaration(statement) {
    if (!ts.isVariableStatement(statement) || !(statement.declarationList.flags & ts.NodeFlags.Const)
      || statement.declarationList.declarations.length !== 1) return false;
    const { name, initializer } = statement.declarationList.declarations[0];
    if (!ts.isIdentifier(name) || !initializer || !records(initializer)) return false;
    arrays.add(name.text);
    return true;
  }
  let closed = true;
  for (const statement of statements ?? []) {
    if (infer && arrayDeclaration(statement)) continue;
    if (!ts.isImportDeclaration(statement)) return;
    if (!["ink", "react"].includes(statement.moduleSpecifier.text)) closed = false;
  }
  const standalone = !mixed && closed && component.modifiers?.some(m => m.kind === ts.SyntaxKind.DefaultKeyword);
  if (statements && !directive && !standalone) return;
  const states = [...component.body.statements];
  const view = states.pop();
  if (!ts.isReturnStatement(view) || !view.expression) return;

  const edits = [];
  const edit = (node, text, owner) => edits.push({ start: node.getStart(file), end: node.end, text, owner });
  const operators = new Map([
    [ts.SyntaxKind.PlusToken, "add"],
    [ts.SyntaxKind.MinusToken, "subtract"],
    [ts.SyntaxKind.AsteriskToken, "multiply"],
  ]);
  const values = new Set();
  const flags = new Set();
  const derived = new Map();
  const labels = new Map();
  const clockParts = new Map();
  const shadowing = new Map();
  // Only a comparison selecting its own two operands is a numeric clamp.
  function clamp(node) {
    const condition = unwrap(node.condition);
    if (!ts.isBinaryExpression(condition)) return;
    const kind = condition.operatorToken.kind;
    const less = kind === ts.SyntaxKind.LessThanToken || kind === ts.SyntaxKind.LessThanEqualsToken;
    if (!less && kind !== ts.SyntaxKind.GreaterThanToken && kind !== ts.SyntaxKind.GreaterThanEqualsToken) return;
    const left = unwrap(condition.left), right = unwrap(condition.right);
    if (![left, right].every(n => ts.isIdentifier(n) || integer(n))) return;
    const same = (a, b) => a.getText(file) === unwrap(b).getText(file);
    if (same(left, node.whenTrue) && same(right, node.whenFalse)) return [less ? "min" : "max", left, right];
    if (same(right, node.whenTrue) && same(left, node.whenFalse)) return [less ? "max" : "min", left, right];
  }
  // Bound the expanded tree, including aliases that refer to earlier aliases.
  function expression(node, depth = 0, budget = { remaining: 128, leaves: 0 }) {
    if (depth > 16 || --budget.remaining < 0) return;
    node = unwrap(node);
    if (integer(node) || ts.isIdentifier(node) && values.has(node.text)) {
      budget.leaves++;
      return node.text;
    }
    if (ts.isIdentifier(node)) {
      const source = derived.get(node.text);
      if (source) return expression(source, depth + 1, budget);
      return;
    }
    let operation;
    if (ts.isBinaryExpression(node)) {
      operation = [operators.get(node.operatorToken.kind), node.left, node.right];
    } else if (nativeSteps && !directive) {
      if (ts.isConditionalExpression(node)) operation = clamp(node);
      if (ts.isCallExpression(node) && node.arguments.length === 2 && !node.questionDotToken && !shadowed("Math")) {
        const method = node.expression.getText(file);
        if (method === "Math.min" || method === "Math.max") operation = [method.slice(5), ...node.arguments];
      }
    }
    if (!operation?.[0]) return;
    const [op, a, b] = operation;
    const start = budget.leaves;
    const left = expression(a, depth + 1, budget);
    const right = expression(b, depth + 1, budget);
    // Rust min/max ignore NaN. Even repeated safe-integer steps stall below
    // 2^108, so eight factors cannot overflow or produce Infinity - Infinity.
    if ((op === "min" || op === "max") && budget.leaves - start > 8) return;
    if (left && right) return `${prefix}Math.${op}(${left},${right})`;
  }

  const arrow = (node, arity) => ts.isArrowFunction(node) && !node.modifiers?.length && node.parameters.length === arity;
  // Keep the effect and its cleanup in React. Only replace a self-contained
  // updater. Any other statement or captured dependency keeps the original page.
  function interval(statement) {
    if (!nativeSteps || directive || imports.get("useEffect") !== "react"
      || shadowed("setInterval") || shadowed("clearInterval")) return false;
    const effect = statement.expression;
    if (!ts.isCallExpression(effect) || effect.expression.getText(file) !== "useEffect"
      || effect.arguments.length !== 2) return false;
    const [start, deps] = effect.arguments;
    if (!ts.isArrayLiteralExpression(deps) || deps.elements.length || !arrow(start, 0)
      || !ts.isBlock(start.body) || start.body.statements.length !== 2) return false;
    const [timer, cleanup] = start.body.statements;
    if (!ts.isVariableStatement(timer) || !(timer.declarationList.flags & ts.NodeFlags.Const)
      || timer.declarationList.declarations.length !== 1 || !ts.isReturnStatement(cleanup)
      || !cleanup.expression || !arrow(cleanup.expression, 0)) return false;
    const { name, initializer: call } = timer.declarationList.declarations[0];
    if (!ts.isIdentifier(name) || values.has(name.text) || flags.has(name.text) || setters.has(name.text)
      || !call || !ts.isCallExpression(call) || call.expression.getText(file) !== "setInterval"
      || call.arguments.length !== 2 || !integer(call.arguments[1])) return false;
    const stop = unwrap(cleanup.expression.body);
    if (!ts.isCallExpression(stop) || stop.expression.getText(file) !== "clearInterval"
      || stop.arguments.length !== 1 || stop.arguments[0].getText(file) !== name.text) return false;
    const task = unwrap(call.arguments[0]);
    const action = step(task, name.text);
    if (!action || flags.has(action.value)) return false;
    edit(task.body, `${prefix}Tick(${action.value},${action.change})`);
    return true;
  }
  const setters = new Map();
  const amounts = new Map();
  const handlers = new Map();
  const retained = new Set();
  const pressed = new Set();
  const displayed = new Set();
  // A callback can capture either half of a state pair. Any such reference
  // keeps all reads and writes of that pair in React, including other buttons.
  function collectNames(node, names) {
    if (ts.isIdentifier(node)) names.add(node.text);
    ts.forEachChild(node, child => collectNames(child, names));
  }
  function effect(statement) {
    const call = statement.expression;
    if (!ts.isCallExpression(call) || !ts.isIdentifier(call.expression)
      || !["useEffect", "useLayoutEffect"].includes(call.expression.text)
      || imports.get(call.expression.text) !== "react" || call.arguments.length !== 2) return false;
    const [run, deps] = call.arguments;
    // Without explicit, stable dependencies a skipped render skips the effect.
    if (!arrow(run, 0) || !ts.isArrayLiteralExpression(deps)
      || !deps.elements.every(dep => literal(dep) || ts.isIdentifier(dep) && local.has(dep.text))) return false;
    collectNames(call, retained);
    return true;
  }
  let hasTimer = false;
  for (const state of states) {
    if (mixed && ts.isExpressionStatement(state)) {
      if (!effect(state)) return;
      continue;
    }
    if (!mixed && infer && arrayDeclaration(state)) continue;
    if (ts.isExpressionStatement(state) && interval(state)) {
      hasTimer = true;
      continue;
    }
    if (imports.get("useState") !== "react" || !ts.isVariableStatement(state)
      || !(state.declarationList.flags & ts.NodeFlags.Const) || state.declarationList.declarations.length !== 1) return;
    const { name, initializer } = state.declarationList.declarations[0];
    if (ts.isIdentifier(name) && initializer && !imports.has(name.text)) {
      const init = unwrap(initializer);
      if (integer(init)) {
        if (!nativeSteps || directive || arrays.has(name.text)) return;
        amounts.set(name.text, Number(init.text));
        continue;
      }
      if (nativeSteps && !directive && ts.isArrowFunction(init)) {
        const action = step(init);
        if (mixed && !action) {
          collectNames(init, retained);
          continue;
        }
        if (!action || arrays.has(name.text)) return;
        handlers.set(name.text, action);
        edit(state, "", action.value);
        continue;
      }
      if (mixed) return;
      if (expression(init)) derived.set(name.text, init);
      else if (nativeSteps && !directive && (ts.isTemplateExpression(init) || ts.isConditionalExpression(init))) {
        const text = label(init);
        if (!text) return;
        labels.set(name.text, text);
      } else if (nativeSteps && !directive && ts.isCallExpression(init)) {
        const part = clockPart(init);
        if (!part) return;
        clockParts.set(name.text, part);
      } else return;
      edit(state, "");
      continue;
    }
    if (!ts.isArrayBindingPattern(name) || name.elements.length !== 2
      || !name.elements.every(item => ts.isBindingElement(item) && ts.isIdentifier(item.name) && !item.initializer && !item.dotDotDotToken)
      || !initializer || !ts.isCallExpression(initializer) || initializer.expression.getText(file) !== "useState"
      || initializer.arguments.length !== 1) return;
    const [value, setter] = name.elements.map(item => item.name.text);
    if (imports.has(value) || imports.has(setter)) return;
    const initial = unwrap(initializer.arguments[0]);
    local.add(value);
    if (mixed && (ts.isStringLiteral(initial) || initial.kind === ts.SyntaxKind.NullKeyword)) continue;
    if (integer(initial)) values.add(value);
    else if (nativeSteps && !directive && (initial.kind === ts.SyntaxKind.TrueKeyword || initial.kind === ts.SyntaxKind.FalseKeyword)) {
      flags.add(value);
    } else return;
    setters.set(setter, value);
    const seed = flags.has(value) ? Number(initial.kind === ts.SyntaxKind.TrueKeyword) : initial.text;
    edit(state, `const ${value} = ${prefix}Value(${seed});`, value);
  }
  for (const name of arrays) if (imports.has(name)) return;

  function navigation(handler) {
    if (ts.isIdentifier(handler)) return handler.text === "back" && imports.get("back") === "ink";
    if (!arrow(handler, 0)) return false;
    const call = unwrap(handler.body);
    if (!ts.isCallExpression(call) || !ts.isIdentifier(call.expression)) return false;
    const name = call.expression.text;
    if (imports.get(name) !== "ink") return false;
    if (name === "back") return !call.arguments.length;
    return (name === "navigate" || name === "replace") && call.arguments.length === 1 && ts.isStringLiteral(call.arguments[0]);
  }
  // A setter may be a standalone statement. An updater must return its result.
  function bodyExpression(body, statementAllowed) {
    if (!ts.isBlock(body)) return unwrap(body);
    if (body.statements.length !== 1) return;
    const [statement] = body.statements;
    if (ts.isReturnStatement(statement) && statement.expression
      || statementAllowed && ts.isExpressionStatement(statement)) return unwrap(statement.expression);
  }
  function step(handler, timerName) {
    if (!arrow(handler, 0)) return;
    const call = bodyExpression(handler.body, true);
    if (!call || !ts.isCallExpression(call) || call.arguments.length !== 1) return;
    const value = setters.get(call.expression.getText(file));
    if (!value) return;
    const update = unwrap(call.arguments[0]);
    if (flags.has(value)) {
      if (update.kind === ts.SyntaxKind.TrueKeyword || update.kind === ts.SyntaxKind.FalseKeyword) {
        return { value, change: update.kind === ts.SyntaxKind.TrueKeyword };
      }
      if (negated(update) && unwrap(update.operand).getText(file) === value) return { value, change: "toggle" };
    }
    if (!arrow(update, 1)) return;
    const [parameter] = update.parameters;
    const body = bodyExpression(update.body, false);
    if (!body) return;
    if (!ts.isIdentifier(parameter.name) || parameter.dotDotDotToken || parameter.initializer) return;
    if (flags.has(value)) {
      if (negated(body) && unwrap(body.operand).getText(file) === parameter.name.text) return { value, change: "toggle" };
      return;
    }
    if (!ts.isBinaryExpression(body) || body.left.getText(file) !== parameter.name.text) return;
    const right = unwrap(body.right);
    const amount = integer(right) ? Number(right.text)
      : ts.isIdentifier(right) && right.text !== parameter.name.text && right.text !== timerName
        ? amounts.get(right.text) : undefined;
    if (amount === undefined) return;
    if (body.operatorToken.kind === ts.SyntaxKind.PlusToken) return { value, change: amount };
    if (body.operatorToken.kind === ts.SyntaxKind.MinusToken) return { value, change: -amount };
  }

  function textPart(node) {
    node = unwrap(node);
    if (ts.isStringLiteral(node) || integer(node)) return `{${JSON.stringify(node.text)}}`;
    if (ts.isConditionalExpression(node)) {
      const condition = unwrap(node.condition);
      const invert = negated(condition);
      const flag = invert ? unwrap(condition.operand) : condition;
      if (ts.isIdentifier(flag) && flags.has(flag.text)) {
        const options = [unwrap(node.whenFalse), unwrap(node.whenTrue)];
        if (!options.every(part => ts.isStringLiteral(part) || ts.isNoSubstitutionTemplateLiteral(part))) return;
        if (invert) options.reverse();
        return `<${prefix}Text value={${flag.text}} format={{choice:${JSON.stringify(options.map(part => part.text))}}} />`;
      }
    }
    const value = expression(node);
    if (value) return `<${prefix}Text value={${value}}${directive ? "" : ' format="number"'} />`;
  }

  // A clock part may only be consumed by a complete, matching clock.
  function clockPart(node) {
    node = unwrap(node);
    if (ts.isIdentifier(node)) return clockParts.get(node.text);
    if (!ts.isCallExpression(node) || node.questionDotToken) return;
    const minutes = node.expression.getText(file) === "Math.floor";
    let argument;
    if (minutes) {
      if (shadowed("Math") || node.arguments.length !== 1) return;
      argument = unwrap(node.arguments[0]);
    } else {
      const pad = node.expression;
      if (!ts.isPropertyAccessExpression(pad) || pad.questionDotToken || pad.name.text !== "padStart"
        || node.arguments.length !== 2 || !integer(node.arguments[0]) || Number(node.arguments[0].text) !== 2
        || !ts.isStringLiteral(node.arguments[1]) || node.arguments[1].text !== "0") return;
      const string = unwrap(pad.expression);
      if (!ts.isCallExpression(string) || string.questionDotToken || string.expression.getText(file) !== "String"
        || shadowed("String") || string.arguments.length !== 1) return;
      argument = unwrap(string.arguments[0]);
    }
    const operator = minutes ? ts.SyntaxKind.SlashToken : ts.SyntaxKind.PercentToken;
    if (!ts.isBinaryExpression(argument) || argument.operatorToken.kind !== operator
      || !integer(argument.right) || Number(argument.right.text) !== 60) return;
    const input = unwrap(argument.left);
    if (integer(input)) return;
    const value = expression(input);
    if (value) return { minutes, value };
  }

  function clock(node) {
    if (directive || node.templateSpans.length !== 2) return;
    const [first, last] = node.templateSpans;
    if (first.literal.text !== ":") return;
    const mins = clockPart(first.expression), secs = clockPart(last.expression);
    if (!mins?.minutes || !secs || secs.minutes || mins.value !== secs.value) return;
    return `<${prefix}Text value={${mins.value}} format="clock" prefix={${JSON.stringify(node.head.text)}} suffix={${JSON.stringify(last.literal.text)}} />`;
  }

  function shadowed(name) {
    function binds(node) {
      if (!ts.isPropertyAccessExpression(node) && node.name && ts.isIdentifier(node.name) && node.name.text === name) return true;
      return ts.forEachChild(node, binds);
    }
    if (!shadowing.has(name)) shadowing.set(name, !!binds(file));
    return shadowing.get(name);
  }

  function label(node) {
    node = unwrap(node);
    if (ts.isIdentifier(node) && labels.has(node.text)) return labels.get(node.text);
    if (!ts.isTemplateExpression(node)) return textPart(node);
    const time = clock(node);
    if (time) return time;
    const literalText = text => text ? `{${JSON.stringify(text)}}` : "";
    let result = literalText(node.head.text);
    for (const span of node.templateSpans) {
      const part = textPart(span.expression);
      if (!part) return;
      result += part + literalText(span.literal.text);
    }
    return result;
  }

  function field(node, item) {
    if (!item) return false;
    if (ts.isPropertyAccessExpression(node)) {
      if (node.name.text in Object.prototype) return false;
      node = node.expression;
    }
    return ts.isIdentifier(node) && node.text === item;
  }
  function listProperty(name, node) {
    if (name === "items") return records(node) || ts.isIdentifier(node) && arrays.has(node.text);
    if (name !== "renderItem" && name !== "keyExtractor") return false;
    if (!arrow(node, 1)) return false;
    const [item] = node.parameters;
    if (!ts.isIdentifier(item.name) || item.initializer || item.dotDotDotToken || imports.has(item.name.text)) return false;
    const body = unwrap(node.body);
    return name === "keyExtractor" ? field(body, item.name.text) : element(body, item.name.text);
  }
  function element(node, item) {
    const opening = ts.isJsxElement(node) ? node.openingElement : ts.isJsxSelfClosingElement(node) ? node : undefined;
    if (!opening) return false;
    const kind = opening.tagName.getText(file);
    if (imports.get(kind) !== "ink") return false;
    if (!["Screen", "Stack", "Text", "Button"].includes(kind)
      && (mixed || !["Row", "List", "EmptyState"].includes(kind))) return false;
    if (kind === "List" && (item || !infer)) return false;
    const seen = new Set();
    for (const prop of opening.attributes.properties) {
      if (!ts.isJsxAttribute(prop)) return false;
      const name = prop.name.text;
      if (!name || seen.has(name) || ["ref", "step", "value", "children", "inkAction", "inkNumber", "inkLive"].includes(name)) return false;
      if ((name === "href" || name === "url") && (!routed || seen.has("onPress"))) return false;
      if (name.startsWith("on") && (item || name !== "onPress" || seen.has("href") || seen.has("url")
        || !prop.initializer || !ts.isJsxExpression(prop.initializer))) return false;
      seen.add(name);
      const attr = prop.initializer;
      if (!attr || ts.isStringLiteral(attr)) continue;
      if (!ts.isJsxExpression(attr) || !attr.expression) return false;
      if (kind === "List" && listProperty(name, unwrap(attr.expression))) continue;
      if (name === "onPress") {
        const handler = unwrap(attr.expression);
        if (routed && navigation(handler)) continue;
        if (kind !== "Button" && !(nativeSteps && kind === "Text")) return false;
        const action = ts.isIdentifier(handler) ? handlers.get(handler.text) : step(handler);
        if (!action && mixed && (ts.isArrowFunction(handler) || ts.isIdentifier(handler))) {
          collectNames(handler, retained);
          continue;
        }
        if (!action) return false;
        const { value, change } = action;
        pressed.add(value);
        if (flags.has(value)) {
          // Existing SDKs validate the helper's step as an integer. Reuse its
          // source binding and supply the boolean operation to the engine.
          edit(prop, `inkAction={{...${prefix}Step(${value},0),step:${JSON.stringify(change)}}}`, value);
        } else if (nativeSteps) {
          edit(prop, `inkAction={${prefix}Step(${value},${change})}${directive ? "" : " inkNumber"}`, value);
        } else {
          edit(opening.tagName, prefix + "Button");
          if (ts.isJsxElement(node)) edit(node.closingElement.tagName, prefix + "Button");
          edit(prop, `value={${value}} step={${change}}${directive ? "" : " inkNumber"}`);
        }
      } else if (mixed && name !== "key" && ts.isIdentifier(attr.expression) && local.has(attr.expression.text)) {
        collectNames(attr.expression, retained);
      } else if (!literal(attr.expression) && !field(attr.expression, item)) return false;
    }
    if (ts.isJsxSelfClosingElement(node)) return true;
    return node.children.every(child => {
      if (ts.isJsxText(child)) return true;
      if ((kind === "Text" || kind === "Button") && ts.isJsxExpression(child) && child.expression && !child.dotDotDotToken) {
        if (literal(unwrap(child.expression)) || field(child.expression, item)) return true;
        if (item) return false;
        const text = label(child.expression);
        if (mixed) {
          const part = unwrap(child.expression);
          if (!text) return ts.isIdentifier(part) && local.has(part.text) && !flags.has(part.text);
          // Only rewrite a label when one state owns the whole expression.
          const names = new Set();
          collectNames(part, names);
          const owners = [...names].filter(name => local.has(name));
          if (owners.length !== 1) return false;
          const [owner] = owners;
          displayed.add(owner);
          edit(child, text, owner);
        } else {
          if (!text) return false;
          edit(child, text);
        }
        return true;
      }
      return element(child, item);
    });
  }
  if (!element(unwrap(view.expression))) return;
  if (mixed) {
    if (retained.has("eval")) return;
    for (const [setter, value] of setters) if (retained.has(setter)) retained.add(value);
    for (const [name, action] of handlers) if (retained.has(name)) retained.add(action.value);
    const independent = ({ owner }) => pressed.has(owner) && displayed.has(owner) && !retained.has(owner);
    return { edits: edits.filter(independent) };
  }
  if (standalone && !hasTimer) closedScreen?.();
  return { edits, timer: hasTimer };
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
    if (!ops.length) return;
    for (const op of ops) {
      if (op.op === "insert") continue;
      // A List that fell back to React needs window callbacks while scrolling.
      if (op.op !== "create" || op.type === "List") return;
      if (op.type === "NativeList") {
        // Literal rows never change and have no event handlers.
        for (const row of op.props.items) delete row.measurementKey;
        delete op.props.onRowEvent;
        delete op.props.indexedRowEvents;
        delete op.props.onStartReached;
        delete op.props.onEndReached;
      }
    }
    const plan = JSON.stringify(ops);
    if (Buffer.byteLength(plan) > 1024 * 1024) return;
    return {
      code: `/*ink-screen-v1*/__inkCommit(${plan});globalThis.__inkReceive=()=>{};`,
      back: ops.some(op => op.type === "Navigator" && op.props.onBack),
      input: ops.some(op => op.type === "TextInput"),
    };
  } catch {
    // Environment-dependent code still runs in the normal runtime.
    return;
  }
}
