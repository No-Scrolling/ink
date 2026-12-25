// Which of the language's own members a program can name with text that it puts together as it runs, such as
// `date["set" + (utc ? "UTC" : "") + "Month"]`. Members that nothing names are left out of a program, and
// these are written nowhere in it.
//
// A name counts if it fits something that the program joins, where a part that is not written there can be
// other texts of the program, a number, or something else that it joins. Joined parts without two letters
// written together would fit almost any name, so they do not count.

import type { Node } from "./scope.ts";

/** Text in the order that it is joined, with `undefined` for a part that is not written there. */
type Joined = (string | undefined)[];

export function spelled(ast: Node, texts: ReadonlySet<string>, candidates: Iterable<string>): string[] {
  const all = new Map<string, Joined>(), listed = new Set<string>();
  const add = (parts: Joined) => {
    const joined: Joined = [];
    for (const part of parts) {
      if (part !== undefined && joined.length && joined.at(-1) !== undefined) joined.push(joined.pop() + part);
      else if (part !== "" && (part !== undefined || !joined.length || joined.at(-1) !== undefined)) joined.push(part);
    }
    if (joined.length === 1 && joined[0]) listed.add(joined[0]);
    else if (joined.some(part => part && /^\w*[A-Za-z]{2}\w*$/.test(part)) && joined.every(part => part === undefined || /^\w+$/.test(part))) all.set(JSON.stringify(joined), joined);
  };
  const partsOf = (node: Node): Joined => {
    if (node.type === "Literal" && typeof node.value === "string") return [node.value];
    if (node.type === "BinaryExpression" && node.operator === "+") return [...partsOf(node.left), ...partsOf(node.right)];
    if (node.type === "TemplateLiteral") return node.quasis.flatMap((quasi: Node, index: number) => index < node.expressions.length ? [quasi.value.cooked, ...partsOf(node.expressions[index])] : [quasi.value.cooked]);
    if (node.type === "CallExpression" && node.callee.type === "MemberExpression" && !node.callee.computed) {
      const { object, property } = node.callee;
      if (property.name === "concat") return [...partsOf(object), ...node.arguments.flatMap(partsOf)];
      if (property.name === "join" && object.type === "ArrayExpression" && node.arguments[0]?.value === "") return object.elements.flatMap((each: Node) => each ? partsOf(each) : []);
    }
    return [undefined];
  };
  const walk = (node: Node, isPart = false) => {
    if (!node || typeof node !== "object") return;
    if (Array.isArray(node)) { for (const each of node) walk(each); return; }
    const parts = isPart ? [] : partsOf(node);
    if (parts.length > 1) add(parts);
    if (node.type === "CallExpression" && node.callee.property?.name === "split" && typeof node.callee.object.value === "string") for (const word of node.callee.object.value.split(/\W+/)) listed.add(word);
    const inner = node.type === "BinaryExpression" && node.operator === "+";
    for (const key in node) if (key !== "type") walk(node[key], inner);
  };
  walk(ast);
  // A list with these is of the words of a language.
  for (const word of ["catch", "delete", "finally", "for", "return", "throw", "try"]) listed.delete(word);

  const found = new Map<string, boolean>();
  const isText = (text: string) => texts.has(text) || /^\d+$/.test(text) || /^[A-Z]/.test(text) && texts.has(text[0].toLowerCase() + text.slice(1));
  const isMade = (text: string): boolean => {
    let made = found.get(text);
    if (made === undefined) {
      found.set(text, false);
      found.set(text, made = [...all.values()].some(parts => parts.every(part => part === undefined || text.includes(part)) && fits(parts, text)));
    }
    return made;
  };
  /** Whether a part that is not known can be this. */
  const canBe = (text: string): boolean => {
    if (!text || isText(text) || isMade(text)) return true;
    for (let at = 2; at < text.length; at++) if (isText(text.slice(0, at)) && canBe(text.slice(at))) return true;
    return false;
  };
  const fits = ([part, ...rest]: Joined, text: string): boolean => {
    if (!rest.length) return part === undefined ? canBe(text) : part === text;
    if (part !== undefined) return text.startsWith(part) && fits(rest, text.slice(part.length));
    for (let at = text.indexOf(rest[0]!); at >= 0; at = text.indexOf(rest[0]!, at + 1)) if (fits(rest, text.slice(at)) && canBe(text.slice(0, at))) return true;
    return false;
  };
  return [...new Set(candidates)].filter(name => !texts.has(name) && (listed.has(name) || isMade(name)));
}
