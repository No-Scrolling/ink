// Finds what a program uses that Ink does not have, which would otherwise only show when the app gets there.
//
// It reads the program after everything that cannot run has gone, so what is left counts unless the code asks first,
// as with `typeof Buffer !== "undefined"`, or in a package catches the error.

// Bun has versions of these for a browser.
const browserModules = new Set("assert buffer console constants crypto domain events http https os path process punycode querystring stream string_decoder sys timers tty url util zlib".split(" "));

/** The name of a module of Node.js which there is nothing to stand in for. */
export function absentModule(path) {
  const name = path.replace(/^node:/, "");
  return browserModules.has(name) ? undefined : name;
}
/** What marks the use of such a module in the program, until `unmark`. */
const marker = "__inkAbsent";
export const mark = name => `${marker}(${JSON.stringify(name)})`;
export const unmark = text => text.replace(new RegExp(`${marker}\\("[^"]+"\\)`, "g"), call => "({})".padEnd(call.length));

export const webNames = new Set("Blob File FormData ReadableStream WritableStream TransformStream ByteLengthQueuingStrategy CountQueuingStrategy WebSocket MessageEvent CloseEvent URL URLSearchParams fetch Headers Request Response".split(" "));
const instead = new Map(Object.entries({
  localStorage: "@ink/store", sessionStorage: "@ink/store", indexedDB: "@ink/store",
  setImmediate: "setTimeout", requestAnimationFrame: "setTimeout",
}));

export function describe(name) {
  if (webNames.has(name)) return `Ink has no ${name} without @ink/network; import "@ink/network" in the app`;
  if (name === "eval" || name === "new Function") return `Ink has no ${name}, because a release cannot compile code`;
  return `Ink has no ${name}${instead.has(name) ? `; use ${instead.get(name)}` : ""}`;
}

const functions = new Set(["FunctionDeclaration", "FunctionExpression", "ArrowFunctionExpression"]);
const exits = new Set(["ReturnStatement", "ThrowStatement", "ContinueStatement", "BreakStatement"]);

/**
 * What `text` uses unguarded, as `{ name, node }`. `names` is what `scope.ts` says of it, and `known` the globals there
 * are. In a module that is not the app's own, asking anywhere shows that its author knows, and so does catching the error.
 */
export function missing({ text, names, known, imported, asksForGlobal, isOwn, moduleOf }) {
  const absent = new Map();
  for (const [name, uses] of names.undeclared) {
    if (known.has(name) || imported.has(name) || name.startsWith("__ink") || name.startsWith("__INK") || uses.some(use => use.write)) continue;
    absent.set(name, uses.map(use => use.node));
  }
  const compilers = ["eval", "Function"].flatMap(name => names.undeclared.get(name) ?? []);
  if (!absent.size && !compilers.length && !names.undeclared.has(marker)) return [];

  const parents = new Map(), given = new Set();
  const isGlobal = node => node.type === "Identifier" && (node.name === "globalThis" || /\bglobalThis\b/.test(sliceOf(initialOf(node))));
  const sliceOf = node => node ? text.slice(node.start, node.end) : "";
  /** What a variable that is set once holds. */
  function initialOf(node) {
    const binding = names.bindingOf.get(node), declarator = binding && parents.get(binding.uses.find(use => use.declares)?.node);
    return declarator?.type === "VariableDeclarator" && declarator.id.type === "Identifier" && binding.writes === 0 ? declarator.init : undefined;
  }
  function isTried(node) {
    for (let parent = parents.get(node); parent; node = parent, parent = parents.get(node)) if (parent.type === "TryStatement" && node === parent.block && parent.handler) return true;
    return false;
  }
  const calls = [], asked = new Set();
  (function walk(node) {
    if (node.type === "CallExpression" || node.type === "AssignmentExpression") calls.push(node);
    // Libraries take the global object under many names, so any property of the name counts.
    const about = node.type === "UnaryExpression" && node.operator === "typeof" ? node.argument.name : node.type === "MemberExpression" && !node.computed ? node.property.name : undefined;
    if (absent.has(about)) asked.add(`${moduleOf(node)} ${about}`);
    if (node.type === "Identifier" && absent.has(node.name) && isTried(node)) asked.add(`${moduleOf(node)} ${node.name}`);
    for (const key in node) for (const child of Array.isArray(node[key]) ? node[key] : [node[key]]) {
      if (child && typeof child.type === "string") { parents.set(child, node); walk(child); }
    }
  })(names.program.node);
  // A program can bring its own, on the global object.
  for (const node of calls) {
    if (node.type === "AssignmentExpression") {
      if (node.left.type === "MemberExpression" && !node.left.computed && isGlobal(node.left.object)) given.add(node.left.property.name);
    } else if (node.callee.type === "MemberExpression" && node.arguments[0] && isGlobal(node.arguments[0])) {
      const [, second] = node.arguments;
      if (node.callee.property.name === "defineProperty" && second?.type === "Literal") given.add(second.value);
      if (node.callee.property.name === "assign") for (const argument of node.arguments.slice(1)) {
        const object = initialOf(argument) ?? argument;
        if (object.type === "ObjectExpression") for (const { key } of object.properties) given.add(key?.name ?? key?.value);
      }
    }
  }
  for (const name of given) absent.delete(name);

  /** Whether an expression asks for something that Ink does not have, itself or through a variable or function. */
  function asks(node, depth = 0) {
    if (!node || depth > 4) return false;
    if (node.type === "UnaryExpression" && node.operator === "typeof" && node.argument.type === "Identifier") return isAbsent(node.argument.name) || asks(node.argument, depth);
    if (node.type === "MemberExpression" && isGlobal(node.object) && isAbsent(node.computed ? node.property.value : node.property.name)) return true;
    if (node.type === "BinaryExpression" && node.operator === "in" && isGlobal(node.right) && isAbsent(node.left.value)) return true;
    if (node.type === "Identifier") {
      const binding = names.bindingOf.get(node), held = initialOf(node) ?? binding?.known?.node;
      return !!held && asks(functions.has(held.type) ? held.body : held, depth + 1);
    }
    for (const key in node) for (const child of Array.isArray(node[key]) ? node[key] : [node[key]]) {
      if (child && typeof child.type === "string" && !(key === "property" && !node.computed) && asks(child, depth)) return true;
    }
    return false;
  }
  const isAbsent = name => absent.has(name) || name === "eval" || !known.has(name) && names.undeclared.has(name);

  /** Whether a plain `typeof` test holds when what it asks for is not there, or `undefined` if the test is not that plain. */
  function holdsWithout({ type, operator, left, right }) {
    if (type !== "BinaryExpression" || left.type !== "UnaryExpression" || left.operator !== "typeof" || right.type !== "Literal") return;
    // The bundler shortens `=== "undefined"` to `> "u"`.
    if (right.value === "undefined" || right.value === "u") return /^(?:==|===|>)$/.test(operator);
    return /^!==?$/.test(operator);
  }
  const leaves = node => !!node && (exits.has(node.type) || node.type === "BlockStatement" && leaves(node.body.at(-1)));
  const visiting = new Set();
  /** Whether an expression is a method that every engine has, as in `Function.prototype.bind || replacement`. */
  const isBuiltIn = node => node.type === "MemberExpression" && node.object.type === "MemberExpression" && node.object.property.name === "prototype" && known.has(node.object.object.name);
  /** Whether a function only calls what it is given at a place where it catches errors. */
  function catches(call, argument) {
    const called = names.bindingOf.get(call.callee), func = (called?.known?.node ?? initialOf(call.callee));
    const uses = names.bindingOf.get(func?.params?.[call.arguments.indexOf(argument)])?.uses.filter(use => !use.declares);
    return !!uses?.length && uses.every(use => isTried(use.node));
  }
  /** Whether nothing reaches a place without asking. */
  function guarded(place) {
    const app = isOwn(moduleOf(place));
    let deferred = 0;
    for (let node = place, parent = parents.get(node); parent; node = parent, parent = parents.get(node)) {
      if (parent.type === "UnaryExpression" && parent.operator === "typeof") return true;
      // Code which takes text or a function as it comes, as timers do, compiles only the text.
      if (!app && place.name === "Function" && parent.type === "LogicalExpression" && node === parent.right && /\btypeof\b/.test(sliceOf(parent.left))) return true;
      if ((parent.type === "IfStatement" || parent.type === "ConditionalExpression") && node !== parent.test && asks(parent.test) && holdsWithout(parent.test) !== (node === parent.consequent)) return true;
      if (parent.type === "LogicalExpression" && node === parent.right && (asks(parent.left) && holdsWithout(parent.left) !== (parent.operator === "&&") || isBuiltIn(parent.left))) return true;
      if (parent.type === "TryStatement" && node === parent.block && parent.handler && !app) return true;
      const statements = Array.isArray(parent.body) ? parent.body : parent.type === "SwitchCase" ? parent.consequent : [];
      for (const statement of statements) {
        if (statement === node) break;
        if (statement.type === "IfStatement" && leaves(statement.consequent) && asks(statement.test) && holdsWithout(statement.test) !== false) return true;
      }
      if (functions.has(node.type)) {
        deferred++;
        if (!app && parent.type === "CallExpression" && parent.callee !== node && catches(parent, node)) return true;
      }
      // Code in a function runs only where something uses the function.
      if (deferred && (node.type === "FunctionDeclaration" || node.type === "ClassDeclaration" || parent.type === "VariableDeclarator" && node === parent.init)) {
        const binding = names.bindingOf.get(node.id ?? parent.id);
        const uses = binding?.uses.filter(use => !use.declares && !use.write) ?? [];
        if (!binding || binding.writes || !uses.length) continue;
        if (visiting.has(binding)) return true;
        visiting.add(binding);
        const all = uses.every(use => within(use.node, node) || (deferred > 1 && aliasOf(use.node)?.every(guarded)) || guarded(use.node));
        visiting.delete(binding);
        if (all) return true;
      }
    }
    return false;
  }
  /** Where the exports of a CommonJS module are used, if the call which loads it is what a variable holds. */
  function aliasOf(node) {
    const call = parents.get(node), declarator = parents.get(call);
    if (call.type !== "CallExpression" || call.callee !== node || declarator?.type !== "VariableDeclarator") return;
    return names.bindingOf.get(declarator.id)?.uses.filter(use => !use.declares).map(use => use.node);
  }
  function within(node, outer) {
    return node.start >= outer.start && node.end <= outer.end;
  }

  const found = [];
  const report = (name, node) => {
    const module = moduleOf(node);
    if (!(asked.has(`${module} ${name}`) && !isOwn(module)) && !guarded(node)) found.push({ name, node });
  };
  for (const [name, nodes] of absent) for (const node of nodes) report(name, node);
  for (const { node } of compilers) {
    const call = parents.get(node);
    if (!/^(?:Call|New)Expression$/.test(call.type) || call.callee !== node || !call.arguments.length || asksForGlobal(parents.get(call))) continue;
    report(node.name === "Function" ? "new Function" : "eval", node);
  }
  for (const { node } of names.undeclared.get(marker) ?? []) {
    const call = parents.get(node);
    let wrapper = call;
    while (wrapper && wrapper.type !== "VariableDeclarator") wrapper = parents.get(wrapper);
    const name = call.arguments[0].value;
    for (const use of names.bindingOf.get(wrapper?.id)?.uses ?? []) {
      if (use.declares) continue;
      // What a module imports is a variable, and only using that needs what the module has.
      let holder = use.node;
      while (/^(?:Call|Member)Expression$/.test(parents.get(holder)?.type)) holder = parents.get(holder);
      const declarator = parents.get(holder), binding = declarator?.type === "VariableDeclarator" ? names.bindingOf.get(declarator.id) : undefined;
      if (!binding) report(name, use.node);
      else for (const each of binding.uses) if (!each.declares) report(name, each.node);
    }
  }
  return found;
}

/** The lines of a source file that name a module. */
export function importLines(ts, path, source, isModule) {
  const file = ts.createSourceFile(path, source, ts.ScriptTarget.Latest, true);
  return linesOf(file, nodesOf(ts, file, node => ts.isStringLiteralLike(node) && isModule(node.text)
    && [ts.isImportDeclaration, ts.isExportDeclaration, ts.isExternalModuleReference, ts.isCallExpression].some(is => is(node.parent))));
}

/** The lines of a source file that use a global which it does not declare, as `code` does, which the bundler made of one of them. */
export function nameLines(ts, path, source, name, code) {
  const file = ts.createSourceFile(path, source, ts.ScriptTarget.Latest, true);
  const checker = ts.createProgram([path], { allowJs: true, noLib: true, noResolve: true, target: ts.ScriptTarget.Latest, jsx: ts.JsxEmit.Preserve }, {
    ...ts.createCompilerHost({}), getSourceFile: each => each === path ? file : undefined, fileExists: each => each === path,
  }).getTypeChecker();
  const compiles = name === "eval" || name === "new Function", word = compiles ? name.split(" ").at(-1) : name;
  const uses = nodesOf(ts, file, node => {
    const { parent } = node;
    if (!ts.isIdentifier(node) || node.text !== word || ts.isTypeOfExpression(parent) || ts.isPartOfTypeNode(node)) return false;
    if (parent.name === node && !ts.isShorthandPropertyAssignment(parent) || compiles && !((ts.isCallExpression(parent) || ts.isNewExpression(parent)) && parent.expression === node)) return false;
    const symbol = ts.isShorthandPropertyAssignment(parent) ? checker.getShorthandAssignmentValueSymbol(parent) : checker.getSymbolAtLocation(node);
    return !symbol?.declarations?.some(declaration => declaration.getSourceFile() === file && !(ts.getCombinedModifierFlags(declaration) & ts.ModifierFlags.Ambient));
  });
  // The bundler changes little of what follows a name, so the use that goes on like the code for longest is the one.
  const plain = text => text.slice(0, 400).replace(/[\s;]/g, "").replace(/['`]/g, '"');
  const wanted = plain(code), alike = uses.map(node => {
    const text = plain(source.slice(node.getStart()));
    let length = 0;
    while (length < wanted.length && text[length] === wanted[length]) length++;
    return length;
  });
  return linesOf(file, uses.filter((_, index) => alike[index] === Math.max(...alike)));
}

function nodesOf(ts, file, matches) {
  const found = [];
  (function visit(node) {
    if (matches(node)) found.push(node);
    ts.forEachChild(node, visit);
  })(file);
  return found;
}

const linesOf = (file, nodes) => [...new Set(nodes.map(node => file.getLineAndCharacterOfPosition(node.getStart()).line + 1))];
