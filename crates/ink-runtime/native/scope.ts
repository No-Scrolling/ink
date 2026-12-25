// Finds what each name refers to and where its value can live.

export type Node = any;

export interface Binding {
  name: string;
  kind: "var" | "let" | "const" | "class" | "function" | "param" | "name" | "catch" | "special";
  func: Func;
  scope: Scope;
  /** Where the binding gets its first value: a use before this may find it without one. */
  ready: number;
  /** Assignments after the first value. */
  writes: number;
  /** Made again on each turn of a loop. */
  loop: boolean;
  /** Its declaration can be skipped, as in a `switch`. */
  skippable: boolean;
  /** The function it always holds. */
  known?: Func;
  uses: Use[];
  /** `global`: a variable of the instance. `cell`: a box that closures share. */
  storage: "local" | "global" | "cell";
  /** A `var` that is always set before it is used. */
  certain: boolean;
  /** Some use must check that it has a value. */
  checked: boolean;
  /** The literal it always holds, which stands for it wherever it is read. */
  constant?: Node;
  global?: number;
}

export interface Use { node: Node; func: Func; write: boolean; call: boolean; /** Gives a declared name its first value. */ declares: boolean }

export interface Scope { parent?: Scope; func: Func; names: Map<string, Binding>; start: number; loop: number; functions: Node[]; switch?: boolean; privates?: Map<string, string> }

export interface Func {
  id: number;
  node: Node;
  name: string;
  /** Where the name is in the text, if it is that of a variable, function or class. */
  nameAt?: number;
  parent?: Func;
  scope: Scope;
  arrow: boolean;
  async: boolean;
  generator: boolean;
  kind: "program" | "function" | "arrow" | "method" | "getter" | "setter" | "constructor" | "derived" | "fields";
  /** Runs once, so its variables can be variables of the instance. */
  once: boolean;
  /** Where its closure is made. A hoisted function is made where its block starts. */
  made: number;
  /** The earliest place in its parent from which it can run. */
  reach: number;
  static: boolean;
  loops: number;
  special: Map<string, Binding>;
  captures: Binding[];
  /** Used as a value, not only called by name. */
  escapes: boolean;
  children: Func[];
  binding?: Binding;
  /** It uses its own closure. */
  selfUsed?: boolean;
}

/** Statements of the program that become one C function. A compiler takes far too long over a program in one piece. */
export interface Part { nodes: Node[]; start: number; end: number; /** Which of the places it is in. */ place: number }
const PART_LENGTH = 6000;

export interface Resolution { program: Func; parts: Part[]; funcs: Func[]; bindings: Binding[]; undeclared: Map<string, Use[]>; globals: number; bindingOf: Map<Node, Binding>; scopeOf: Map<Node, Scope>; funcOf: Map<Node, Func> }

/** Keeps what was found out about a node on it, out of sight of code that walks the tree. */
function note<V>(node: Node, name: string, value: V): V {
  Object.defineProperty(node, name, { value, enumerable: false });
  return value;
}

/** The property that a key which is not computed names. */
export const keyText = (key: Node): string => key.name ?? (key.bigint === undefined ? String(key.value) : BigInt(key.bigint).toString());

/** The text that an expression is, when it is written out. */
export const textOf = (node: Node): string | undefined =>
  node.type === "Literal" && typeof node.value === "string" ? node.value : node.type === "TemplateLiteral" && !node.expressions.length ? node.quasis[0].value.cooked : undefined;

/** Whether this is `Function("return this")()`, which is how a library asks for the global object without knowing its name. */
export const asksForGlobal = ({ type, callee: made }: Node): boolean =>
  type === "CallExpression" && (made.type === "CallExpression" || made.type === "NewExpression") && made.callee.name === "Function" && made.arguments.length === 1 && /^\s*return this;?\s*$/.test(textOf(made.arguments[0]) ?? "");

const functionTypes = new Set(["FunctionDeclaration", "FunctionExpression", "ArrowFunctionExpression"]);

/** A part has the statements of one of `places` or of none. */
function divide(nodes: Node[], places: { start: number; end: number }[]): Part[] {
  const parts: Part[] = [];
  for (const node of nodes) {
    const place = places.findIndex(({ start, end }) => node.start >= start && node.start < end), last = parts.at(-1);
    if (last?.place === place && node.end - last.start < PART_LENGTH) { last.nodes.push(node); last.end = node.end; }
    else parts.push({ nodes: [node], start: node.start, end: node.end, place });
  }
  return parts;
}

export function resolve(ast: Node, places: { start: number; end: number }[] = []): Resolution {
  const funcs: Func[] = [];
  const bindingOf = new Map<Node, Binding>(), scopeOf = new Map<Node, Scope>(), funcOf = new Map<Node, Func>();
  const undeclared = new Map<string, Use[]>();
  const bindings: Binding[] = [];
  let privates = 0;
  const pending: { name: string; scope: Scope; use: Use }[] = [];

  const makeScope = (func: Func, parent: Scope | undefined, start: number): Scope =>
    ({ parent, func, names: new Map(), start, loop: func.loops, functions: [] });

  function makeFunc(node: Node, parent: Func | undefined, kind: Func["kind"], name: string): Func {
    const func: Func = {
      id: funcs.length, node, name, parent, scope: undefined!, arrow: kind === "arrow", async: !!node.async, generator: !!node.generator, kind,
      once: kind === "program", made: node.start ?? 0, reach: node.start ?? 0, static: !!node.static, loops: 0, special: new Map(), captures: [], escapes: false, children: [],
    };
    funcs.push(func);
    parent?.children.push(func);
    return func;
  }

  function declare(scope: Scope, name: string, kind: Binding["kind"], ready: number): Binding {
    // What `using` declares is a constant that its block also disposes of.
    if ((kind as string) === "using" || (kind as string) === "await using") kind = "const";
    const old = scope.names.get(name);
    if (old) {
      if (kind === "var" || kind === "function") {
        if (kind === "function") { old.kind = "function"; old.ready = scope.start; }
        return old;
      }
    }
    const binding: Binding = { name, kind, func: scope.func, scope, ready, writes: 0, loop: scope.loop > 0, skippable: false, uses: [], storage: "local", certain: false, checked: false };
    scope.names.set(name, binding);
    bindings.push(binding);
    return binding;
  }

  const patternNames = (node: Node, each: (id: Node) => void): void => {
    if (!node) return;
    switch (node.type) {
      case "Identifier": return each(node);
      case "ObjectPattern": return node.properties.forEach((p: Node) => patternNames(p.type === "RestElement" ? p.argument : p.value, each));
      case "ArrayPattern": return node.elements.forEach((e: Node) => patternNames(e, each));
      case "AssignmentPattern": return patternNames(node.left, each);
      case "RestElement": return patternNames(node.argument, each);
    }
  };

  /** Declares every `var` of a function body, leaving nested functions alone. */
  function hoist(node: Node, scope: Scope, top = false) {
    if (!node || typeof node !== "object") return;
    if (Array.isArray(node)) { for (const item of node) hoist(item, scope, top); return; }
    if (functionTypes.has(node.type) || node.type === "ClassDeclaration" || node.type === "ClassExpression") return;
    if (node.type === "VariableDeclaration" && node.kind === "var") {
      for (const declarator of node.declarations) patternNames(declarator.id, id => {
        const known = scope.names.has(id.name);
        const binding = declare(scope, id.name, "var", declarator.end);
        if (known) { binding.certain = false; if (declarator.init) binding.writes++; }
        else binding.certain = top && !!declarator.init;
      });
    }
    for (const key in node) if (key !== "type" && typeof node[key] === "object") hoist(node[key], scope);
  }

  /** Declares the `let`, `const`, class and function names of a block. */
  function declareBlock(body: Node[], scope: Scope) {
    for (const statement of body) {
      const node = statement.type === "LabeledStatement" ? statement.body : statement;
      if (node.type === "VariableDeclaration" && node.kind !== "var") {
        for (const declarator of node.declarations) patternNames(declarator.id, id => { declare(scope, id.name, node.kind, declarator.end).skippable = !!scope.switch; });
      } else if (node.type === "ClassDeclaration") declare(scope, node.id.name, "class", node.end).skippable = !!scope.switch;
      else if (node.type === "FunctionDeclaration") {
        const existing = scope.names.get(node.id.name);
        const binding = declare(scope, node.id.name, "function", scope.start);
        if (existing) binding.writes++;
        scope.functions.push(node);
      }
    }
  }

  const special = (func: Func, name: string): Binding => {
    let owner = func;
    while (owner.arrow && owner.parent) owner = owner.parent;
    let binding = owner.special.get(name);
    if (!binding) {
      binding = { name, kind: "special", func: owner, scope: owner.scope, ready: -1, writes: 0, loop: false, skippable: false, uses: [], storage: "local", certain: false, checked: false };
      // `super()` gives `this` its value in a derived constructor.
      if (name === "this" && owner.kind === "derived") { binding.writes = 1; binding.checked = true; }
      owner.special.set(name, binding);
      bindings.push(binding);
    }
    return binding;
  };

  const reference = (node: Node, name: string, scope: Scope, extra: Partial<Use> = {}) =>
    pending.push({ name, scope, use: { node, func: scope.func, write: false, call: false, declares: false, ...extra } });
  const useSpecial = (node: Node, name: string, scope: Scope) => {
    const binding = special(scope.func, name);
    bindingOf.set(node, binding);
    binding.uses.push({ node, func: scope.func, write: false, call: false, declares: false });
  };

  function visitFunction(node: Node, scope: Scope, kind: Func["kind"], name = "", hoisted = false, once = false): Func {
    const func = makeFunc(node, scope.func, kind, node.id?.name ?? name);
    func.nameAt = node.id?.start ?? node.nameAt;
    funcOf.set(node, func);
    func.once = once;
    func.made = hoisted ? scope.start : node.start;
    if (hoisted) func.reach = Infinity;
    let outer = scope;
    if (node.type === "FunctionExpression" && node.id) {
      // A function expression's own name is only in reach inside it.
      outer = makeScope(func, scope, node.start);
      const binding = declare(outer, node.id.name, "name", -1);
      binding.known = func;
      func.binding = binding;
    }
    func.scope = makeScope(func, outer, node.start);
    const plain = (parameter: Node) => parameter.type === "Identifier" || parameter.type === "RestElement" && plain(parameter.argument);
    const simple = node.params.every(plain);
    for (const parameter of node.params) patternNames(parameter, id => declare(func.scope, id.name, "param", simple ? -1 : parameter.end));
    // Expressions among the parameters do not see what the body declares.
    const early = simple ? func.scope : makeScope(func, outer, node.start);
    if (!simple) early.names = new Map(func.scope.names);
    for (const parameter of node.params) visitPattern(parameter, early);
    if (node.body.type === "BlockStatement") {
      hoist(node.body.body, func.scope, true);
      declareBlock(node.body.body, func.scope);
      scopeOf.set(node.body, func.scope);
      visitFunctions(func.scope);
      visit(node.body.body, func.scope);
    } else visit(node.body, func.scope);
    return func;
  }

  function visitFunctions(scope: Scope) {
    for (const node of scope.functions) {
      const func = visitFunction(node, scope, "function", "", true);
      const binding = scope.names.get(node.id.name)!;
      bindingOf.set(node.id, binding);
      binding.known = func;
      func.binding = binding;
    }
  }

  /** The defaults and computed keys inside a declared pattern. */
  function visitPattern(node: Node, scope: Scope) {
    if (!node) return;
    switch (node.type) {
      case "Identifier": reference(node, node.name, scope, { write: true, declares: true }); return;
      case "ObjectPattern":
        for (const property of node.properties) {
          if (property.type === "RestElement") { visitPattern(property.argument, scope); continue; }
          if (property.computed) visit(property.key, scope);
          visitPattern(property.value, scope);
        }
        return;
      case "ArrayPattern": node.elements.forEach((element: Node) => visitPattern(element, scope)); return;
      case "AssignmentPattern": visitPattern(node.left, scope); visitNamed(node.right, scope, node.left); return;
      case "RestElement": visitPattern(node.argument, scope); return;
      default: visit(node, scope);
    }
  }

  /** The same for a pattern that is assigned to. */
  function visitTarget(node: Node, scope: Scope) {
    if (!node) return;
    switch (node.type) {
      case "Identifier": reference(node, node.name, scope, { write: true }); return;
      case "ObjectPattern":
        for (const property of node.properties) {
          if (property.type === "RestElement") { visitTarget(property.argument, scope); continue; }
          if (property.computed) visit(property.key, scope);
          visitTarget(property.value, scope);
        }
        return;
      case "ArrayPattern": node.elements.forEach((element: Node) => visitTarget(element, scope)); return;
      case "AssignmentPattern": visitTarget(node.left, scope); visitNamed(node.right, scope, node.left); return;
      case "RestElement": visitTarget(node.argument, scope); return;
      default: visit(node, scope);
    }
  }

  const accessorName = ({ kind }: Node) => kind === "get" || kind === "set" ? `${kind} ` : "";
  const anonymous = (node: Node) => (functionTypes.has(node?.type) || node?.type === "ClassExpression") && !node.id;
  /** An anonymous function takes the name of what it is assigned to. */
  function visitNamed(node: Node, scope: Scope, target: Node) {
    if (anonymous(node) && target?.type === "Identifier") { node.inferred = target.name; node.nameAt = target.start; }
    visit(node, scope);
  }

  /** The class or object whose method `super` is used in keeps what `super` looks properties up on. */
  function visitClass(node: Node, scope: Scope) {
    const inner = makeScope(scope.func, scope, node.start);
    scopeOf.set(node, inner);
    inner.privates = new Map();
    for (const { key } of node.body.body) if (key?.type === "PrivateIdentifier" && !inner.privates.has(key.name)) inner.privates.set(key.name, `P_${privates++}_${key.name.replace(/\W/g, "_")}`);
    for (const { key } of node.body.body) if (key?.type === "PrivateIdentifier") visit(key, inner);
    // The class is made before anything that can use these, except for what it extends.
    if (node.id) declare(inner, node.id.name, "const", node.superClass?.end ?? -1);
    declare(inner, "#home", "const", -1);
    declare(inner, "#static", "const", -1);
    if (node.superClass) visit(node.superClass, inner);
    const elements: Node[] = node.body.body;
    for (const element of elements) if (element.computed) {
      visit(element.key, inner);
      if (element.type === "PropertyDefinition") {
        // The name of a field is worked out once, with the class.
        element.keyName = `#key${element.start}`;
        declare(inner, element.keyName, "const", -1);
      }
    }
    const isPrivate = (element: Node) => element.key?.type === "PrivateIdentifier";
    const fields = elements.filter(element => !element.static && (element.type === "PropertyDefinition" || element.type === "MethodDefinition" && isPrivate(element)));
    const named = (value: Node, element: Node) => {
      if (anonymous(value) && !element.computed) value.inferred = (isPrivate(element) ? "#" : "") + keyText(element.key);
    };
    if (fields.length) {
      // The initialisers of fields are one method, which the constructor calls.
      const method = { type: "FunctionExpression", start: node.body.start, end: node.end, params: [], body: { type: "BlockStatement", start: node.body.start, end: node.end, body: [] } };
      note(node, "fieldsNode", method);
      note(node, "fields", fields);
      note(method, "fields", fields);
      const binding = declare(inner, "#fields", "const", -1);
      const func = visitFunction(method, inner, "fields");
      func.binding = binding;
      binding.known = func;
      useSpecial(method, "this", func.scope);
      for (const field of fields) {
        if (field.keyName) reference(note(field, "keyUse", {}), field.keyName, func.scope);
        if (field.type === "MethodDefinition") {
          // Every object of the class shares its private methods.
          field.methodName = `#method${field.start}`;
          declare(inner, field.methodName, "const", -1);
          reference(note(field, "methodUse", {}), field.methodName, func.scope);
          method_(field, inner);
        } else if (field.value) { named(field.value, field); visit(field.value, func.scope); }
      }
    }
    const made = visitFunction(note(node, "constructorNode", constructorOf(node, elements)), inner, node.superClass ? "derived" : "constructor", node.id?.name ?? node.inferred ?? "");
    made.nameAt = node.id?.start ?? node.nameAt;
    made.escapes = true;
    if (fields.length && !node.superClass) {
      useSpecial(node.constructorNode, "this", made.scope);
      reference(note(node.constructorNode, "fieldsUse", {}), "#fields", made.scope, { call: true });
    }
    if (node.superClass) useSpecial(node.constructorNode, "this", made.scope);
    for (const element of elements) {
      if (element.type === "MethodDefinition") {
        if (element.kind !== "constructor" && !fields.includes(element)) method_(element, inner);
      } else if (element.type === "PropertyDefinition" && element.static && element.value) {
        named(element.value, element);
        note(element, "thunk", { type: "FunctionExpression", static: true, start: element.value.start, end: element.end, params: [], body: element.value });
        visitFunction(element.thunk, inner, "method");
      } else if (element.type === "StaticBlock") {
        note(element, "thunk", { type: "FunctionExpression", static: true, start: node.end, end: node.end, params: [], body: { type: "BlockStatement", body: element.body, start: node.end, end: node.end } });
        visitFunction(element.thunk, inner, "method");
      }
    }
  }
  function method_(element: Node, scope: Scope) {
    const name = element.computed ? "" : accessorName(element) + (element.key.type === "PrivateIdentifier" ? "#" : "") + keyText(element.key);
    note(element.value, "static", element.static);
    const func = visitFunction(element.value, scope, element.kind === "get" ? "getter" : element.kind === "set" ? "setter" : "method", name);
    func.escapes = true;
  }
  function constructorOf(node: Node, elements: Node[]): Node {
    const own = elements.find(element => element.type === "MethodDefinition" && element.kind === "constructor");
    if (own) return own.value;
    const at = { start: node.body.start, end: node.end };
    // `super` gets every argument, without an array of them.
    const body = node.superClass ? [{ type: "ExpressionStatement", ...at, expression: { type: "CallExpression", ...at, callee: { type: "Super" }, arguments: [], forwards: true } }] : [];
    return { type: "FunctionExpression", ...at, params: [], body: { type: "BlockStatement", ...at, body } };
  }

  function block(body: Node[], owner: Node, scope: Scope): Scope {
    const inner = makeScope(scope.func, scope, owner.start);
    declareBlock(body, inner);
    scopeOf.set(owner, inner);
    visitFunctions(inner);
    return inner;
  }

  function loopBody(scope: Scope, visitBody: () => void) {
    scope.func.loops++;
    visitBody();
    scope.func.loops--;
  }

  function visit(node: Node, scope: Scope): void {
    if (!node || typeof node !== "object") return;
    if (Array.isArray(node)) { for (const item of node) visit(item, scope); return; }
    switch (node.type) {
      case "Identifier": reference(node, node.name, scope); return;
      case "PrivateIdentifier":
        for (let at: Scope | undefined = scope; at; at = at.parent) if (at.privates?.has(node.name)) { node.key = at.privates.get(node.name); return; }
        throw new Error(`#${node.name} is not declared`);
      case "ThisExpression": useSpecial(node, "this", scope); return;
      case "MetaProperty": useSpecial(node, "new.target", scope); return;
      case "Super": return;
      case "FunctionDeclaration": return;
      case "FunctionExpression": case "ArrowFunctionExpression": {
        const func = visitFunction(node, scope, node.type === "ArrowFunctionExpression" ? "arrow" : node.method ?? "function", node.inferred ?? "");
        func.escapes = true;
        return;
      }
      case "ClassDeclaration": bindingOf.set(node.id, lookup(scope, node.id.name)!); visitClass(node, scope); return;
      case "ClassExpression": visitClass(node, scope); return;
      case "VariableDeclaration":
        for (const declarator of node.declarations) {
          if (declarator.init) visitNamed(declarator.init, scope, declarator.id);
          visitPattern(declarator.id, scope);
          // Closures share a `var`, which each turn of a loop writes again.
          if (node.kind === "var" && declarator.init && scope.func.loops) patternNames(declarator.id, id => { lookup(scope, id.name)!.writes++; });
          if (declarator.id.type === "Identifier" && isConstant(declarator.init)) lookup(scope, declarator.id.name)!.constant = declarator.init;
          if (declarator.id.type === "Identifier" && functionTypes.has(declarator.init?.type)) {
            const binding = lookup(scope, declarator.id.name)!, func = funcOf.get(declarator.init)!;
            binding.known = func;
            func.binding ??= binding;
            func.escapes = false;
          }
        }
        return;
      case "AssignmentExpression":
        if (node.left.type === "Identifier" || node.left.type.endsWith("Pattern")) {
          visitTarget(node.left, scope);
          if (node.operator !== "=" && node.left.type === "Identifier") reference(node.left, node.left.name, scope);
        } else visit(node.left, scope);
        if (node.start === node.left.start) visitNamed(node.right, scope, node.left); else visit(node.right, scope);
        return;
      case "UpdateExpression":
        if (node.argument.type === "Identifier") { reference(node.argument, node.argument.name, scope, { write: true }); reference(node.argument, node.argument.name, scope); }
        else visit(node.argument, scope);
        return;
      case "CallExpression": {
        const { callee } = node;
        if (functionTypes.has(callee.type) && !callee.async && !callee.generator && !node.arguments.some((a: Node) => a.type === "SpreadElement")) {
          note(node, "immediate", visitFunction(callee, scope, callee.type === "ArrowFunctionExpression" ? "arrow" : "function", "", false, scope.func.once && scope.func.loops === 0));
        } else if (callee.type === "Identifier") reference(callee, callee.name, scope, { call: !node.optional && !node.arguments.some((a: Node) => a.type === "SpreadElement") });
        else visit(callee, scope);
        if (callee.type === "Super") {
          useSpecial(node, "this", scope);
          useSpecial(callee, "new.target", scope);
          reference(note(node, "classUse", {}), "#static", scope);
          if (lookup(scope, "#fields") && lookup(scope, "#fields")!.scope === lookup(scope, "#static")!.scope) reference(note(node, "fieldsUse", {}), "#fields", scope, { call: true });
        }
        visit(node.arguments, scope);
        return;
      }
      case "MemberExpression":
        if (node.object.type === "Super") {
          useSpecial(note(node, "thisUse", {}), "this", scope);
          let method = scope.func;
          while (method.arrow && method.parent) method = method.parent;
          reference(note(node, "homeUse", {}), method.static ? "#static" : "#home", scope);
        } else visit(node.object, scope);
        if (node.computed || node.property.type === "PrivateIdentifier") visit(node.property, scope);
        return;
      case "ObjectExpression":
        if (node.properties.some((property: Node) => property.method || property.kind !== "init" && property.type === "Property")) {
          scope = makeScope(scope.func, scope, node.start);
          scopeOf.set(node, scope);
          declare(scope, "#home", "const", -1);
        }
        for (const property of node.properties) {
          if (property.type === "SpreadElement") { visit(property.argument, scope); continue; }
          if (property.computed) visit(property.key, scope);
          const name = property.computed ? "" : keyText(property.key);
          if (property.method || property.kind !== "init") {
            const func = visitFunction(property.value, scope, property.kind === "get" ? "getter" : property.kind === "set" ? "setter" : "method", name && accessorName(property) + name);
            func.escapes = true;
          } else {
            if (anonymous(property.value) && name !== "__proto__") property.value.inferred = name;
            visit(property.value, scope);
          }
        }
        return;
      case "Property": visit(node.value, scope); return;
      case "BlockStatement": visit(node.body, block(node.body, node, scope)); return;
      case "ForStatement": {
        const inner = makeScope(scope.func, scope, node.start);
        scopeOf.set(node, inner);
        // Each turn has its own copy of the loop's `let` variables.
        if (node.init?.type === "VariableDeclaration" && node.init.kind !== "var") {
          declareBlock([node.init], inner);
          if (node.init.kind === "let") for (const binding of inner.names.values()) binding.loop = true;
        }
        visit(node.init, inner);
        loopBody(inner, () => { visit(node.test, inner); visit(node.update, inner); visit(node.body, inner); });
        return;
      }
      case "ForInStatement": case "ForOfStatement": {
        // What is looped over sees the loop's names, which have no values yet.
        const head = makeScope(scope.func, scope, node.start);
        if (node.left.type === "VariableDeclaration" && node.left.kind !== "var") patternNames(node.left.declarations[0].id, name => declare(head, name.name, node.left.kind, Infinity));
        note(node, "head", head);
        visit(node.right, head);
        loopBody(scope, () => {
          const inner = makeScope(scope.func, scope, node.start);
          scopeOf.set(node, inner);
          if (node.left.type === "VariableDeclaration") {
            const { id } = node.left.declarations[0];
            if (node.left.kind !== "var") patternNames(id, name => declare(inner, name.name, node.left.kind, node.left.end));
            visitPattern(id, inner);
            if (node.left.kind === "var") patternNames(id, name => { lookup(inner, name.name)!.writes++; });
          } else visitTarget(node.left, inner);
          visit(node.body, inner);
        });
        return;
      }
      case "WhileStatement": case "DoWhileStatement":
        loopBody(scope, () => { visit(node.test, scope); visit(node.body, scope); });
        return;
      case "SwitchStatement": {
        visit(node.discriminant, scope);
        const inner = makeScope(scope.func, scope, node.start);
        inner.switch = true;
        declareBlock(node.cases.flatMap((each: Node) => each.consequent), inner);
        scopeOf.set(node, inner);
        visitFunctions(inner);
        for (const each of node.cases) { visit(each.test, inner); visit(each.consequent, inner); }
        return;
      }
      case "TryStatement":
        visit(node.block, scope);
        if (node.handler) {
          const inner = makeScope(scope.func, scope, node.handler.start);
          scopeOf.set(node.handler, inner);
          if (node.handler.param) {
            patternNames(node.handler.param, id => declare(inner, id.name, "catch", -1));
            visitPattern(node.handler.param, inner);
          }
          visit(node.handler.body, inner);
        }
        visit(node.finalizer, scope);
        return;
      case "LabeledStatement": visit(node.body, scope); return;
      case "BreakStatement": case "ContinueStatement": return;
      case "TemplateLiteral": visit(node.expressions, scope); return;
      case "TaggedTemplateExpression": visit(node.tag, scope); visit(node.quasi.expressions, scope); return;
      default:
        for (const key in node) if (key !== "type" && typeof node[key] === "object") visit(node[key], scope);
    }
  }

  const lookup = (scope: Scope | undefined, name: string): Binding | undefined => {
    for (let at = scope; at; at = at.parent) { const found = at.names.get(name); if (found) return found; }
  };

  const program = makeFunc(ast, undefined, "program", "");
  program.scope = makeScope(program, undefined, 0);
  scopeOf.set(ast, program.scope);
  hoist(ast.body, program.scope, true);
  declareBlock(ast.body, program.scope);
  visitFunctions(program.scope);
  visit(ast.body, program.scope);

  for (const { name, scope, use } of pending) {
    const binding = name === "arguments" && !lookup(scope, name) && outerFunction(use.func) ? special(use.func, "arguments") : lookup(scope, name);
    if (!binding) {
      if (!undeclared.has(name)) undeclared.set(name, []);
      undeclared.get(name)!.push(use);
      continue;
    }
    bindingOf.set(use.node, binding);
    binding.uses.push(use);
    // The first value of a declaration is not a later write.
    if (use.write && !use.declares && binding.kind !== "name") binding.writes++;
  }
  function outerFunction(func: Func): boolean { return func.arrow ? !!func.parent && outerFunction(func.parent) : func.kind !== "program"; }

  const parts = divide(ast.body, places);
  const globals = settle(funcs, bindings, parts);
  return { program, parts, funcs, bindings, undeclared, globals, bindingOf, scopeOf, funcOf };
}

/** The function directly inside `binding`'s that contains `func`. */
function childOf(owner: Func, func: Func): Func {
  let at = func;
  while (at.parent !== owner) at = at.parent!;
  return at;
}

/** Whether a function can be called without a closure, with its arguments passed one by one. */
export const direct = (func: Func) => func.kind !== "program" && !func.async && !func.generator && !func.special.has("arguments") && !func.node.params.some((p: Node) => p.type === "RestElement")
  && (func.kind === "function" || func.kind === "arrow" || func.kind === "fields") && !func.special.has("new.target");

/** Whether an initialiser is a number, a string, a boolean or null, written out. */
function isConstant(node: Node): boolean {
  if (node?.type === "UnaryExpression") return node.operator === "-" && node.argument.type === "Literal" && typeof node.argument.value === "number";
  return node?.type === "Literal" && !node.regex && node.bigint === undefined;
}

/** Decides where each binding lives and what each function captures. Returns how many are globals. */
function settle(funcs: Func[], bindings: Binding[], parts: Part[]): number {
  const inOnePart = (binding: Binding) => (binding.kind === "let" || binding.kind === "const" || binding.kind === "var" && binding.certain) && !binding.checked
    && parts.some(part => binding.uses.every(({ node }) => node.start >= part.start && node.start < part.end));
  // A hoisted function runs no earlier than the first use of its name.
  for (let changed = true; changed;) {
    changed = false;
    for (const func of funcs) {
      if (func.reach === 0 || !func.binding || func.binding.kind !== "function" || func.binding.func !== func.parent) continue;
      for (const use of func.binding.uses) {
        const at = use.func === func.parent ? use.node.start ?? 0 : childOf(func.parent, use.func).reach;
        if (at < func.reach) { func.reach = at; changed = true; }
      }
    }
  }

  let globals = 0;
  for (const binding of bindings) {
    // A name with one value for good can stand for its function.
    if (binding.known && binding.writes > 0) { binding.known.escapes = true; binding.known = undefined; }
    if (binding.known) for (const use of binding.uses) if (!use.call && !use.write) binding.known.escapes = true;
  }
  for (const func of funcs) if (!direct(func)) func.escapes = true;
  const lexical = (binding: Binding) => binding.kind === "let" || binding.kind === "const" || binding.kind === "class" || binding.kind === "param";
  for (const binding of bindings) {
    const outside = binding.uses.filter(use => use.func !== binding.func);
    const early = binding.uses.some(use => !use.declares && (binding.skippable
      || (use.func === binding.func ? (use.node.start ?? Infinity) < binding.ready : childOf(binding.func, use.func).reach < binding.ready)));
    if (lexical(binding) && binding.ready >= 0) binding.checked = early;
    if (early) binding.certain = false;
    if (binding.writes > 0 || !(binding.kind === "var" ? binding.certain : lexical(binding) && !binding.checked)) binding.constant = undefined;
    if (binding.constant) continue;
    const divided = parts.length > 1 && binding.func.kind === "program" && binding.scope === binding.func.scope && binding.kind !== "special" && !inOnePart(binding);
    if (!outside.length && !divided || binding.kind === "name") continue;
    if (binding.func.once && !binding.loop) { binding.storage = "global"; binding.global = globals++; }
    else {
      const early = outside.some(use => childOf(binding.func, use.func).made < binding.ready);
      // A hoisted function is there before any closure is filled in.
      if (binding.writes > 0 || early && binding.kind !== "function") binding.storage = "cell";
    }
  }

  // Calling a known function needs its closure only when it captures something, which can depend on
  // the functions it calls in turn.
  const captured = new Map<Func, Set<Binding>>(funcs.map(func => [func, new Set()]));
  const isIn = (func: Func | undefined, outer: Func): boolean => !!func && (func === outer || isIn(func.parent, outer));
  const usesItself = new Set(funcs.filter(func => func.binding?.uses.some(use => !use.call && isIn(use.func, func))));
  for (let changed = true; changed;) {
    changed = false;
    for (const binding of bindings) {
      if (binding.storage === "global" || binding.constant) continue;
      for (const use of binding.uses) {
        if (use.func === binding.func) continue;
        if (binding.known && use.call && !binding.checked && direct(binding.known) && !captured.get(binding.known)!.size && !usesItself.has(binding.known)) continue;
        for (let at = use.func; at !== binding.func; at = at.parent!) {
          // A function reaches itself through its own closure.
          if (binding.known === at && binding.storage !== "cell") break;
          const set = captured.get(at)!;
          if (!set.has(binding)) { set.add(binding); changed = true; }
        }
      }
    }
  }
  for (const func of funcs) func.captures = [...captured.get(func)!];
  return globals;
}
