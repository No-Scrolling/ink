// Joins the chunks of a release whose app, worker and overlay share modules.
//
// `ink-compiler` leaves ES modules, and for each entry the modules it evaluates in order. The chunks
// become one script here, in which a module is a segment that runs only in the entries that list it.

import fs from "node:fs";
import path from "node:path";
import parse from "../../../vendor/porffor/compiler/parser/index.js";
import { resolve, type Binding, type Node } from "./scope.ts";

// In the order of `InkEntry` in `ink_program.h`.
export const entryNames = ["app", "worker", "overlay"];

export interface Segments {
  /** Where each segment is in the text. What is outside them runs in every entry. */
  places: { start: number; end: number }[];
  /** The segments of each entry, in the order they run. */
  entries: number[][];
}

interface Manifest { web?: string; entries: Record<string, { file: string; order: string[] }> }
interface Chunk { text: string; tree: Node; exports: Map<string, string>; imports: Map<string, { file: string; name: string }> }

export function link(input: string): { text: string; segments: Segments } {
  const manifest: Manifest = JSON.parse(fs.readFileSync(input, "utf8")), directory = path.dirname(input);
  const chunks = new Map<string, Chunk>();
  const read = (file: string) => {
    if (chunks.has(file)) return;
    const text = fs.readFileSync(path.join(directory, file), "utf8");
    const chunk: Chunk = { text, tree: parse(text, { module: true }), exports: new Map(), imports: new Map() };
    chunks.set(file, chunk);
    chunk.tree.body = chunk.tree.body.filter((statement: Node) => {
      if (statement.type === "ImportDeclaration") {
        const from = path.join(path.dirname(file), statement.source.value);
        read(from);
        for (const { local, imported } of statement.specifiers) {
          if (!imported) throw new Error(`${file} has an import that is not a list`);
          chunk.imports.set(local.name, { file: from, name: imported.name });
        }
      } else if (statement.type === "ExportNamedDeclaration" && !statement.declaration && !statement.source) {
        for (const { local, exported } of statement.specifiers) chunk.exports.set(exported.name, local.name);
      } else if (statement.type.startsWith("Export")) throw new Error(`${file} has an export that is not a list`);
      else return true;
      const { start, end } = statement;
      chunk.text = chunk.text.slice(0, start) + " ".repeat(end - start) + chunk.text.slice(end);
      return false;
    });
  };
  for (const { file } of Object.values(manifest.entries)) read(file);

  // A name stays as it is unless another chunk uses the same one.
  const resolved = [...chunks].map(([file, chunk]) => ({ file, chunk, names: resolve(chunk.tree) }));
  const users = new Map<string, number>();
  for (const { names } of resolved) for (const name of new Set([...names.program.scope.names.keys(), ...names.undeclared.keys()])) users.set(name, (users.get(name) ?? 0) + 1);
  const taken = new Set(resolved.flatMap(({ chunk }) => chunk.text.match(/[\w$]+/g) ?? []));
  const unique = new Map<string, Map<string, string>>();
  for (const { file, chunk, names } of resolved) {
    const exported = new Set(chunk.exports.values()), own = new Map<string, string>();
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

  const listed = [...new Set(["app", "overlay", "worker"].flatMap(entry => manifest.entries[entry]?.order ?? []))];
  const shared: string[] = [], pieces: { segment: string; text: string }[] = [];
  for (const { file, chunk, names: { program, undeclared, bindingOf, scopeOf } } of resolved) {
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
    walk(chunk.tree.body);
    const ordered = [...edits].sort(([a], [b]) => a - b);
    const rewrite = (start: number, end: number) => {
      let text = "", at = start;
      for (const [from, { end: to, name }] of ordered) if (from >= start && from < end) {
        text += chunk.text.slice(at, from) + (shorthand.has(from) ? `${chunk.text.slice(from, to)}: ` : "") + name;
        at = to;
      }
      return text + chunk.text.slice(at, end);
    };
    // Bun heads each module's code with its path.
    const heads = [...chunk.text.matchAll(/^\/\/ (.+)$/gm)].filter(match => listed.includes(match[1]));
    shared.push(rewrite(0, heads[0]?.index ?? chunk.text.length));
    heads.forEach((head, index) => pieces.push({ segment: head[1], text: rewrite(head.index, heads[index + 1]?.index ?? chunk.text.length) }));
  }

  // The app has most of the segments, and in its order what comes earlier in the text needs no check.
  pieces.sort((a, b) => listed.indexOf(a.segment) - listed.indexOf(b.segment));
  let text = `${manifest.web ? fs.readFileSync(path.join(directory, manifest.web), "utf8") : ""}\n${shared.join("\n")}\n`;
  const places = pieces.map(piece => { const start = text.length; text += `${piece.text}\n;\n`; return { start, end: text.length }; });
  const segmentsOf = (entry: string) => (manifest.entries[entry]?.order ?? []).flatMap(segment => pieces.flatMap((piece, index) => piece.segment === segment ? [index] : []));
  return { text, segments: { places, entries: entryNames.map(segmentsOf) } };
}
