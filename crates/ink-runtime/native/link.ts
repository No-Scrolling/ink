// Joins what a program is made of into one script: its bundles, and the globals that Ink writes in JavaScript.
//
// A release whose app, worker and overlay share modules comes from `ink-compiler` as one script, with a list
// for each entry of the modules it evaluates in order. Each of those is a segment of the script, which runs
// only in the entries that list it. `joinModules` makes that script of the ES modules that Bun writes.

import fs from "node:fs";
import path from "node:path";
import { parse } from "./parse.ts";
import { asksForGlobal, keyText, resolve, textOf, type Binding, type Node, type Resolution } from "./scope.ts";
import { spelled } from "./spelled.ts";

// In the order of `InkEntry` in `ink_program.h`.
const entryNames = ["app", "worker", "overlay"];

// The globals that Ink writes in JavaScript. A module is linked only when something names one or may look for it
// on the global object, which has only those that something may look for.
const globals: Record<string, string[]> = {
  clone: ["structuredClone"],
  encoding: ["TextEncoder", "TextDecoder"],
  events: ["DOMException", "Event", "CustomEvent", "EventTarget", "AbortSignal", "AbortController"],
};

/** The names of the globals which are not in the runtime's C. */
export const writtenGlobals = [...Object.values(globals).flat(), "Intl", "globalThis"];

// The members of `Intl`, and the module that has each. Only those that something may look for are linked.
const intlMembers: Record<string, string> = {
  getCanonicalLocales: "locale",
  Collator: "collator",
  DateTimeFormat: "date-time-format",
  NumberFormat: "number-format",
  PluralRules: "plural-rules",
  RelativeTimeFormat: "relative-time-format",
};
// The modules behind the methods that follow a locale, which the runtime calls.
const localeMethods: Record<string, string[]> = { toLocaleString: ["dates", "numbers"], toLocaleDateString: ["dates"], toLocaleTimeString: ["dates"] };

/** The text from `at` on is that of a file, if it has one, from `from` on. */
export interface Origin { at: number; file?: string; from: number }

export interface Script {
  text: string;
  /** Where each segment is in the text. What is outside them runs in every entry. */
  places: { start: number; end: number }[];
  /** The segments of each entry, in the order they run. */
  entries: number[][];
  /** A bit for each entry the program has. */
  mask: number;
  origins: Origin[];
}

/** A release whose entries share a script, and the modules that each entry evaluates in it. */
interface Manifest { web?: string; program: string; entries: Record<string, string[]> }
interface Chunk { text: string; names: Resolution; exports: Map<string, string>; imports: Map<string, { file: string; name: string }>; segment?: string; /** The file it is from, and where in it the text starts. */ file?: string; base?: number }
interface Piece { text: string; origins: Script["origins"] }

/** What a build says of a bundle: the files it was made from, which of them and which line each part of its text comes from, and what the app calls what has another name at a place. */
export interface Sources { files: string[]; parts: [at: number, file: number, line: number][]; names: [at: number, name: string][] }

export function sourcesOf(bundle?: string): Sources | undefined {
  const file = `${bundle}.sources.json`;
  return bundle && fs.existsSync(file) ? JSON.parse(fs.readFileSync(file, "utf8")) : undefined;
}

/** The input is a bundle for each entry, or the manifest of a release whose entries share chunks. Tests link up to 32 entries. */
export function link(input: string, bundles: (string | undefined)[]): Script {
  const { chunks, provided, orders, entries } = gather(input, bundles);
  return join(new Map([...provided, ...chunks]), orders, entries);
}

/** Joins the ES modules of a release into one script, and says where its text comes from. The path of each module still heads its code. */
export function joinModules(directory: string, entries: Record<string, { file: string; order: string[] }>): Pick<Script, "text" | "origins"> {
  const chunks = new Map<string, Chunk>();
  for (const { file } of Object.values(entries)) readModule(directory, file, chunks);
  return join(chunks, new Map(Object.entries(entries).map(([entry, { order }]) => [entry, order])), entryNames);
}

/** The capabilities of a release that the way it formats for a locale needs. Sorting needs none. */
export function intlCapabilities(input: string, bundles: (string | undefined)[]): string[] {
  const { provided } = gather(input, bundles);
  return [
    ...provided.has("formats") ? ["intl"] : [],
    ...provided.has("dates") ? ["intl-dates"] : [],
    ...["numbers", "plural-rules", "relative-time-format"].some(module => provided.has(module)) ? ["intl-numbers"] : [],
  ];
}

/** The program's own chunks, and those that Ink provides for them. */
function gather(input: string, bundles: (string | undefined)[]) {
  const manifest: Manifest | undefined = input.endsWith(".json") ? JSON.parse(fs.readFileSync(input, "utf8")) : undefined;
  const entries = manifest ? entryNames : bundles.map((_, index) => entryNames[index] ?? `entry${index}`);
  const chunks = new Map<string, Chunk>();
  const orders = new Map<string, string[]>();
  if (manifest) {
    const directory = path.dirname(input);
    for (const file of [manifest.web, manifest.program]) if (file) chunks.set(file, { ...script(fs.readFileSync(path.join(directory, file), "utf8")), file: path.join(directory, file) });
    for (const [entry, order] of Object.entries(manifest.entries)) orders.set(entry, order);
  } else {
    const several = bundles.filter(Boolean).length > 1;
    entries.forEach((entry, index) => {
      if (!bundles[index]) return;
      const chunk = script(fs.readFileSync(bundles[index], "utf8"));
      chunk.file = bundles[index];
      if (several) chunk.segment = entry;
      chunks.set(entry, chunk);
      orders.set(entry, several ? [entry] : []);
    });
  }
  const provided = new Map<string, Chunk>(), { sought, members, named } = soughtNames([...chunks.values()]);
  if (sought.has("globalThis")) provided.set("global", script("globalThis.globalThis = globalThis;"));
  for (let again = true; again;) {
    again = false;
    for (const [module, names] of Object.entries(globals)) {
      const users = [...chunks.values(), ...provided.values()].filter(chunk => names.some(name => chunk.names.undeclared.has(name) && !chunk.imports.has(name)));
      const shown = names.filter(name => sought.has(name));
      if (!users.length && (!shown.length || provided.has(module))) continue;
      if (!provided.has(module)) {
        provided.set(module, { ...script(readSource(module) + shown.map(name => `globalThis.${name} = ${name};\n`).join("")), file: sourceFile(module), exports: new Map(names.map(name => [name, name])) });
      }
      for (const chunk of users) for (const name of names) if (chunk.names.undeclared.has(name)) chunk.imports.set(name, { file: module, name });
      again = true;
    }
  }
  provideIntl([...chunks.values()], provided, intlModules([...chunks.values()], named), members, sought.has("Intl"));
  return { chunks, provided, orders, entries };
}

const sourceFile = (module: string) => path.join(import.meta.dirname, "modules", `${module}.js`);
const readSource = (module: string) => fs.readFileSync(sourceFile(module), "utf8");

/** Links `modules`, and `Intl` if something names it or `isShown`, with the modules that those need before them. */
function provideIntl(chunks: Chunk[], provided: Map<string, Chunk>, modules: string[], members: Set<string>, isShown: boolean) {
  const users = chunks.filter(chunk => chunk.names.undeclared.has("Intl") && !chunk.imports.has("Intl"));
  if (!modules.length && !users.length && !isShown) return;
  const sources = new Map(["locale", "formats", "intl", "collation", "dates", "digits", "numbers", ...Object.values(intlMembers)].map(module => [module, { ...script(readSource(module)), file: sourceFile(module) } as Chunk]));
  const homes = new Map([...sources].flatMap(([module, { names }]) => [...names.program.scope.names.keys()].map(name => [name, module] as const)));
  const provide = (module: string, chunk = sources.get(module)!) => {
    if (provided.has(module)) return;
    chunk.exports = new Map([...chunk.names.program.scope.names.keys()].map(name => [name, name]));
    for (const name of chunk.names.undeclared.keys()) {
      const home = homes.get(name);
      if (!home) continue;
      provide(home);
      chunk.imports.set(name, { file: home, name });
    }
    provided.set(module, chunk);
  };
  for (const module of modules) provide(module);
  if (!users.length && !isShown) return;
  provide("Intl", script(`var Intl = intlObject({ ${[...members].join(", ")} });\n${isShown ? "globalThis.Intl = Intl;\n" : ""}`));
  for (const chunk of users) chunk.imports.set("Intl", { file: "Intl", name: "Intl" });
}

/** The modules that the program's methods need. Something may name a method with text that it joins as it runs. */
function intlModules(chunks: Chunk[], named: Set<string>): string[] {
  const methods = new Set([...Object.keys(localeMethods).filter(name => named.has(name)), ...spelledIn(chunks, named, Object.keys(localeMethods))]);
  const hasDates = named.has("Date") || chunks.some(chunk => chunk.names.undeclared.has("Date"));
  const modules = [...new Set([...methods].flatMap(name => localeMethods[name]))].filter(module => module !== "dates" || hasDates);
  return chunks.some(chunk => givesLocale(chunk.names.program.node)) || spelledIn(chunks, named, ["localeCompare"]).length ? [...modules, "collation"] : modules;
}

const spelledIn = (chunks: Chunk[], named: Set<string>, names: string[]) => chunks.flatMap(chunk => spelled(chunk.names.program.node, named, names));

const single = (node: Node, type: string) => node?.type === type ? node : undefined;

/** Whether a call of `localeCompare` can have more than the text to compare with, which takes `modules/collation.js`. */
function givesLocale(node: Node, parent?: Node): boolean {
  if (!node || typeof node !== "object") return false;
  if (Array.isArray(node)) return node.some(each => givesLocale(each, parent));
  const name = node.type === "MemberExpression" ? node.computed ? textOf(node.property) : node.property.name
    : node.type === "Property" && parent?.type === "ObjectPattern" ? keyText(node.key) : undefined;
  if (name === "localeCompare") {
    const plain = parent?.type === "CallExpression" && parent.callee === node && parent.arguments.length < 2 && parent.arguments[0]?.type !== "SpreadElement";
    return !plain || givesLocale(node.object, node);
  }
  if (/^(?:%?String\.prototype\.)?localeCompare%?$/.test(textOf(node) ?? "")) return true;
  return Object.keys(node).some(key => key !== "type" && typeof node[key] === "object" && givesLocale(node[key], node));
}

/**
 * The names that a program may look for on the global object, and the members it may look for on `Intl`. Where one of
 * those goes out of sight, they are any that the program has as text or as the name of a property, which `named` lists.
 */
function soughtNames(chunks: Chunk[]) {
  const sought = new Set<string>(), members = new Set<string>(), named = new Set<string>();
  let outOfSight = false, intlOutOfSight = false;
  for (const { names, exports } of chunks) {
    const parents = new Map<Node, Node>(), objects = new Set<Node>(), intl = new Set<Node>();
    const walk = (node: Node) => {
      if (node.type === "ThisExpression" ? names.bindingOf.get(node)?.func === names.program : asksForGlobal(node)) objects.add(node);
      const key = node.type === "MemberExpression" ? node.property : node.type === "Property" ? node.key : undefined;
      if (key?.type === "Identifier" && !node.computed) named.add(key.name);
      const text = textOf(node);
      // The text of a tagged template is `null` where its escapes are wrong.
      if (typeof text === "string") named.add(text).add(text.replace(/^%?[A-Z]\w*(?:\.prototype)?\.(\w+)%?$/, "$1"));
      for (const field in node) for (const child of Array.isArray(node[field]) ? node[field] : [node[field]]) if (child?.type) { parents.set(child, node); walk(child); }
    };
    walk(names.program.node);
    const exported = new Set(exports.values());
    for (const { node, write } of names.undeclared.get("globalThis") ?? []) if (!write) objects.add(node);
    for (const { node, write } of names.undeclared.get("Intl") ?? []) if (!write) intl.add(node);
    // What gives one of these objects is followed as it is.
    const follow = (objects: Set<Node>, sought: Set<string>, lose: () => void) => { for (const node of objects) {
      const parent = parents.get(node)!;
      const seek = (name: string | undefined) => { if (name === undefined) lose(); else sought.add(name); };
      switch (parent.type) {
        case "ExpressionStatement": case "UnaryExpression": case "IfStatement": break;
        case "ChainExpression": case "LogicalExpression": objects.add(parent); break;
        case "ConditionalExpression": if (parent.test !== node) objects.add(parent); break;
        case "SequenceExpression": if (parent.expressions.at(-1) === node) objects.add(parent); break;
        case "MemberExpression": {
          if (parent.object !== node) { lose(); break; }
          const name = parent.computed ? textOf(parent.property) : parent.property.name, around = parents.get(parent)!;
          if (around.type === "AssignmentExpression" && around.left === parent && around.operator === "=") break;
          seek(name);
          if (objects === intl) break;
          if (name === "globalThis") objects.add(parent);
          if (name === "Intl") intl.add(parent);
          break;
        }
        case "BinaryExpression": if (parent.operator === "in") seek(textOf(parent.left)); else if (!/^[!=]==?$/.test(parent.operator)) lose(); break;
        case "VariableDeclarator":
          if (parent.id.type === "ObjectPattern") for (const property of parent.id.properties) {
            const name = property.type === "RestElement" ? undefined : property.computed ? textOf(property.key) : keyText(property.key);
            seek(name);
            if (name === "Intl" && objects !== intl) intlOutOfSight = true;
          }
          else {
            const binding = names.bindingOf.get(parent.id);
            if (!binding || binding.writes || exported.has(binding.name) && binding.scope === names.program.scope) lose();
            else for (const use of binding.uses) if (!use.declares) objects.add(use.node);
          }
          break;
        default: lose();
      }
    } };
    follow(objects, sought, () => { outOfSight = true; });
    follow(intl, members, () => { intlOutOfSight = true; });
  }
  if (outOfSight) { for (const name of named) sought.add(name); if (named.has("Intl")) intlOutOfSight = true; }
  const known = Object.keys(intlMembers);
  if (intlOutOfSight) for (const name of [...known.filter(name => named.has(name)), ...spelledIn(chunks, named, known)]) members.add(name);
  for (const name of members) if (!known.includes(name)) members.delete(name);
  return { sought, members, named };
}

/** A classic script. A bundle is one call of a function around everything, which is left out. */
function script(source: string): Chunk {
  let text = source.replace(/^#!.*/, ""), tree = parse(text, "script"), base = source.length - text.length;
  const [statement, ...others] = tree.body.filter((node: Node) => node.type !== "EmptyStatement" && node.directive === undefined);
  const call = single(single(statement, "ExpressionStatement")?.expression, "CallExpression"), around = single(call?.callee, "ArrowFunctionExpression");
  if (!others.length && around && !around.async && !around.params.length && !call.arguments.length && around.body.type === "BlockStatement" && !around.body.body.some(returns)) {
    text = text.slice(around.body.start + 1, around.body.end - 1);
    base += around.body.start + 1;
    tree = parse(text, "script");
  }
  return { text, names: resolve(tree), exports: new Map(), imports: new Map(), base };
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
  chunks.set(file, { text, names: resolve(tree), exports, imports, file: path.join(directory, file) });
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
  const shared: Piece[] = [], pieces: ({ segment: string } & Piece)[] = [];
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
    const rewrite = (start: number, end: number): Piece => {
      let text = "", at = start;
      const origins: Piece["origins"] = [], origin = (from: number) => { origins.push({ at: text.length, file: chunk.file, from: from + (chunk.base ?? 0) }); };
      origin(start);
      for (const [from, { end: to, name }] of ordered) if (from >= start && from < end) {
        text += chunk.text.slice(at, from) + (shorthand.has(from) ? `${chunk.text.slice(from, to)}: ` : "") + name;
        at = to;
        origin(to);
      }
      return { text: text + chunk.text.slice(at, end), origins };
    };
    if (chunk.segment) { pieces.push({ segment: chunk.segment, ...rewrite(0, chunk.text.length) }); continue; }
    // Bun heads each module's code with its path.
    const heads = listed.length ? [...chunk.text.matchAll(/^\/\/ (.+)$/gm)].filter(match => listed.includes(match[1])) : [];
    shared.push(rewrite(0, heads[0]?.index ?? chunk.text.length));
    heads.forEach((head, index) => pieces.push({ segment: head[1], ...rewrite(head.index, heads[index + 1]?.index ?? chunk.text.length) }));
  }

  // The app has most of the segments, and in its order what comes earlier in the text needs no check.
  pieces.sort((a, b) => listed.indexOf(a.segment) - listed.indexOf(b.segment));
  let text = '"use strict";';
  const origins: Script["origins"] = [];
  const add = (piece: Piece) => { for (const origin of piece.origins) origins.push({ ...origin, at: origin.at + text.length }); text += `${piece.text}\n;\n`; };
  shared.forEach(add);
  if (!shared.length) text += "\n;\n";
  const places = pieces.map(piece => { const start = text.length; add(piece); return { start, end: text.length }; });
  return {
    text, places, origins,
    entries: entries.map(entry => (orders.get(entry) ?? []).flatMap(segment => pieces.flatMap((piece, index) => piece.segment === segment ? [index] : []))),
    mask: entries.reduce((mask, entry, index) => orders.has(entry) ? mask | 1 << index : mask, 0) >>> 0,
  };
}
