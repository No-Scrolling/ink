declare const process: { env: { NODE_ENV: string } };
import { options, render as renderPreact, type Component, type ComponentChildren, type VNode } from "preact";
import type { ReactNode } from "react";
import { Activity, activityChanged, isComponentVisible } from "./visibility";
import { onNativeMessage } from "./native";
import { pressHandler } from "./press";
import type { Destination } from "./navigation";
import { ListData, listPatch, type ListSplice, type NativeListItem } from "./list-patch";

declare const __inkListPages: boolean;
declare const __inkLabels: boolean;
declare const __inkTreeEdits: boolean;
declare const __inkCommit: (operations: Operation[], edits?: Uint32Array) => void;
declare const __inkPost: (message: string) => void;

type Props = Record<string, unknown>;
const hostProperties = Symbol("ink.hostProps");
type HostProps = Props & { [hostProperties]?: Props };
// Preact only needs tree links and mutation methods; no browser DOM is involved.
class HostNode {
  id: number;
  props: Props = {};
  parentNode: HostNode | null = null;
  firstChild: HostNode | null = null;
  lastChild: HostNode | null = null;
  previousSibling: HostNode | null = null;
  nextSibling: HostNode | null = null;
  hidden = false;
  mounted = false;
  readonly nodeType: number;
  readonly namespaceURI = "http://www.w3.org/1999/xhtml";
  constructor(readonly type: string, text?: string) {
    this.id = type === "#root" ? 0 : allocateHostId();
    this.nodeType = type === "#text" ? 3 : 1;
    if (text !== undefined) this.props = { text: String(text) };
  }
  get localName() { return this.type; }
  get childNodes(): HostNode[] {
    const nodes: HostNode[] = [];
    for (let child = this.firstChild; child; child = child.nextSibling) nodes.push(child);
    return nodes;
  }
  get data() { return this.props.text; }
  set data(text: unknown) {
    this.props = { text: String(text) };
    if (this.mounted) (textChanges ?? createTextBatch()).push(this.id, String(text));
  }
  // Native props and callbacks are read together from the completed host vnode.
  setAttribute() {}
  removeAttribute() {}
  addEventListener() {}
  removeEventListener() {}
  appendChild(child: HostNode) { this.insertBefore(child, null); }
  insertBefore(child: HostNode, before: HostNode | null) {
    if (child === before) return;
    if (child.parentNode) child.parentNode.unlink(child);
    child.parentNode = this;
    child.previousSibling = before ? before.previousSibling : this.lastChild;
    child.nextSibling = before;
    if (child.previousSibling) child.previousSibling.nextSibling = child;
    else this.firstChild = child;
    if (before) before.previousSibling = child;
    else this.lastChild = child;
    if (this.id === 0 || this.mounted) {
      publish(child);
      treeEdit("insert", child.id, this.id, before?.id);
    }
  }
  unlink(child: HostNode) {
    if (child.previousSibling) child.previousSibling.nextSibling = child.nextSibling;
    else this.firstChild = child.nextSibling;
    if (child.nextSibling) child.nextSibling.previousSibling = child.previousSibling;
    else this.lastChild = child.previousSibling;
    child.parentNode = child.previousSibling = child.nextSibling = null;
  }
  removeChild(child: HostNode) {
    this.unlink(child);
    if (child.mounted) {
      treeEdit("remove", child.id, this.id);
      forget(child);
    }
  }
}
type Instance = HostNode;
type Operation =
  | { op: "create"; id: number; type: string; props: Props }
  | { op: "update"; id: number; props: Props }
  | { op: "list"; id: number; create: boolean; props: Props; measurement: NativeListItem["measurementKey"];
      pages: { keys: string[]; values: unknown[] }[]; indices?: Uint32Array }
  | { op: "canvaspath"; id: number; create?: true; points?: Float32Array; props: Props }
  | { op: "label"; id: number; create: boolean; style: number; text: string }
  | { op: "text"; changes: (number | string)[] }
  | { op: "insert"; id: number; parent: number; before: number | null }
  | { op: "remove"; id: number; parent: number }
  | { op: "hidden"; id: number; value: boolean };

const mounted = new Map<number, Instance>();
let nextId = 1;
let operations: Operation[] = [];
let edits: Uint32Array | undefined;
let editWords = 0;
let textChanges: (number | string)[] | undefined;
let commitScheduled = false;

function allocateHostId() {
  if (!Number.isSafeInteger(nextId)) throw new RangeError("Host identifiers exhausted");
  return nextId++;
}

function queue(operation: Operation, preserveTextBatch = false) {
  if (!preserveTextBatch) textChanges = undefined;
  operations.push(operation);
}

// A position in the object stream keeps tree edits ordered relative to
// creates, text batches and updates. Root and the append sentinel are both 0.
function treeEdit(kind: "insert" | "remove" | "hidden", id: number, parent: number, value = 0) {
  if (typeof __inkTreeEdits !== "undefined" && nextId <= 0x100000000) {
    textChanges = undefined;
    if (!edits || editWords === edits.length) {
      const expanded = new Uint32Array(editWords ? editWords * 2 : 16 * 5);
      if (edits) expanded.set(edits);
      edits = expanded;
    }
    edits[editWords++] = operations.length;
    edits[editWords++] = kind === "insert" ? 0 : kind === "remove" ? 1 : 2;
    edits[editWords++] = id;
    edits[editWords++] = parent;
    edits[editWords++] = value;
  } else if (kind === "insert") queue({ op: kind, id, parent, before: value || null });
  else if (kind === "remove") queue({ op: kind, id, parent });
  else queue({ op: kind, id, value: !!value });
}

function createTextBatch() {
  const changes: (number | string)[] = [];
  operations.push({ op: "text", changes });
  return textChanges = changes;
}

function textContent(type: string, props: Props): string | null {
  if (type !== "Text") return null;
  const value = props.text ?? props.children;
  return typeof value === "string" ? value : typeof value === "number" || typeof value === "bigint" ? String(value) : null;
}

function hostProps(type: string, props: Props): Props {
  if (type !== "Text" || props.href === undefined && props.url === undefined) return props;
  const { href, url, onPress, ...rest } = props;
  return { ...rest, onPress: pressHandler({ href: href as Destination | undefined, url: url as string | undefined, onPress: onPress as (() => void) | undefined }) };
}

function nativeValue(value: unknown): unknown {
  return typeof value === "function" ? true : value;
}

function nativeProps(props: Props, type: string): Props {
  const result: Props = {};
  for (const name of Object.keys(props)) {
    if (name === "children" || name === "ref") continue;
    const value = props[name];
    if (value === undefined) continue;
    result[name] = value instanceof ListData ? value.toArray() : nativeValue(value);
  }
  const text = textContent(type, props);
  if (text !== null) result.text = text;
  return result;
}

// One layout word for plain labels. Zero fields inherit the surrounding defaults.
// Keep in sync with HostProps::label. Other styles retain the full prop protocol.
function labelStyle(props: Props) {
  let style = 0;
  for (const key of Object.keys(props)) {
    if (key === "ref" || key === "children" || key === "text") continue;
    const value = props[key];
    if (value === undefined) continue;
    if (key === "tabularNumbers" && typeof value === "boolean") {
      if (value === true) style |= 1 << 28;
      continue;
    }
    if (typeof value !== "number" || !Number.isInteger(value) || value <= 0) return -1;
    if (key === "size" && value <= 255) style |= value;
    else if (key === "width" && value <= 4095) style |= value << 8;
    else if (key === "maxLines" && value <= 255) style |= value << 20;
    else return -1;
  }
  return style;
}

function publishText(id: number, props: Props, create: boolean) {
  if (typeof __inkLabels !== "undefined") {
    const text = textContent("Text", props);
    if (text !== null) {
      const style = labelStyle(props);
      if (style >= 0) return queue({ op: "label", id, create, style, text });
    }
  }
  const next = nativeProps(props, "Text");
  queue(create ? { op: "create", id, type: "Text", props: next } : { op: "update", id, props: next });
}

// Keep sparse edits and web runtimes on the original protocol. Bulk changes
// share one measurement key and never repeat the record envelope per row.
function publishList(id: number, props: Props, create: boolean) {
  const field = create ? "items" : "itemChanges";
  const splice = props.itemSplice as ListSplice | undefined;
  const rows = splice?.items ?? props[field] as NativeListItem[];
  if (typeof __inkListPages === "undefined" || !rows || rows.length < 128) {
    queue(create ? { op: "create", id, type: "NativeList", props } : { op: "update", id, props }, !create);
    return;
  }
  const pages = [];
  for (let start = 0; start < rows.length; start += 256) {
    const keys: string[] = [], values: unknown[] = [];
    const end = Math.min(start + 256, rows.length);
    for (let i = start; i < end; i++) {
      keys.push(rows[i].key);
      values.push(rows[i].values);
    }
    pages.push({ keys, values });
  }
  const indices = props.itemIndices ? new Uint32Array(props.itemIndices as number[]) : undefined;
  if (splice) props.itemSplice = { index: splice.index, remove: splice.remove };
  else delete props[field];
  delete props.itemIndices;
  queue({ op: "list", id, create, props, pages, indices, measurement: rows[0].measurementKey }, !create);
}

function publish(instance: Instance) {
  if (instance.mounted) return;
  instance.mounted = true;
  mounted.set(instance.id, instance);
  if (instance.type === "CanvasPath" && instance.props.points instanceof Float32Array) {
    const { points, stroke, strokeWidth } = instance.props;
    queue({ op: "canvaspath", id: instance.id, create: true, points, props: { stroke, strokeWidth } });
  } else if (instance.type === "Text") {
    publishText(instance.id, instance.props, true);
  } else if (instance.type === "NativeList" && instance.props.items instanceof ListData) {
    publishList(instance.id, nativeProps(instance.props, instance.type), true);
  } else {
    queue({ op: "create", id: instance.id, type: instance.type, props: nativeProps(instance.props, instance.type) });
  }
  if (instance.hidden) treeEdit("hidden", instance.id, 0, 1);
  for (let child = instance.firstChild; child; child = child.nextSibling) {
    publish(child);
    treeEdit("insert", child.id, instance.id);
  }
}

function forget(instance: Instance) {
  instance.mounted = false;
  mounted.delete(instance.id);
  for (let child = instance.firstChild; child; child = child.nextSibling) forget(child);
}

function sameListValue(a: unknown, b: unknown): boolean {
  if (Object.is(a, b)) return true;
  if (a === null || b === null || typeof a !== "object" || typeof b !== "object") return false;
  if (Array.isArray(a)) return Array.isArray(b) && a.length === b.length && a.every((value, index) => sameListValue(value, b[index]));
  if (Array.isArray(b)) return false;
  const previous = a as Props, next = b as Props;
  const keys = Object.keys(previous);
  return keys.length === Object.keys(next).length && keys.every(key => Object.hasOwn(next, key) && sameListValue(previous[key], next[key]));
}

function updateCompiledList(id: number, previous: Props, props: Props) {
  const before = previous.items as ListData, after = props.items as ListData;
  const patch = listPatch(before, after);
  let reordered = patch ? patch.keys !== undefined : before.length !== after.length;
  const changes: NativeListItem[] = patch?.changes ?? [];
  const indices = patch?.indices ?? [];
  let afterRows: NativeListItem[] | undefined;
  if (!patch && before !== after) {
    const beforeRows = before.toArray();
    afterRows = after.toArray();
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
  const next = nativeProps({ ...props, items: undefined, template: undefined }, "NativeList");
  const metadataChanged = Object.keys({ ...previous, ...props }).some(name =>
    name !== "items" && name !== "template" && !Object.is(nativeValue(previous[name]), nativeValue(props[name])));
  if (!changes.length && !reordered && !patch?.splices && !metadataChanged) return;
  next.itemChanges = changes;
  if (reordered) next.itemKeys = patch?.keys ?? afterRows!.map(item => item.key);
  else if (indices.length) next.itemIndices = indices;
  if (patch?.splices) {
    for (const itemSplice of patch.splices) publishList(id, { ...next, itemSplice }, false);
  } else {
    publishList(id, next, false);
  }
}

function update(instance: Instance, type: string, _oldProps: Props, props: Props) {
  const previous = instance.props;
  if (previous === props) return;
  const isText = type === "Text";
  if (isText) props = hostProps(type, props);
  instance.props = props;
  if (!instance.mounted) return;
  if (type === "CanvasPath" && props.points instanceof Float32Array) {
    const points = props.points === previous.points ? undefined : props.points;
    const style: Props = {};
    if (!Object.is(previous.stroke, props.stroke)) style.stroke = props.stroke === undefined ? "#ffffff" : props.stroke;
    if (!Object.is(previous.strokeWidth, props.strokeWidth)) style.strokeWidth = props.strokeWidth === undefined ? 1 : props.strokeWidth;
    if (points || Object.keys(style).length) {
      queue({ op: "canvaspath", id: instance.id, points, props: style }, true);
    }
    return;
  }
  if (type === "NativeList" && props.items instanceof ListData && previous.items instanceof ListData && previous.template === props.template) {
    updateCompiledList(instance.id, previous, props);
    return;
  }
  if (isText) {
    if (previous.inkLive !== props.inkLive || previous.strikethrough !== props.strikethrough
      || previous.size !== props.size || previous.width !== props.width
      || previous.align !== props.align || previous.maxLines !== props.maxLines
      || previous.tabularNumbers !== props.tabularNumbers || previous.weight !== props.weight
      || previous.letterSpacing !== props.letterSpacing || previous.lineHeight !== props.lineHeight
      || previous.scroll !== props.scroll
      || (previous.onPress !== props.onPress && nativeValue(previous.onPress) !== nativeValue(props.onPress))
      || nativeValue(previous.onDoubleTap) !== nativeValue(props.onDoubleTap)
      || nativeValue(previous.onSwipe) !== nativeValue(props.onSwipe)
      || nativeValue(previous.onLongPress) !== nativeValue(props.onLongPress)) {
      publishText(instance.id, props, false);
      return;
    }
    const children = props.text ?? props.children;
    if (children !== (previous.text ?? previous.children)) {
      if (typeof children === "string") return (textChanges ?? createTextBatch()).push(instance.id, children);
      if (typeof children === "number" || typeof children === "bigint") return (textChanges ?? createTextBatch()).push(instance.id, String(children));
      if (textContent(type, previous) !== null) (textChanges ?? createTextBatch()).push(instance.id, "");
    }
    return;
  }
  let previousCount = 0;
  let changed = false;
  for (const name of Object.keys(previous)) {
    if (name === "children" || name === "ref") continue;
    const value = previous[name];
    if (value === undefined) continue;
    previousCount++;
    const next = props[name];
    if (!Object.is(
      typeof value === "function" ? true : value,
      typeof next === "function" ? true : next,
    ) || !Object.hasOwn(props, name)) {
      changed = true;
      break;
    }
  }
  if (!changed) {
    let nextCount = 0;
    for (const name of Object.keys(props)) {
      if (name !== "children" && name !== "ref" && props[name] !== undefined) nextCount++;
    }
    if (previousCount === nextCount) return;
  }
  const next = nativeProps(props, type);
  if (type === "List" && next.windowTotal === undefined && nativeValue(previous.revision) === next.revision
    && nativeValue(previous.keys) === next.keys && nativeValue(previous.contentVersions) === next.contentVersions) {
    delete next.keys;
    delete next.contentVersions;
  }
  // Other node props cannot overwrite a pending text value.
  queue({ op: "update", id: instance.id, props: next }, type !== "#text");
}

function hide(instance: Instance, value: boolean) {
  if (instance.hidden === value) return;
  instance.hidden = value;
  if (instance.mounted) treeEdit("hidden", instance.id, 0, Number(value));
}

function errorMessage(error: unknown, info: { componentStack?: string | null }) {
  const message = error instanceof Error ? `${error.name}: ${error.message}\n${error.stack ?? ""}` : String(error);
  return info.componentStack ? `${message}\n${info.componentStack}` : message;
}

function report(error: unknown, info: { componentStack?: string | null }) {
  __inkPost(JSON.stringify({ type: "error", message: errorMessage(error, info) }));
}

// These fields are the stable, mangled option-hook ABI in the pinned Preact 10.
type HostVNode = VNode<Props> & { __e?: HostNode; __?: HostVNode; __k?: (HostVNode | null)[]; __c?: Component };
const hooks = options as typeof options & {
  __c?: (vnode: HostVNode, queue: unknown[]) => void;
  __inkNative?: boolean;
  __inkHost?: (node: HostNode, type: string, props: Props, vnode: HostVNode) => void;
};
hooks.__inkHost = (node, type, props, vnode) => {
  update(node, type, node.props, props);
  if (!node.parentNode && isHidden(vnode)) node.hidden = true;
};
const previousDiff = options.diffed;
options.diffed = vnode => {
  if (typeof vnode.type !== "string" && vnode.type != null) previousDiff?.(vnode);
  const host = vnode as HostVNode;
  if (!hooks.__inkNative) {
    if (typeof host.type === "string" && host.__e) update(host.__e, host.type, host.__e.props, (host.props as HostProps)[hostProperties]!);
    if (host.__e && (typeof host.type === "string" || host.type == null)) hide(host.__e, isHidden(host));
  }
  if (hooks.__inkNative && host.type == null && host.__e) hide(host.__e, isHidden(host));
  if (host.type === Activity && host.__c && activityChanged(host.__c)) visitVisibility(host);
};

function isHidden(vnode: HostVNode) {
  let component: Component | undefined;
  for (let parent = vnode.__; parent; parent = parent.__) {
    // A native ancestor already carries visibility for this entire branch.
    if (typeof parent.type === "string") return false;
    if (parent.__c) {
      component ??= parent.__c;
      if (parent.type === Activity) return !isComponentVisible(parent.__c);
    }
  }
  return component ? !isComponentVisible(component) : false;
}

function visitVisibility(vnode: HostVNode) {
  if (typeof vnode.type === "string" || vnode.type == null) {
    if (vnode.__e) hide(vnode.__e, isHidden(vnode));
    return;
  }
  for (const child of vnode.__k ?? []) if (child) visitVisibility(child);
}

const previousVNode = options.vnode;
options.vnode = vnode => {
  if (typeof vnode.type !== "string") {
    previousVNode?.(vnode);
    return;
  }
  const props = vnode.props as HostProps;
  // Preact reconciles children; Ink compares native props once, after the diff.
  // Keep the original props in this envelope so cloned compiler-cached vnodes
  // retain them without copying or normalising every native property.
  if (!hooks.__inkNative && !props[hostProperties]) {
    (vnode as VNode<HostProps>).props = {
      children: (textContent(vnode.type, props) === null ? props.children : undefined) as ComponentChildren,
      [hostProperties]: props,
    };
  }
};

// QuickJS has no browser paint cycle. Run effects before presenting queued ops.
options.requestAnimationFrame = callback => { queueMicrotask(callback); };
options.debounceRendering = queueMicrotask;
const previousCommit = hooks.__c;
hooks.__c = (vnode, components) => {
  previousCommit?.(vnode, components);
  if (commitScheduled) return;
  commitScheduled = true;
  queueMicrotask(() => queueMicrotask(() => {
    const committed = operations;
    operations = [];
    textChanges = undefined;
    commitScheduled = false;
    if (edits && editWords) {
      // The bridge snapshots the words before reading props. Retain at most
      // 256 edits between commits, even after opening a very large screen.
      const packed = edits.subarray(0, editWords);
      editWords = 0;
      if (edits.length > 256 * 5) edits = undefined;
      __inkCommit(committed, packed);
    } else if (committed.length) __inkCommit(committed);
  }));
};

// Preact creates nodes through document, but all layout and painting stay native.
Object.assign(globalThis, { document: {
  createElementNS: (_namespace: string, type: string) => new HostNode(type),
  createElement: (type: string) => new HostNode(type),
  createTextNode: (text: string) => new HostNode("#text", text),
} });

export function dispatchEvent(id: number, name: string, args: unknown[]) {
  const handler = mounted.get(id)?.props[name];
  if (typeof handler === "function") handler(...args);
}

let developmentRoot: HostNode | undefined;
export function render(element: ReactNode) {
  const container = process.env.NODE_ENV === "development" && developmentRoot || new HostNode("#root");
  if (process.env.NODE_ENV === "development") developmentRoot = container;
  onNativeMessage("event", message => {
    if (typeof message.id !== "number" || !Number.isSafeInteger(message.id)
      || typeof message.name !== "string" || !Array.isArray(message.args)) {
      throw new Error("Invalid native event");
    }
    dispatchEvent(message.id, message.name, message.args);
  });
  const updateRoot = () => {
    try {
      renderPreact(element as ComponentChildren, container as unknown as Parameters<typeof renderPreact>[1]);
    } catch (error) {
      report(error, {});
    }
  };
  // Prefresh replaces mounted component types at the end of the bundle.
  // Apply the new root afterwards so matching components keep their state.
  if (process.env.NODE_ENV === "development") queueMicrotask(updateRoot);
  else updateRoot();
  return () => renderPreact(null, container as unknown as Parameters<typeof renderPreact>[1]);
}
