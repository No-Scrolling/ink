// Which barcode formats a module can ask for, so that an app carries only their readers and writers.
//
// A format is used if its name is written anywhere in a module. That is enough only when every call which
// asks for a format writes it there: a value which could come from anywhere else keeps them all.

export const allFormats = ["qr", "aztec", "data-matrix", "pdf417", "codabar", "code-39", "code-93", "code-128", "ean-8", "ean-13", "itf", "upc-a", "upc-e"];

/** The packages which hold the lists of names, and pass on what they are given. */
const ownPackages = new Set(["@ink/barcode", "@ink/camera"]);

export function codeFormats(ts, source, packageName) {
  const result = { barcode: false, scanner: false, open: false, written: [] };
  if (ownPackages.has(packageName)) return result;
  const ink = packageName === "ink" || packageName?.startsWith("@ink/");
  // The local names of `Barcode` and `useCodeScanner`, and every use of each name.
  const callers = new Map();
  const identifiers = new Map();
  const declarations = new Map();
  const isAsking = text => /^@ink\/(?:barcode(?:\/scan)?|camera\/internal)$/.test(text);

  function visit(node) {
    if ((ts.isStringLiteral(node) || ts.isNoSubstitutionTemplateLiteral(node)) && !ink && allFormats.includes(node.text)) result.written.push(node.text);
    if ((ts.isImportDeclaration(node) || ts.isExportDeclaration(node)) && node.moduleSpecifier && isAsking(node.moduleSpecifier.text)) {
      const clause = node.importClause;
      if (ts.isExportDeclaration(node)) {
        if (!node.isTypeOnly) result.open = true;
      } else if (clause && !clause.isTypeOnly) {
        const named = clause.namedBindings;
        if (clause.name || (named && !ts.isNamedImports(named))) result.open = true;
        else for (const element of named?.elements ?? []) {
          const name = (element.propertyName ?? element.name).text;
          if (name === "Barcode" || name === "useCodeScanner") callers.set(element.name.text, name);
          else if (name === "useSession") result.open = true;
        }
      }
      return;
    }
    if (ts.isCallExpression(node) && (node.expression.kind === ts.SyntaxKind.ImportKeyword || node.expression.getText(source) === "require")
      && node.arguments[0] && ts.isStringLiteral(node.arguments[0]) && isAsking(node.arguments[0].text)) result.open = true;
    if (ts.isIdentifier(node)) {
      identifiers.set(node.text, [...identifiers.get(node.text) ?? [], node]);
      const parent = node.parent;
      if ((ts.isVariableDeclaration(parent) || ts.isParameter(parent) || ts.isBindingElement(parent) || ts.isFunctionDeclaration(parent)
        || ts.isImportSpecifier(parent) || ts.isImportClause(parent)) && parent.name === node) declarations.set(node.text, [...declarations.get(node.text) ?? [], parent]);
    }
    ts.forEachChild(node, visit);
  }
  visit(source);

  /** The expressions which only wrap another. */
  function bare(node) {
    while (node && (ts.isParenthesizedExpression(node) || ts.isAsExpression(node) || ts.isSatisfiesExpression(node) || ts.isNonNullExpression(node))) node = node.expression;
    return node;
  }
  /** The value of a name which the module gives once and never changes. */
  function constant(node) {
    const [declaration, ...others] = declarations.get(node.text) ?? [];
    if (!declaration || others.length || !ts.isVariableDeclaration(declaration) || !(declaration.parent.flags & ts.NodeFlags.Const)) return;
    return bare(declaration.initializer);
  }
  /** Whether a value can only be one of the strings written for it. */
  function written(node, seen = new Set()) {
    node = bare(node);
    if (!node || seen.has(node)) return false;
    seen.add(node);
    if (ts.isStringLiteral(node) || ts.isNoSubstitutionTemplateLiteral(node)) return true;
    if (ts.isJsxExpression(node)) return written(node.expression, seen);
    if (ts.isConditionalExpression(node)) return written(node.whenTrue, seen) && written(node.whenFalse, seen);
    if (ts.isBinaryExpression(node) && [ts.SyntaxKind.BarBarToken, ts.SyntaxKind.QuestionQuestionToken].includes(node.operatorToken.kind)) return written(node.left, seen) && written(node.right, seen);
    return ts.isIdentifier(node) && written(constant(node), seen);
  }
  /** As `written`, of a list which nothing else can add to. */
  function list(node) {
    node = bare(node);
    if (node && ts.isIdentifier(node)) {
      // The declaration and this use.
      if (identifiers.get(node.text).length !== 2) return false;
      node = constant(node);
    }
    return !!node && ts.isArrayLiteralExpression(node) && node.elements.every(element => written(element));
  }
  const key = property => property.name && (ts.isIdentifier(property.name) || ts.isStringLiteral(property.name)) ? property.name.text : undefined;
  /** The value of `name` in an object which shows all of its properties. */
  function property(node, name) {
    node = bare(node);
    if (!node || !ts.isObjectLiteralExpression(node) || node.properties.some(item => ts.isSpreadAssignment(item) || key(item) === undefined)) return;
    const found = node.properties.findLast(item => key(item) === name);
    if (found && ts.isShorthandPropertyAssignment(found)) return found.name;
    return found && ts.isPropertyAssignment(found) ? found.initializer : undefined;
  }
  /** Whether a use of `Barcode` writes its format. */
  function element(node) {
    const parent = node.parent;
    if (ts.isJsxClosingElement(parent)) return true;
    if ((ts.isJsxOpeningElement(parent) || ts.isJsxSelfClosingElement(parent)) && parent.tagName === node) {
      const attributes = parent.attributes.properties;
      if (attributes.some(ts.isJsxSpreadAttribute)) return false;
      return written(attributes.findLast(item => item.name.getText(source) === "format")?.initializer);
    }
    return ts.isCallExpression(parent) && parent.arguments[0] === node
      && /(?:^|\.)_*(?:node|createElement|jsx|jsxs|jsxDEV)$/.test(parent.expression.getText(source))
      && written(property(parent.arguments[1], "format"));
  }

  for (const [local, name] of callers) {
    for (const node of identifiers.get(local) ?? []) {
      const parent = node.parent;
      if (ts.isImportSpecifier(parent) || ts.isTypeQueryNode(parent)) continue;
      if ((ts.isPropertyAccessExpression(parent) || ts.isPropertyAssignment(parent) || ts.isPropertySignature(parent)) && parent.name === node) continue;
      if (name === "Barcode") {
        result.barcode = true;
        result.open ||= !element(node);
      } else {
        result.scanner = true;
        result.open ||= !(ts.isCallExpression(parent) && parent.expression === node && list(property(parent.arguments[0], "formats")));
      }
    }
  }
  return result;
}
