import { pressHandler } from "./press";
import type { Destination } from "./navigation";
import { ListRows } from "./list-rows";

declare const __inkCommit: (operations: Operation[]) => void;

type Props = Record<string, unknown>;
export class HostNode {
  id: number;
  props: Props = {};
  parentNode: HostNode | null = null;
  firstChild: HostNode | null = null;
  lastChild: HostNode | null = null;
  previousSibling: HostNode | null = null;
  nextSibling: HostNode | null = null;
  hidden = false;
  mounted = false;
  /** Scratch space for reordering siblings. */
  order = 0;
  constructor(readonly type: string, text?: string) {
    this.id = type === "#root" ? 0 : allocateHostId();
    if (text !== undefined) this.props = { text: String(text) };
  }
  set text(value: string) {
    this.props = { text: value };
    if (this.mounted) (textChanges ?? createTextBatch()).push(this.id, value);
  }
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
      queue({ op: "insert", id: child.id, parent: this.id, before: before?.id ?? null });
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
      queue({ op: "remove", id: child.id, parent: this.id });
      forget(child);
    }
  }
}
type Instance = HostNode;
type Operation =
  | { op: "create"; id: number; type: string; props: Props }
  | { op: "update"; id: number; props: Props }
  | { op: "canvaspath"; id: number; create?: true; points?: Float32Array; props: Props }
  | { op: "text"; changes: (number | string)[] }
  | { op: "insert"; id: number; parent: number; before: number | null }
  | { op: "remove"; id: number; parent: number }
  | { op: "hidden"; id: number; value: boolean };

const mounted = new Map<number, Instance>();
let nextId = 1;
let operations: Operation[] = [];
let textChanges: (number | string)[] | undefined;

function allocateHostId() {
  if (!Number.isSafeInteger(nextId)) throw new RangeError("Host identifiers exhausted");
  return nextId++;
}

function queue(operation: Operation, preserveTextBatch = false) {
  if (!preserveTextBatch) textChanges = undefined;
  operations.push(operation);
}

function createTextBatch() {
  const changes: (number | string)[] = [];
  operations.push({ op: "text", changes });
  return textChanges = changes;
}

export function textContent(type: string, props: Props): string | null {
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
    result[name] = value instanceof ListRows ? value.toArray() : nativeValue(value);
  }
  const text = textContent(type, props);
  if (text !== null) result.text = text;
  return result;
}

function publish(instance: Instance) {
  if (instance.mounted) return;
  instance.mounted = true;
  mounted.set(instance.id, instance);
  if (instance.type === "CanvasPath" && instance.props.points instanceof Float32Array) {
    const { points, stroke, strokeWidth } = instance.props;
    queue({ op: "canvaspath", id: instance.id, create: true, points, props: { stroke, strokeWidth } });
  } else {
    queue({ op: "create", id: instance.id, type: instance.type, props: nativeProps(instance.props, instance.type) });
  }
  if (instance.hidden) queue({ op: "hidden", id: instance.id, value: true });
  for (let child = instance.firstChild; child; child = child.nextSibling) {
    publish(child);
    queue({ op: "insert", id: child.id, parent: instance.id, before: null });
  }
}

function forget(instance: Instance) {
  instance.mounted = false;
  mounted.delete(instance.id);
  for (let child = instance.firstChild; child; child = child.nextSibling) forget(child);
}

function updateCompiledList(id: number, previous: Props, props: Props) {
  const rows = props.items as ListRows;
  const { patch, changes, indices, reordered, afterRows } = rows.changesSince(previous.items as ListRows);
  const next = nativeProps({ ...props, items: undefined, template: undefined }, "NativeList");
  const metadataChanged = Object.keys({ ...previous, ...props }).some(name =>
    name !== "items" && name !== "template" && !Object.is(nativeValue(previous[name]), nativeValue(props[name])));
  if (!changes.length && !reordered && !patch?.splices && !metadataChanged) return;
  next.itemChanges = changes;
  if (reordered) next.itemKeys = patch?.keys ?? afterRows!.map(item => item.key);
  else if (indices.length) next.itemIndices = indices;
  if (patch?.splices) {
    for (const itemSplice of patch.splices) queue({ op: "update", id, props: { ...next, itemSplice } }, true);
  } else {
    queue({ op: "update", id, props: next }, true);
  }
}

export function update(instance: Instance, type: string, props: Props) {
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
  if (type === "NativeList" && props.items instanceof ListRows && previous.items instanceof ListRows && previous.template === props.template) {
    updateCompiledList(instance.id, previous, props);
    return;
  }
  if (isText) {
    if (previous.size !== props.size || previous.width !== props.width
      || previous.align !== props.align || previous.maxLines !== props.maxLines
      || previous.tabularNumbers !== props.tabularNumbers || previous.weight !== props.weight
      || previous.letterSpacing !== props.letterSpacing || previous.lineHeight !== props.lineHeight
      || previous.scroll !== props.scroll
      || (previous.onPress !== props.onPress && nativeValue(previous.onPress) !== nativeValue(props.onPress))
      || nativeValue(previous.onDoubleTap) !== nativeValue(props.onDoubleTap)
      || nativeValue(previous.onSwipe) !== nativeValue(props.onSwipe)
      || nativeValue(previous.onLongPress) !== nativeValue(props.onLongPress)) {
      queue({ op: "update", id: instance.id, props: nativeProps(props, type) });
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
  if (type === "List" && nativeValue(previous.revision) === next.revision
    && nativeValue(previous.keys) === next.keys && nativeValue(previous.contentVersions) === next.contentVersions) {
    delete next.keys;
    delete next.contentVersions;
  }
  // Other node props cannot overwrite a pending text value.
  queue({ op: "update", id: instance.id, props: next }, type !== "#text");
}

export function hide(instance: Instance, value: boolean) {
  if (instance.hidden === value) return;
  instance.hidden = value;
  if (instance.mounted) queue({ op: "hidden", id: instance.id, value });
}

let presentScheduled = false;
/** Send the queued operations once the effects of this commit have run. */
export function present() {
  if (presentScheduled) return;
  presentScheduled = true;
  queueMicrotask(sendLater);
}
// Made once, not for each commit.
const sendLater = () => queueMicrotask(send);
function send() {
  const committed = operations;
  operations = [];
  textChanges = undefined;
  presentScheduled = false;
  if (committed.length) __inkCommit(committed);
}

export function dispatchEvent(id: number, name: string, args: unknown[]) {
  const handler = mounted.get(id)?.props[name];
  if (typeof handler === "function") handler(...args);
}
