// Joins what a program is made of into one script: its bundles, and the globals that Ink writes in JavaScript.
//
// A release whose app, worker and overlay share modules comes from `ink-compiler` as ES modules, with a list
// for each entry of the modules it evaluates in order. Each of those is a segment of the script, which runs
// only in the entries that list it.

import fs from "node:fs";
import path from "node:path";
import { parse } from "./parse.ts";
import { asksForGlobal, keyText, resolve, textOf, type Binding, type Node, type Resolution } from "./scope.ts";

// In the order of `InkEntry` in `ink_program.h`.
const entryNames = ["app", "worker", "overlay"];

// The globals that Ink writes in JavaScript. A module is linked only when something names one or may look for it
// on the global object, which has only those that something may look for.
const globals: Record<string, string[]> = {
  clone: ["structuredClone"],
  encoding: ["TextEncoder", "TextDecoder"],
  events: ["DOMException", "Event", "CustomEvent", "EventTarget", "AbortSignal", "AbortController"],
};

export interface Script {
  text: string;
  /** Where each segment is in the text. What is outside them runs in every entry. */
  places: { start: number; end: number }[];
  /** The segments of each entry, in the order they run. */
  entries: number[][];
  /** A bit for each entry the program has. */
  mask: number;
}

interface Manifest { web?: string; entries: Record<string, { file: string; order: string[] }> }
interface Chunk { text: string; names: Resolution; exports: Map<string, string>; imports: Map<string, { file: string; name: string }>; segment?: string }

/** The input is a bundle for each entry, or the manifest of a release whose entries share chunks. Tests link up to 32 entries. */
export function link(input: string, bundles: (string | undefined)[]): Script {
  const manifest: Manifest | undefined = input.endsWith(".json") ? JSON.parse(fs.readFileSync(input, "utf8")) : undefined;
  const entries = manifest ? entryNames : bundles.map((_, index) => entryNames[index] ?? `entry${index}`);
  const chunks = new Map<string, Chunk>();
  const orders = new Map<string, string[]>();
  if (manifest) {
    const directory = path.dirname(input);
    if (manifest.web) chunks.set(manifest.web, script(fs.readFileSync(path.join(directory, manifest.web), "utf8")));
    for (const [entry, { file, order }] of Object.entries(manifest.entries)) { readModule(directory, file, chunks); orders.set(entry, order); }
  } else {
    const several = bundles.filter(Boolean).length > 1;
    entries.forEach((entry, index) => {
      if (!bundles[index]) return;
      const chunk = script(fs.readFileSync(bundles[index], "utf8"));
      if (several) chunk.segment = entry;
      chunks.set(entry, chunk);
      orders.set(entry, several ? [entry] : []);
    });
  }
  const provided = new Map<string, Chunk>(), sought = soughtGlobals([...chunks.values()]);
  if (sought.has("globalThis")) provided.set("global", script("globalThis.globalThis = globalThis;"));
  for (let again = true; again;) {
    again = false;
    for (const [module, names] of Object.entries(globals)) {
      const users = [...chunks.values(), ...provided.values()].filter(chunk => names.some(name => chunk.names.undeclared.has(name) && !chunk.imports.has(name)));
      const shown = names.filter(name => sought.has(name));
      if (!users.length && (!shown.length || provided.has(module))) continue;
      if (!provided.has(module)) {
        const source = fs.readFileSync(path.join(import.meta.dirname, "modules", `${module}.js`), "utf8");
        provided.set(module, { ...script(source + shown.map(name => `globalThis.${name} = ${name};\n`).join("")), exports: new Map(names.map(name => [name, name])) });
      }
      for (const chunk of users) for (const name of names) if (chunk.names.undeclared.has(name)) chunk.imports.set(name, { file: module, name });
      again = true;
    }
  }
  return join(new Map([...provided, ...chunks]), orders, entries);
}

const single = (node: Node, type: string) => node?.type === type ? node : undefined;

/** The names that a program may look for on the global object. Where that object goes out of sight, they are any that the program has as text or as the name of a property. */
function soughtGlobals(chunks: Chunk[]): Set<string> {
  const sought = new Set<string>(), named = new Set<string>();
  let outOfSight = false;
  for (const { names, exports } of chunks) {
    const parents = new Map<Node, Node>(), objects = new Set<Node>();
    const walk = (node: Node) => {
      if (node.type === "ThisExpression" ? names.bindingOf.get(node)?.func === names.program : asksForGlobal(node)) objects.add(node);
      const key = node.type === "MemberExpression" ? node.property : node.type === "Property" ? node.key : undefined;
      if (key?.type === "Identifier" && !node.computed) named.add(key.name);
      const text = textOf(node);
      if (text !== undefined) named.add(text);
      for (const field in node) for (const child of Array.isArray(node[field]) ? node[field] : [node[field]]) if (child?.type) { parents.set(child, node); walk(child); }
    };
    walk(names.program.node);
    const exported = new Set(exports.values());
    for (const { node, write } of names.undeclared.get("globalThis") ?? []) if (!write) objects.add(node);
    // What gives the global object is followed as it is.
    for (const node of objects) {
      const parent = parents.get(node)!;
      const seek = (name: string | undefined) => { if (name === undefined) outOfSight = true; else sought.add(name); };
      switch (parent.type) {
        case "ExpressionStatement": case "UnaryExpression": case "IfStatement": break;
        case "ParenthesizedExpression": case "ChainExpression": case "LogicalExpression": objects.add(parent); break;
        case "ConditionalExpression": if (parent.test !== node) objects.add(parent); break;
        case "SequenceExpression": if (parent.expressions.at(-1) === node) objects.add(parent); break;
        case "MemberExpression": {
          if (parent.object !== node) { outOfSight = true; break; }
          const name = parent.computed ? textOf(parent.property) : parent.property.name, around = parents.get(parent)!;
          if (around.type === "AssignmentExpression" && around.left === parent && around.operator === "=") break;
          seek(name);
          if (name === "globalThis") objects.add(parent);
          break;
        }
        case "BinaryExpression": if (parent.operator === "in") seek(textOf(parent.left)); else if (!/^[!=]==?$/.test(parent.operator)) outOfSight = true; break;
        case "VariableDeclarator":
          if (parent.id.type === "ObjectPattern") for (const property of parent.id.properties) seek(property.type === "RestElement" ? undefined : property.computed ? textOf(property.key) : keyText(property.key));
          else {
            const binding = names.bindingOf.get(parent.id);
            if (!binding || binding.writes || exported.has(binding.name) && binding.scope === names.program.scope) outOfSight = true;
            else for (const use of binding.uses) if (!use.declares) objects.add(use.node);
          }
          break;
        default: outOfSight = true;
      }
    }
  }
  if (outOfSight) for (const name of named) sought.add(name);
  return sought;
}

/** A classic script. A bundle is one call of a function around everything, which is left out. */
function script(source: string): Chunk {
  let text = source.replace(/^#!.*/, ""), tree = parse(text, "script");
  const [statement, ...others] = tree.body.filter((node: Node) => node.type !== "EmptyStatement" && node.directive === undefined);
  const call = single(single(statement, "ExpressionStatement")?.expression, "CallExpression"), around = single(call?.callee, "ArrowFunctionExpression");
  if (!others.length && around && !around.async && !around.params.length && !call.arguments.length && around.body.type === "BlockStatement" && !around.body.body.some(returns)) {
    text = text.slice(around.body.start + 1, around.body.end - 1);
    tree = parse(text, "script");
  }
  return { text, names: resolve(tree), exports: new Map(), imports: new Map() };
}

function returns(node: Node): boolean {
  if (!node || typeof node !== "object" || node.type?.startsWith?.("Function") || node.type === "ArrowFunctionExpression" || node.type?.startsWith?.("Class")) return false;
  return node.type === "ReturnStatement" || Object.values(node).some(each => Array.isArray(each) ? each.some(returns) : returns(each));
}

/** An ES module as Bun writes them, with one list of exports, and the modules it imports from. */
function readModule(directory: string, file: string, chunks: Map<string, Chunk>) {
  if (chunks.has(file)) return;
  let text = fs.readFileSync(path.join(directory, file), "utf8");
  const tree = parse(text, "module"), exports: Chunk["exports"] = new Map(), imports: Chunk["imports"] = new Map();
  tree.body = tree.body.filter((statement: Node) => {
    if (statement.type === "ImportDeclaration") {
      const from = path.join(path.dirname(file), statement.source.value);
      readModule(directory, from, chunks);
      for (const { local, imported } of statement.specifiers) {
        if (!imported) throw new Error(`${file} has an import that is not a list`);
        imports.set(local.name, { file: from, name: imported.name });
      }
    } else if (statement.type === "ExportNamedDeclaration" && !statement.declaration && !statement.source) {
      for (const { local, exported } of statement.specifiers) exports.set(exported.name, local.name);
    } else if (statement.type.startsWith("Export")) throw new Error(`${file} has an export that is not a list`);
    else return true;
    text = text.slice(0, statement.start) + " ".repeat(statement.end - statement.start) + text.slice(statement.end);
    return false;
  });
  chunks.set(file, { text, names: resolve(tree), exports, imports });
}

function join(chunks: Map<string, Chunk>, orders: Map<string, string[]>, entries: string[]): Script {
  // A name stays as it is unless another chunk uses the same one.
  const users = new Map<string, number>(), all = [...chunks.values()];
  for (const { names } of all) for (const name of new Set([...names.program.scope.names.keys(), ...names.undeclared.keys()])) users.set(name, (users.get(name) ?? 0) + 1);
  const taken = new Set(all.length > 1 ? all.flatMap(({ text }) => text.match(/[\w$]+/g) ?? []) : []);
  const unique = new Map<string, Map<string, string>>();
  for (const [file, { names, exports }] of chunks) {
    const exported = new Set(exports.values()), own = new Map<string, string>();
    for (const name of names.program.scope.names.keys()) {
      let free = name;
      if (exported.has(name) || users.get(name)! > 1) for (let n = 1; taken.has(free); n++) free = `${name}$${n}`;
      taken.add(free);
      own.set(name, free);
    }
    unique.set(file, own);
  }
  const nameOf = (file: string, name: string): string => {
    const { exports, imports } = chunks.get(file)!, local = exports.get(name);
    if (local === undefined) throw new Error(`${file} does not export ${name}`);
    const from = imports.get(local);
    return from ? nameOf(from.file, from.name) : unique.get(file)!.get(local)!;
  };

  const listed = [...new Set(["app", "overlay", "worker"].flatMap(entry => orders.get(entry) ?? []))];
  const shared: string[] = [], pieces: { segment: string; text: string }[] = [];
  for (const [file, chunk] of chunks) {
    const { program, undeclared, bindingOf, scopeOf } = chunk.names;
    const own = unique.get(file)!, edits = new Map<number, { end: number; name: string }>(), shorthand = new Set<number>();
    const edit = (node: Node, name: string) => { if (node.type === "Identifier" && node.name !== name) edits.set(node.start, { end: node.end, name }); };
    const rename = (binding: Binding, name: string) => { for (const { node } of binding.uses) edit(node, name); };
    for (const [name, free] of own) rename(program.scope.names.get(name)!, free);
    for (const [local, from] of chunk.imports) for (const { node } of undeclared.get(local) ?? []) edit(node, nameOf(from.file, from.name));
    const walk = (node: Node) => {
      if (!node || typeof node !== "object") return;
      if (Array.isArray(node)) { node.forEach(walk); return; }
      if (node.type === "Property" && node.shorthand) shorthand.add((node.value.type === "AssignmentPattern" ? node.value.left : node.value).start);
      if ((node.type === "ClassDeclaration" || node.type === "FunctionDeclaration") && bindingOf.get(node.id)?.scope === program.scope) {
        const name = own.get(node.id.name)!;
        // A class has its name inside it too.
        if (node.type === "ClassDeclaration") rename(scopeOf.get(node)!.names.get(node.id.name)!, name);
        edit(node.id, name);
      }
      for (const key in node) if (key !== "type" && typeof node[key] === "object") walk(node[key]);
    };
    if ([...own].some(([name, free]) => name !== free) || edits.size) walk(program.node.body);
    const ordered = [...edits].sort(([a], [b]) => a - b);
    const rewrite = (start: number, end: number) => {
      let text = "", at = start;
      for (const [from, { end: to, name }] of ordered) if (from >= start && from < end) {
        text += chunk.text.slice(at, from) + (shorthand.has(from) ? `${chunk.text.slice(from, to)}: ` : "") + name;
        at = to;
      }
      return text + chunk.text.slice(at, end);
    };
    if (chunk.segment) { pieces.push({ segment: chunk.segment, text: rewrite(0, chunk.text.length) }); continue; }
    // Bun heads each module's code with its path.
    const heads = listed.length ? [...chunk.text.matchAll(/^\/\/ (.+)$/gm)].filter(match => listed.includes(match[1])) : [];
    shared.push(rewrite(0, heads[0]?.index ?? chunk.text.length));
    heads.forEach((head, index) => pieces.push({ segment: head[1], text: rewrite(head.index, heads[index + 1]?.index ?? chunk.text.length) }));
  }

  // The app has most of the segments, and in its order what comes earlier in the text needs no check.
  pieces.sort((a, b) => listed.indexOf(a.segment) - listed.indexOf(b.segment));
  let text = `"use strict";${shared.join("\n;\n")}\n;\n`;
  const places = pieces.map(piece => { const start = text.length; text += `${piece.text}\n;\n`; return { start, end: text.length }; });
  return {
    text, places,
    entries: entries.map(entry => (orders.get(entry) ?? []).flatMap(segment => pieces.flatMap((piece, index) => piece.segment === segment ? [index] : []))),
    mask: entries.reduce((mask, entry, index) => orders.has(entry) ? mask | 1 << index : mask, 0) >>> 0,
  };
}
