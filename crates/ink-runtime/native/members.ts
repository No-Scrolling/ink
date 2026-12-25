// Which names a program reads properties by. A member of one of Ink's own classes is reached by its
// standard name, so one that nothing reads can be left out (see `specialise.ts`).
//
// A name is read by `x.name`, by a destructuring pattern and by a string that spells it. A key of an
// object literal is how a library lists the methods it will call by name, so it counts too, except
// where the object is written as an argument (`fetch(url, { body })`) or in one of Ink's own modules,
// which keep no such lists.

import fs from "node:fs";
import path from "node:path";
import { parse } from "./parse.ts";
import { keyText, type Node } from "./scope.ts";

/** Whether an object literal is, or is part of, an argument of a call which cannot be `Object.keys` and its like. */
function isArgument(node: Node, parents: Map<Node, Node>): boolean {
  let parent = parents.get(node);
  while (parent?.type === "Property" && parent.value === node) { node = parents.get(parent)!; parent = parents.get(node); }
  if (parent?.type !== "CallExpression" && parent?.type !== "NewExpression") return false;
  const { callee } = parent;
  return callee !== node && !(callee.type === "MemberExpression" && callee.object.name === "Object");
}

/** Tells `read` each name that one node of a tree reads. */
export function reads(node: Node, parents: Map<Node, Node>, own: boolean, read: (name: string) => void) {
  switch (node.type) {
    case "MemberExpression":
      if (node.computed) return;
      read(node.property.type === "PrivateIdentifier" ? `#${node.property.name}` : keyText(node.property));
      // `"get put".split(" ")`
      if (keyText(node.property) === "split" && typeof node.object.value === "string") node.object.value.split(/[^\w$]+/).forEach(read);
      return;
    case "BinaryExpression": if (node.operator === "in" && node.left.type === "PrivateIdentifier") read(`#${node.left.name}`); return;
    case "Literal": {
      const parent = parents.get(node);
      if (typeof node.value === "string" && !(parent?.key === node && !parent.computed)) read(node.value);
      return;
    }
    case "TemplateLiteral": if (!node.expressions.length) read(node.quasis[0].value.cooked); return;
    case "ObjectPattern": for (const each of node.properties) if (each.type === "Property" && !each.computed) read(keyText(each.key)); return;
    case "ObjectExpression":
      if (!own && !isArgument(node, parents)) for (const each of node.properties) if (each.type === "Property" && !each.computed) read(keyText(each.key));
  }
}

/** The names that a script reads, where all of it is kept. */
export function namesRead(text: string, own = false): Set<string> {
  const names = new Set<string>(), parents = new Map<Node, Node>();
  const walk = (node: Node) => {
    reads(node, parents, own, name => names.add(name));
    for (const key in node) for (const child of [node[key]].flat()) if (key !== "type" && typeof child?.type === "string") { parents.set(child, node); walk(child); }
  };
  walk(parse(text, "module"));
  return names;
}

/** The members that the engine has on its own objects, such as `Array.prototype.at` and `Array.prototype.@iterator`. */
export function memberNames(): Set<string> {
  const names = new Set<string>(), directory = path.join(import.meta.dirname, "runtime");
  for (const file of fs.readdirSync(directory)) {
    for (const [, name, symbol] of fs.readFileSync(path.join(directory, file), "utf8").matchAll(/^\/\/[:=] (?:get |set |new )?([\w.]+)(?:\[Symbol\.(\w+)\])?(?=[( ])/gm)) names.add(symbol ? `${name}.@${symbol}` : name);
  }
  return names;
}

/** The names that the engine and the globals it provides read, which no bundle shows. */
export function runtimeNames(): Set<string> {
  const names = new Set<string>(), directory = import.meta.dirname;
  for (const file of fs.readdirSync(path.join(directory, "runtime"))) {
    for (const [, name] of fs.readFileSync(path.join(directory, "runtime", file), "utf8").matchAll(/\b(?:A_|TEXT\()(\w+)/g)) names.add(name);
  }
  for (const file of fs.readdirSync(path.join(directory, "modules"))) {
    for (const name of namesRead(fs.readFileSync(path.join(directory, "modules", file), "utf8"), true)) names.add(name);
  }
  return names;
}
