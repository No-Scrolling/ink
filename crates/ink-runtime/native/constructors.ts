// Whether a program only recognises the constructors that it finds through `constructor`, as in
// `value.constructor === Object` or `value.constructor.name`. It never calls one then, so those that nothing
// else in the program asks for need no code.
//
// This follows a constructor through variables, but not into calls, properties or results. Anything that is not
// listed here counts as a use that needs the constructor itself.

import { keyText, textOf, type Binding, type Node, type Resolution } from "./scope.ts";
import { spelled } from "./spelled.ts";

/** Whether reading this property gives nothing that needs the constructor itself. */
type Harmless = (name: string, member: Node) => boolean;

export function onlyRecognises(names: Resolution, texts: Iterable<string>): boolean {
  const { bindingOf } = names, parents = new Map<Node, Node>(), mentions: Node[] = [];
  const walk = (node: Node, parent?: Node) => {
    if (parent) parents.set(node, parent);
    if (node.type === "MemberExpression" && !node.computed && node.property.name === "constructor") mentions.push(node);
    else if (node.type === "Property" && !node.computed && parent.type === "ObjectPattern" && keyText(node.key) === "constructor") mentions.push(node);
    else if (/(^|\.)constructor%?$/.test(textOf(node) ?? "")) mentions.push(node);
    for (const key in node) for (const child of Array.isArray(node[key]) ? node[key] : [node[key]]) if (child?.type) walk(child, node);
  };
  walk(names.program.node);

  const isWritten = (node: Node, parent: Node) => parent.type === "AssignmentExpression" && parent.operator === "=" && parent.left === node;
  /** Whether every place where a value goes from here only looks at what it is. */
  const isHarmless = (node: Node, reads: Harmless, followed = new Set<Binding>()): boolean => {
    const parent = parents.get(node)!, onward = () => isHarmless(parent, reads, followed);
    const into = (target: Node) => {
      const binding = bindingOf.get(target);
      if (!binding || !["var", "let", "const"].includes(binding.kind)) return false;
      if (followed.has(binding)) return true;
      followed.add(binding);
      return binding.uses.every(({ node, declares }) => declares || isWritten(node, parents.get(node)!) || isHarmless(node, reads, followed));
    };
    switch (parent.type) {
      case "ExpressionStatement": return true;
      case "UnaryExpression": return ["typeof", "!", "void"].includes(parent.operator);
      case "BinaryExpression": return ["===", "!==", "==", "!="].includes(parent.operator) || parent.operator === "in" && parent.right === node && reads === ofDescriptor;
      case "IfStatement": case "WhileStatement": case "DoWhileStatement": case "ForStatement": return true;
      case "SwitchStatement": case "SwitchCase": return true;
      case "ChainExpression": return onward();
      // Only what is false goes on from the left of `&&`, which no constructor is.
      case "LogicalExpression": return parent.operator === "&&" && parent.left === node || onward();
      case "ConditionalExpression": return parent.test === node || onward();
      case "SequenceExpression": return parent.expressions.at(-1) !== node || onward();
      case "VariableDeclarator": return into(parent.id);
      case "AssignmentExpression": return parent.operator === "=" && parent.right === node && into(parent.left) && onward();
      case "MemberExpression": {
        if (parent.object !== node || parent.computed) return false;
        const user = parents.get(parent)!;
        return !(user.type === "AssignmentExpression" && user.left === parent || user.type === "UpdateExpression" || user.type === "UnaryExpression" && user.operator === "delete") && reads(parent.property.name, parent);
      }
      default: return false;
    }
  };
  const ofConstructor: Harmless = name => name === "name" || name === "prototype";
  const ofDescriptor: Harmless = (name, member) => name !== "value" || isHarmless(member, ofConstructor);

  const isGlobal = (node: Node, name: string) => node.type === "Identifier" && node.name === name && !bindingOf.has(node);
  const isFine = (node: Node): boolean => {
    const parent = parents.get(node)!;
    if (node.type === "MemberExpression") return isWritten(node, parent) || isHarmless(node, ofConstructor);
    if (node.type === "Property" || textOf(node) !== "constructor") return false;
    if (parent.type === "BinaryExpression") return parent.operator === "in" && parent.left === node;
    if (parent.type === "Property") return parent.key === node && parents.get(parent)!.type === "ObjectExpression";
    if (parent.type !== "CallExpression" || parent.arguments[1] !== node || parent.callee.type !== "MemberExpression" || parent.callee.computed || !isGlobal(parent.callee.object, "Object")) return false;
    const { name } = parent.callee.property;
    return name === "hasOwn" || name === "getOwnPropertyDescriptor" && isHarmless(parent, ofDescriptor);
  };
  if (!mentions.every(isFine)) return false;
  const others = new Set(texts);
  others.delete("constructor");
  return !spelled(names.program.node, others, ["constructor"]).length;
}
