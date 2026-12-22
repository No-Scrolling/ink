import { ListRows, type NativeListItem, type ListSplice } from "./list-rows";

export type { NativeListItem, ListSplice };

type Patch = { previous: ListData; changes: NativeListItem[]; indices?: number[]; keys?: string[]; splices?: ListSplice[] };

type Leaf = { rows: readonly NativeListItem[]; length: number; height: 1 };
type Branch = { left: Node; right: Node; length: number; height: number };
type Node = Leaf | Branch;

// Chunked, persistent order. A render may prepare a new order while the host
// still displays the old one, so edits share unaffected branches.
const chunkSize = 32;

function branch(left: Node, right: Node): Branch {
  return { left, right, length: left.length + right.length, height: 1 + Math.max(left.height, right.height) };
}

function balance(left: Node, right: Node): Node {
  if ("left" in left && left.height > right.height + 1) {
    const middle = left.right;
    if ("left" in middle && middle.height > left.left.height) {
      return branch(branch(left.left, middle.left), branch(middle.right, right));
    }
    return branch(left.left, branch(middle, right));
  }
  if ("right" in right && right.height > left.height + 1) {
    const middle = right.left;
    if ("left" in middle && middle.height > right.right.height) {
      return branch(branch(left, middle.left), branch(middle.right, right.right));
    }
    return branch(branch(left, middle), right.right);
  }
  return branch(left, right);
}

function join(left: Node | null, right: Node | null): Node | null {
  if (!left || !right) return left ?? right;
  if ("rows" in left && "rows" in right && left.length + right.length <= chunkSize) {
    return { rows: [...left.rows, ...right.rows], length: left.length + right.length, height: 1 };
  }
  if ("left" in left && left.height > right.height + 1) return balance(left.left, join(left.right, right)!);
  if ("right" in right && right.height > left.height + 1) return balance(join(left, right.left)!, right.right);
  return branch(left, right);
}

function build(rows: readonly NativeListItem[], start: number, end: number): Node | null {
  const length = end - start;
  if (!length) return null;
  if (length <= chunkSize) return { rows: rows.slice(start, end), height: 1, length };
  const middle = start + Math.floor(length / 2);
  return branch(build(rows, start, middle)!, build(rows, middle, end)!);
}

function split(node: Node | null, index: number): [Node | null, Node | null] {
  if (!node || index === 0) return [null, node];
  if (index === node.length) return [node, null];
  if ("rows" in node) return [build(node.rows, 0, index), build(node.rows, index, node.length)];
  if (index < node.left.length) {
    const [left, right] = split(node.left, index);
    return [left, join(right, node.right)];
  }
  const [left, right] = split(node.right, index - node.left.length);
  return [join(node.left, left), right];
}

function replace(node: Node, index: number, item: NativeListItem): Node {
  if ("rows" in node) {
    const rows = node.rows.slice();
    rows[index] = item;
    return { ...node, rows };
  }
  return index < node.left.length
    ? branch(replace(node.left, index, item), node.right)
    : branch(node.left, replace(node.right, index - node.left.length, item));
}

function appendRows(node: Node | null, rows: NativeListItem[]) {
  if (!node) return;
  if ("rows" in node) rows.push(...node.rows);
  else {
    appendRows(node.left, rows);
    appendRows(node.right, rows);
  }
}

const patches = new WeakMap<ListData, Patch>();

type Values = Record<string, unknown>;

function sameListValue(a: unknown, b: unknown): boolean {
  if (Object.is(a, b)) return true;
  if (a === null || b === null || typeof a !== "object" || typeof b !== "object") return false;
  if (Array.isArray(a)) return Array.isArray(b) && a.length === b.length && a.every((value, index) => sameListValue(value, b[index]));
  if (Array.isArray(b)) return false;
  const previous = a as Values, next = b as Values;
  const keys = Object.keys(previous);
  return keys.length === Object.keys(next).length && keys.every(key => Object.hasOwn(next, key) && sameListValue(previous[key], next[key]));
}

export class ListData extends ListRows {
  private constructor(private readonly root: Node | null) { super(); }

  static from(rows: readonly NativeListItem[]) {
    return new ListData(build(rows, 0, rows.length));
  }

  get length() { return this.root?.length ?? 0; }

  at(index: number): NativeListItem | undefined {
    if (index < 0 || index >= this.length) return undefined;
    let node = this.root!;
    while ("left" in node) {
      if (index < node.left.length) node = node.left;
      else {
        index -= node.left.length;
        node = node.right;
      }
    }
    return node.rows[index];
  }

  splice({ index, remove, items }: ListSplice) {
    const [left, tail] = split(this.root, index);
    const [, right] = split(tail, remove);
    return new ListData(join(join(left, build(items, 0, items.length)), right));
  }

  replace(index: number, item: NativeListItem) {
    return new ListData(replace(this.root!, index, item));
  }

  toArray() {
    const rows: NativeListItem[] = [];
    appendRows(this.root, rows);
    return rows;
  }

  changesSince(previous: ListRows) {
    const before = previous as ListData;
    const patch = listPatch(before, this);
    let reordered = patch ? patch.keys !== undefined : before.length !== this.length;
    const changes: NativeListItem[] = patch?.changes ?? [];
    const indices = patch?.indices ?? [];
    let afterRows: NativeListItem[] | undefined;
    if (!patch && before !== this) {
      const beforeRows = before.toArray();
      afterRows = this.toArray();
      let byKey: Map<string, NativeListItem> | undefined;
      for (let index = 0; index < afterRows.length; index++) {
        const item = afterRows[index];
        let old: NativeListItem | undefined = beforeRows[index];
        if (old?.key !== item.key) {
          reordered = true;
          byKey ??= new Map(beforeRows.map(item => [item.key, item]));
          old = byKey.get(item.key);
        }
        if (!old || !sameListValue(old.measurementKey, item.measurementKey) || !sameListValue(old.values, item.values)) {
          changes.push(item);
          indices.push(index);
        }
      }
    }
    return { patch, changes, indices, reordered, afterRows };
  }
}

export function rememberListPatch(items: ListData, patch: Patch) {
  patches.set(items, patch);
}

function listPatch(previous: ListData, items: ListData) {
  const patch = patches.get(items);
  patches.delete(items);
  return patch?.previous === previous ? patch : undefined;
}
