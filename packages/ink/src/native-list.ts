import { createElement, useLayoutEffect, useMemo, useRef, useState, type ComponentProps, type ReactNode } from "./react";
import { ReactList, useListPaginationEvents, type ListPagination, type ListProps } from "./list";
import type { Row } from "./image";
import { pressHandler } from "./press";
import { hostCodecs, nativeProps as bridgeProps, nativeValue as bridgeValue, queue, type HostCodec } from "./host";
import { ListRows } from "./list-rows";
import { ListData, rememberListPatch, type NativeListItem, type ListSplice } from "./list-patch";

export { fixedListRow } from "./fixed-list-row";

type Captured = { value: unknown; prototype?: object | null; fields?: [PropertyKey, boolean, Captured][] };
type Scope = { identity: string; values: readonly Captured[] };
type Capture = { identity: string; values: () => readonly unknown[]; usesIndex?: boolean };
type Template = NativeRowNode;
type Plan<T> = { project: (item: T, index: number) => unknown[]; template: Template; key: string; scope?: Capture };
const templateKeys = /* @__PURE__ */ new WeakMap<Template, string>();
let templates = 0;
// Whether any row has a scope. The compiler leaves out what only those use from a program without one:
// rows that later renders keep, and long lists prepared in steps.
let scoped = false;
const needsReact = /* @__PURE__ */ Symbol("list needs React");
const plans = /* @__PURE__ */ new WeakMap<Function, Plan<unknown>>();
const keys = /* @__PURE__ */ new WeakMap<Function, string>();
const plainRecords = /* @__PURE__ */ new WeakSet<object>();
declare const __inkIsProxy: (value: unknown) => boolean;
const isProxy = typeof __inkIsProxy === "function" ? __inkIsProxy : undefined;
declare const __inkIsDenseArray: (value: unknown) => boolean;
const isDenseArray = typeof __inkIsDenseArray === "function" ? __inkIsDenseArray : undefined;
/** May say no to plain data, never yes to other values. */
declare const __inkIsPlainData: (value: unknown) => boolean;
const isPlainData = typeof __inkIsPlainData === "function" ? __inkIsPlainData : undefined;
declare const __inkSameArrayRange: (before: readonly unknown[], earlier: number,
  after: readonly unknown[], later: number, count: number) => boolean;
const sameArrayRange = typeof __inkSameArrayRange === "function" ? __inkSameArrayRange : undefined;

function bareFunctionPrototype(value: unknown, owner: Function): value is object {
  if (value === null || typeof value !== "object" || isProxy?.(value)) return false;
  if (Object.getPrototypeOf(value) !== Object.prototype || Reflect.ownKeys(value).length !== 1) return false;
  const constructor = Object.getOwnPropertyDescriptor(value, "constructor");
  return !!constructor && "value" in constructor && constructor.value === owner;
}

function plainData(value: unknown, cache = plainRecords, visiting = new Set<object>()): boolean {
  if (value === null || typeof value !== "object" && typeof value !== "function") return true;
  if (isPlainData?.(value) || cache.has(value)) return true;
  if (isProxy?.(value)) return false;
  if (visiting.has(value) || visiting.size >= 64) return false;
  const prototype = Object.getPrototypeOf(value);
  if (prototype !== null && prototype !== Object.prototype && prototype !== Array.prototype
    && !(typeof value === "function" && prototype === Function.prototype)) return false;
  visiting.add(value);
  const properties: Record<PropertyKey, PropertyDescriptor> = Object.getOwnPropertyDescriptors(value);
  const plain = Reflect.ownKeys(properties).every(key => {
    const property = properties[key];
    if (!("value" in property)) return false;
    if (["toString", "valueOf", Symbol.toPrimitive].includes(key) && typeof property.value === "function") return false;
    if (key === "prototype" && typeof value === "function" && bareFunctionPrototype(property.value, value)) return true;
    return plainData(property.value, cache, visiting);
  });
  visiting.delete(value);
  if (plain && isProxy) cache.add(value);
  return plain;
}

/** @internal A compiler-proven field extractor has no captured state. */
export function nativeListKey<T>(extract: (item: T, index: number) => string, identity: string) {
  keys.set(extract, identity);
  return extract;
}

/** @internal Created by the Ink compiler; application List props stay unchanged. */
export function nativeListRow<T>(render: (item: T, index: number) => ReactNode, project: Plan<T>["project"], template: Template, scope?: Capture) {
  let key = templateKeys.get(template);
  if (key === undefined) templateKeys.set(template, key = `template${templates++}`);
  if (scope) scoped = true;
  plans.set(render, { project: project as Plan<unknown>["project"], template, key, scope });
  return render;
}

/** @internal Match React's primitive text children without invoking components. */
export function listText(parts: unknown[]): string {
  return parts.map(value => {
    if (value == null || typeof value === "boolean") return "";
    if (Array.isArray(value)) return listText(value);
    if (!["string", "number", "bigint"].includes(typeof value)) throw needsReact;
    return String(value);
  }).join("");
}

/** @internal The same presentation fields as Ink's stateless Row component. */
export function listRowFields(props: ComponentProps<typeof Row>) {
  return { image: props.image, title: props.title, titleMaxLines: props.titleMaxLines,
    titleIcon: props.titleIcon, subtitle: props.subtitle, subtitleIcon: props.subtitleIcon,
    selected: props.selected, onLongPress: props.onLongPress,
    onPress: pressHandler(props) ?? (props.onLongPress ? () => {} : undefined) };
}

function nativeValue(value: unknown, previous?: unknown): unknown {
  if (typeof value === "function") return true;
  if (value == null) return null;
  if (Array.isArray(value)) {
    const before = Array.isArray(previous) ? previous : [];
    const next = value.map((item, index) => nativeValue(item, before[index]));
    return before.length === next.length && next.every((item, index) => Object.is(item, before[index])) ? before : next;
  }
  if (typeof value === "object") {
    const before = previous !== null && typeof previous === "object" && !Array.isArray(previous)
      ? previous as Record<string, unknown> : {};
    const next: Record<string, unknown> = {};
    let unchanged = true;
    for (const key of Object.keys(value)) {
      const item = nativeValue(Reflect.get(value, key), before[key]);
      next[key] = item;
      if (!Object.hasOwn(before, key) || !Object.is(item, before[key])) unchanged = false;
    }
    return unchanged && Object.keys(next).length === Object.keys(before).length ? before : next;
  }
  return value;
}

type NativeItem = NativeListItem;
type Records<T> = { data: ListData; keys: Set<string>; keyChanges?: { removed: string[]; added: string[] }; template: Template;
  items: readonly T[]; key: string | Function; measurementKey?: string | number; scope?: Scope; dense: boolean };
const cooperativeListSize = 512;
const preparationBudget = 4;
const minimumPreparationRows = 32;
const maximumPreparationRows = 128;
// Stopping and going on takes longer than most rows do.
const preparationStep = 16;
type Preparation<T> = { steps: Generator<number, Records<T> | null>; result?: { value: Records<T> | null }; error?: { value: unknown } };
type Request<T> = { items: readonly T[]; key: string | Function; plan: Plan<T>;
  measurementKey?: string | number; scope?: Scope; preparation: Preparation<T>; synchronous?: { value: Records<T> | null };
  eventPositions: Map<string, number | undefined> };
type Prepared<T> = { request: Request<T>; generation: number } &
  ({ status: "ready"; value: Records<T> | null } | { status: "error"; error: unknown });

function listItem<T>(items: readonly T[], index: number): T {
  const property = Object.getOwnPropertyDescriptor(items, index);
  if (!property || !("value" in property)) throw needsReact;
  return property.value;
}

function* replaceInPlace<T>(previous: Records<T>, items: readonly T[], plan: Plan<T>,
  keyExtractor: ListProps<T>["keyExtractor"], dense: boolean): Generator<number, Records<T> | undefined> {
  let data = previous.data;
  const changes: NativeItem[] = [];
  const indices: number[] = [];
  for (let index = 0; index < items.length; index++) {
    const item = dense ? items[index] : listItem(items, index);
    const prior = previous.items[index];
    if (item === prior && (item !== 0 || Object.is(item, prior))) continue;
    const before = previous.data.at(index)!;
    if (!plainData(item)) throw needsReact;
    if (keyExtractor(item, index) !== before.key) return undefined;
    const projected = nativeValue(plan.project(item, index), before.values);
    if (projected !== before.values) {
      const record = { key: before.key, values: projected, measurementKey: before.measurementKey };
      data = data.replace(index, record);
      changes.push(record);
      indices.push(index);
    }
    yield 1;
  }
  if (data !== previous.data) rememberListPatch(data, { previous: previous.data, changes, indices });
  return { ...previous, keyChanges: undefined, data, items, dense };
}

// `index` addresses the previous rows; `at` is the splice position when earlier edits shift it.
type RowEdit = { index: number; remove: number; insertAt: number; insert: number; at?: number };

function shiftedEdges<T>(before: readonly T[], items: readonly T[]): RowEdit[] | undefined {
  if (!sameArrayRange || !before.length || !items.length) return undefined;
  const oldHead = listItem(before, 0), newHead = listItem(items, 0);
  if (Object.is(oldHead, newHead)
    || Object.is(listItem(before, before.length - 1), listItem(items, items.length - 1))) return undefined;

  let oldStart = 0, newStart = 0;
  for (let offset = 1; offset <= maximumPreparationRows; offset++) {
    if (offset < items.length && Object.is(listItem(items, offset), oldHead)) {
      newStart = offset;
      break;
    }
    if (offset < before.length && Object.is(listItem(before, offset), newHead)) {
      oldStart = offset;
      break;
    }
  }
  if (oldStart === newStart) return undefined;
  const shared = Math.min(before.length - oldStart, items.length - newStart);
  const oldEnd = oldStart + shared, newEnd = newStart + shared;
  const remove = before.length - oldEnd, insert = items.length - newEnd;
  if ((!remove && !insert) || oldStart + newStart + remove + insert > maximumPreparationRows) return undefined;
  if (!Object.is(listItem(before, oldEnd - 1), listItem(items, newEnd - 1))) return undefined;
  // Validate the retained slots and check that no shared row needs to be reprojected.
  if (!sameArrayRange(before, oldStart, items, newStart, shared)) return undefined;

  const head = { index: 0, remove: oldStart, insertAt: 0, insert: newStart };
  // Remove head rows first so a full list cannot briefly exceed the native row limit.
  if (oldStart) return [head, { index: oldEnd, remove, insertAt: newEnd, insert, at: newEnd }];
  // Otherwise apply the tail edit first so the head edit cannot shift its index.
  return [{ index: oldEnd, remove, insertAt: newEnd, insert }, head];
}

function* spliceInPlace<T>(previous: Records<T>, items: readonly T[], plan: Plan<T>,
  keyExtractor: ListProps<T>["keyExtractor"]): Generator<number, Records<T> | undefined> {
  const before = previous.items;
  const shared = Math.min(before.length, items.length);
  let index = 0;
  while (index < shared) {
    const prior = before[index], item = items[index];
    if (prior !== item || prior === 0 && !Object.is(prior, item)) break;
    index++;
  }
  let suffix = 0;
  while (suffix < shared - index) {
    const prior = before[before.length - 1 - suffix], item = items[items.length - 1 - suffix];
    if (prior !== item || prior === 0 && !Object.is(prior, item)) break;
    suffix++;
  }
  const remove = before.length - index - suffix;
  const insert = items.length - index - suffix;
  if (suffix && remove !== insert && plan.scope?.usesIndex !== false) return undefined;
  // Large replacements and reorders use the cooperative keyed reconciliation.
  if (remove + insert > maximumPreparationRows && remove && insert) return undefined;
  return yield* projectSplices(previous, items, plan, keyExtractor, [{ index, remove, insertAt: index, insert }]);
}

function* projectSplices<T>(previous: Records<T>, items: readonly T[], plan: Plan<T>,
  keyExtractor: ListProps<T>["keyExtractor"], edits: RowEdit[]): Generator<number, Records<T> | undefined> {
  const removed = new Set<string>();
  for (const edit of edits) {
    for (let offset = 0; offset < edit.remove; offset++) {
      removed.add(previous.data.at(edit.index + offset)!.key);
      yield 1;
    }
  }
  const added = new Set<string>();
  const splices: ListSplice[] = [];
  let data = previous.data;
  for (const edit of edits) {
    const inserted: NativeItem[] = [];
    for (let offset = 0; offset < edit.insert; offset++) {
      const row = edit.insertAt + offset;
      const item = listItem(items, row);
      if (!plainData(item)) throw needsReact;
      const key = keyExtractor(item, row);
      if (removed.has(key)) return undefined;
      if (typeof key !== "string" || added.has(key) || previous.keys.has(key)) throw new Error("List keys must be unique strings");
      added.add(key);
      inserted.push({ key, values: nativeValue(plan.project(item, row)), measurementKey: previous.measurementKey ?? null });
      yield 1;
    }
    const splice = { index: edit.at ?? edit.index, remove: edit.remove, items: inserted };
    data = data.splice(splice);
    splices.push(splice);
  }
  rememberListPatch(data, { previous: previous.data, changes: [], splices });
  return { ...previous, data, items, dense: true, keyChanges: { removed: [...removed], added: [...added] } };
}

function captureValue(value: unknown, cache: WeakMap<object, Captured>, visiting = new Set<object>()): Captured {
  if (value === null || typeof value !== "object" && typeof value !== "function") return { value };
  const previous = cache.get(value);
  if (previous && isProxy) return previous;
  if (isProxy?.(value) || visiting.has(value) || visiting.size >= 64) throw needsReact;
  const prototype = Object.getPrototypeOf(value);
  if (prototype !== null && prototype !== Object.prototype && prototype !== Array.prototype
    && !(typeof value === "function" && prototype === Function.prototype)) throw needsReact;
  visiting.add(value);
  const properties: Record<PropertyKey, PropertyDescriptor> = Object.getOwnPropertyDescriptors(value);
  const fields: NonNullable<Captured["fields"]> = [];
  for (const key of Reflect.ownKeys(properties)) {
    const property = properties[key];
    if (!("value" in property)) throw needsReact;
    if (["toString", "valueOf", Symbol.toPrimitive].includes(key) && typeof property.value === "function") throw needsReact;
    const field = key === "prototype" && typeof value === "function" && bareFunctionPrototype(property.value, value)
      ? { value: property.value } : captureValue(property.value, cache, visiting);
    fields.push([key, !!property.enumerable, field]);
  }
  visiting.delete(value);
  const captured: Captured = { value, prototype, fields };
  cache.set(value, captured);
  return captured;
}

function sameCapture(before: Captured, after: Captured, seen: WeakMap<Captured, Captured>): boolean {
  // Other JS hosts cannot establish that an object has no Proxy traps.
  if (before.value !== null && (typeof before.value === "object" || typeof before.value === "function") && !isProxy) return false;
  if (!Object.is(before.value, after.value) || before.prototype !== after.prototype) return false;
  const previous = before.fields, current = after.fields;
  if (!previous || !current) return previous === current;
  if (seen.get(before) === after) return true;
  seen.set(before, after);
  return previous.length === current.length && current.every(([key, enumerable, value], index) =>
    key === previous[index][0] && enumerable === previous[index][1] && sameCapture(previous[index][2], value, seen));
}

function sameScopeValues(before: readonly Captured[], after: readonly Captured[]): boolean {
  const seen = new WeakMap<Captured, Captured>();
  return before.length === after.length && after.every((value, index) => sameCapture(before[index], value, seen));
}

function captureScope<T>(plan: Plan<T>, items: readonly T[]): Scope | undefined {
  if (!scoped || !plan.scope) return;
  const captured = items.length ? plan.scope.values() : [];
  // Captures can mutate between slices; validate each fresh snapshot without the row cache.
  return { identity: plan.scope.identity, values: captured.map(value => captureValue(value, new WeakMap())) };
}

function sameScope(before?: Scope, after?: Scope): boolean {
  return scoped && !!before && !!after && before.identity === after.identity && sameScopeValues(before.values, after.values);
}

function capturesMatch<T>(request: Request<T>, latestPlan: Plan<T> | null): boolean {
  return !!latestPlan && sameScope(request.scope, captureScope(request.plan, request.items))
    && (latestPlan === request.plan || sameScope(request.scope, captureScope(latestPlan, request.items)));
}

// The insertions and removals that lead from one order to another, if it takes few and no row moves past another.
function orderSplices(before: readonly NativeItem[], positions: Map<string, number>, after: readonly NativeItem[]): ListSplice[] | undefined {
  const shared = Math.min(before.length, after.length);
  if (!shared) return undefined;
  const splice = (index: number, remove: number, start: number, end: number): ListSplice | undefined => {
    const items = after.slice(start, end);
    return items.some(item => positions.has(item.key)) ? undefined : { index, remove, items };
  };
  let start = 0, end = 0;
  while (start < shared && before[start].key === after[start].key) start++;
  while (end < shared - start && before[before.length - 1 - end].key === after[after.length - 1 - end].key) end++;
  if (before.length + after.length - 2 * (start + end) <= maximumPreparationRows) {
    const middle = splice(start, before.length - start - end, start, after.length - end);
    if (middle) return [middle];
  }
  // Rows that left one end while others came at the other.
  const removed = positions.get(after[0].key) ?? 0;
  const added = removed ? 0 : after.findIndex(item => item.key === before[0].key);
  if (added < 0) return undefined;
  const kept = Math.min(before.length - removed, after.length - added);
  const oldEnd = removed + kept, newEnd = added + kept;
  if (removed + added + before.length - oldEnd + after.length - newEnd > maximumPreparationRows) return undefined;
  for (let index = 0; index < kept; index++) if (before[removed + index].key !== after[added + index].key) return undefined;
  // What removes from the head, or else from the tail, goes first, so that a full list cannot briefly exceed the native row limit.
  const head = splice(0, removed, 0, added), tail = splice(added ? oldEnd : newEnd, before.length - oldEnd, newEnd, after.length);
  return head && tail && (added ? [tail, head] : [head, tail]);
}

function* prepareRecords<T>(previous: Records<T> | null, items: readonly T[], plan: Plan<T>,
  keyExtractor: ListProps<T>["keyExtractor"], keyIdentity: string | Function,
  measurementKey: string | number | undefined, scope: Scope | undefined): Generator<number, Records<T> | null> {
  try {
    if (isProxy?.(items) || Object.getPrototypeOf(items) !== Array.prototype) throw needsReact;
    const length = items.length;
    const unchangedScope = sameScope(previous?.scope, scope);
    if (previous && previous.items === items && previous.key === keyIdentity
      && previous.template === plan.template && previous.measurementKey === measurementKey
      && unchangedScope) return previous;
    const canPatch = previous && unchangedScope && typeof keyIdentity === "string" && previous.key === keyIdentity
      && previous.template === plan.template && previous.measurementKey === measurementKey;
    if (canPatch && previous.dense && plan.scope?.usesIndex === false) {
      const edges = shiftedEdges(previous.items, items);
      if (edges) {
        const patched = yield* projectSplices(previous, items, plan, keyExtractor, edges);
        if (patched !== undefined) return { ...patched, scope };
      }
    }
    const dense = isDenseArray?.(items) ?? false;
    if (canPatch) {
      if (previous.items.length === length) {
        const patched = yield* replaceInPlace(previous, items, plan, keyExtractor, dense);
        if (patched !== undefined) return { ...patched, scope };
      }
      if (dense && previous.dense) {
        const patched = yield* spliceInPlace(previous, items, plan, keyExtractor);
        if (patched !== undefined) return { ...patched, scope };
      }
    }
    const beforeData = previous?.data.toArray();
    const positions = previous?.template === plan.template && beforeData ? new Map<string, number>() : undefined;
    beforeData?.forEach((row, index) => positions?.set(row.key, index));
    const seen = new Set<string>();
    let unchanged = length === beforeData?.length;
    let reordered = !unchanged;
    const changes: NativeItem[] = [], indices: number[] = [];
    const data: NativeItem[] = [];
    for (let index = 0; index < length; index++) {
      const item = dense ? items[index] : listItem(items, index);
      if (!plainData(item)) throw needsReact;
      const key = typeof keyIdentity === "string" && previous?.key === keyIdentity && beforeData?.[index] && Object.is(previous.items[index], item)
        ? beforeData![index].key : keyExtractor(item, index);
      if (typeof key !== "string" || seen.has(key)) throw new Error("List keys must be unique strings");
      const beforeIndex = positions?.get(key);
      const before = beforeIndex === undefined ? undefined : beforeData![beforeIndex];
      const projected = previous && beforeIndex !== undefined && unchangedScope && Object.is(previous.items[beforeIndex], item)
        && (beforeIndex === index || plan.scope?.usesIndex === false)
        ? before!.values : nativeValue(plan.project(item, index), before?.values);
      const measurement = measurementKey ?? null;
      const record = before && before.values === projected && before.measurementKey === measurement
        ? before : { key, values: projected, measurementKey: measurement };
      seen.add(key);
      if (record !== beforeData?.[index]) {
        unchanged = false;
        if (record !== before) { changes.push(record); indices.push(index); }
        if (key !== beforeData?.[index]?.key) reordered = true;
      }
      data.push(record);
      if ((index + 1) % preparationStep === 0) yield preparationStep;
    }
    const projected = unchanged && previous ? previous.data : ListData.from(data);
    if (!unchanged && previous) {
      const splices = reordered && positions ? orderSplices(beforeData!, positions, data) : undefined;
      const kept = (_: unknown, at: number) => !splices || positions!.has(data[indices[at]].key);
      rememberListPatch(projected, { previous: previous.data, changes: changes.filter(kept), splices,
        ...(reordered && !splices ? { keys: data.map(row => row.key) } : { indices: indices.filter(kept) }) });
    }
    return { data: projected, keys: seen, template: plan.template, items, key: keyIdentity, measurementKey, scope, dense };
  } catch (error) {
    if (error !== needsReact) throw error;
    return null;
  }
}

function advancePreparation<T>(preparation: Preparation<T>, cooperative: boolean) {
  if (preparation.result) return preparation.result;
  if (preparation.error) throw preparation.error.value;
  const started = cooperative ? performance.now() : 0;
  let rows = 0;
  while (true) {
    let step;
    try {
      step = preparation.steps.next();
    } catch (error) {
      preparation.error = { value: error };
      throw error;
    }
    if (step.done) return preparation.result = { value: step.value };
    rows += step.value;
    // Identity-only sparse scans do not yield: a single replaced row stays synchronous.
    if (cooperative && (rows >= maximumPreparationRows
      || rows >= minimumPreparationRows && performance.now() - started >= preparationBudget)) return;
  }
}

export function nativeListPlan<T>(render: ListProps<T>["renderItem"]): Plan<T> | undefined {
  return plans.get(render) as Plan<T> | undefined;
}

export function CompiledList<T>({ plan, pagination, ...props }: ListProps<T> & { plan: Plan<T>; pagination: ListPagination }) {
  const { items, keyExtractor, gap = 47, followEnd, initialPosition, measurementKey } = props;
  if (!Number.isFinite(gap) || gap < 0) throw new Error("List gap must be finite and non-negative");
  const committed = useRef<Records<T> | null>(null);
  const committedRequest = useRef<Request<T> | null>(null);
  const committedPlan = useRef<Plan<T> | null>(null);
  const generation = useRef(0);
  const [prepared, setPrepared] = useState<Prepared<T> | null>(null);
  const request = useMemo<Request<T>>(() => {
    const keyIdentity = keys.get(keyExtractor) ?? keyExtractor;
    let scope: Scope | undefined;
    try {
      scope = captureScope(plan, items);
    } catch (error) {
      if (error !== needsReact) throw error;
      const preparation: Preparation<T> = { steps: (function* () { return null; })(), result: { value: null } };
      return { items, key: keyIdentity, plan, measurementKey, preparation, synchronous: preparation.result, eventPositions: new Map() };
    }
    const pending = committedRequest.current;
    if (pending && pending.items === items && pending.key === keyIdentity
      && pending.plan.template === plan.template && pending.measurementKey === measurementKey
      && sameScope(pending.scope, scope)) return pending;
    const previous = committed.current;
    const preparation: Preparation<T> = { steps: prepareRecords(previous, items, plan, keyExtractor, keyIdentity, measurementKey, scope) };
    // First population must exist when List's one-shot initialPosition effect scrolls its Screen.
    const cooperative = !!isProxy && !!scope && typeof keyIdentity === "string"
      && !!previous?.items.length && previous.template === plan.template && items.length >= cooperativeListSize;
    const synchronous = advancePreparation(preparation, cooperative);
    return { items, key: keyIdentity, plan, measurementKey, scope, preparation, synchronous, eventPositions: new Map() };
  }, [items, keyExtractor, plan, measurementKey]);
  const waits = scoped && !request.synchronous;
  const outcome = waits && prepared?.request === request && prepared.generation === generation.current ? prepared : undefined;
  let records = outcome?.status === "ready" ? outcome.value
    : waits ? committed.current : request.synchronous!.value;
  if (outcome?.status === "ready") {
    try {
      if (!capturesMatch(request, committedPlan.current)) records = null;
    } catch (error) {
      if (error !== needsReact) throw error;
      records = null;
    }
  }
  const preparing = waits && outcome?.status !== "ready";
  const targets = useMemo(() => {
    const targets = new Map<number, Record<string, (string | number)[]>>();
    const visit = (node: Template) => {
      const events: Record<string, (string | number)[]> = {};
      for (const [name, value] of Object.entries(node.props)) {
        if (name.startsWith("on") && typeof value === "object" && value !== null && "path" in value) {
          const path = value.path;
          if (Array.isArray(path) && path.every(part => typeof part === "string" || typeof part === "number")) events[name] = path.slice(1);
        }
      }
      targets.set(node.id, events);
      node.children.forEach(visit);
    };
    visit(plan.template);
    return targets;
  }, [plan.template]);
  const events = useRef<{
    items: readonly T[]; keyExtractor: ListProps<T>["keyExtractor"]; plan: Plan<T>;
    targets: typeof targets; positions: Map<string, number | undefined>;
  } | null>(null);
  useLayoutEffect(() => {
    if (scoped && records && records !== committed.current && records.keyChanges) {
      for (const key of records.keyChanges.removed) records.keys.delete(key);
      for (const key of records.keyChanges.added) records.keys.add(key);
    }
    committed.current = records;
    committedRequest.current = request;
    committedPlan.current = plan;
    events.current = { items, keyExtractor, plan, targets, positions: request.eventPositions };
    return () => {
      events.current = null;
      committedRequest.current = null;
      committedPlan.current = null;
    };
  });
  useLayoutEffect(() => {
    if (!scoped) return;
    const currentGeneration = ++generation.current;
    let timer: ReturnType<typeof setTimeout> | undefined;
    const current = () => generation.current === currentGeneration && committedRequest.current === request;
    const run = () => {
      if (!current()) return;
      try {
        const result = capturesMatch(request, committedPlan.current)
          ? advancePreparation(request.preparation, true) : { value: null };
        if (!current()) return;
        if (result) setPrepared({ request, generation: currentGeneration, status: "ready", value: result.value });
        else timer = setTimeout(run, 0);
      } catch (error) {
        if (!current()) return;
        setPrepared(error === needsReact
          ? { request, generation: currentGeneration, status: "ready", value: null }
          : { request, generation: currentGeneration, status: "error", error });
      }
    };
    if (!request.synchronous) timer = setTimeout(run, 0);
    return () => {
      generation.current++;
      if (timer !== undefined) clearTimeout(timer);
    };
  }, [request]);
  const paginationProps = useListPaginationEvents(pagination, preparing || !records,
    records?.data.length ?? 0, records?.data.at(0)?.key, records?.data.at(records.data.length - 1)?.key);
  if (outcome?.status === "error") throw outcome.error;
  if (!records) return createElement(ReactList<T>, { ...props, pagination });
  const nativeProps = {
    items: records.data, keyField: "key", template: records.template, gap, followEnd, initialEnd: initialPosition === "end",
    ...paginationProps,
    indexedRowEvents: true,
    onRowEvent(key: string, target: number, name: string, row: number, ...args: unknown[]) {
      const latest = events.current;
      const path = latest?.targets.get(target)?.[name];
      if (!latest || !path || isProxy?.(latest.items)) return;
      const matches = (index: number) => {
        const property = Object.getOwnPropertyDescriptor(latest.items, index);
        return !!property && "value" in property && plainData(property.value)
          && latest.keyExtractor(property.value, index) === key;
      };
      let index = latest.positions.get(key);
      if (!latest.positions.has(key)) {
        if (matches(row)) index = row;
        else {
          for (let candidate = 0; candidate < latest.items.length; candidate++) {
            if (matches(candidate)) { index = candidate; break; }
          }
        }
        latest.positions.set(key, index);
      }
      if (index === undefined) return;
      let callback: unknown;
      try {
        const item = listItem(latest.items, index);
        if (!plainData(item)) return;
        callback = latest.plan.project(item, index);
      } catch (error) {
        if (error === needsReact) return;
        throw error;
      }
      for (const part of path) {
        callback = callback != null && typeof callback === "object" ? Reflect.get(callback, part) : undefined;
      }
      if (typeof callback === "function") callback(...args);
    },
  };
  hostCodecs.NativeList = listCodec;
  return createElement("NativeList", nativeProps);
}

// The rows stay here, and cross as the changes to them.
const listCodec: HostCodec = {
  create({ id, type, props }) {
    if (props.items instanceof ListRows) {
      return { op: "create", id, type, props: bridgeProps({ ...props, items: props.items.toArray() }, type) };
    }
  },
  update({ id }, previous, props) {
    if (!(props.items instanceof ListRows && previous.items instanceof ListRows && previous.template === props.template)) return false;
    const { patch, changes, indices, reordered, afterRows } = props.items.changesSince(previous.items);
    const next = bridgeProps({ ...props, items: undefined, template: undefined }, "NativeList");
    const metadataChanged = Object.keys({ ...previous, ...props }).some(name =>
      name !== "items" && name !== "template" && !Object.is(bridgeValue(previous[name]), bridgeValue(props[name])));
    const splices = patch?.splices;
    if (!changes.length && !reordered && !splices && !metadataChanged) return true;
    if (splices) {
      for (const itemSplice of splices) queue({ op: "update", id, props: { ...next, itemChanges: [], itemSplice } }, true);
      if (!changes.length) return true;
    }
    next.itemChanges = changes;
    if (reordered) next.itemKeys = patch?.keys ?? afterRows!.map(item => item.key);
    else if (indices.length) next.itemIndices = indices;
    queue({ op: "update", id, props: next }, true);
    return true;
  },
};

/** @internal Fixed native descriptions for Ink's own list components. */
export function nativeListTemplate(build: (
  node: (type: string, props: Record<string, unknown>, children?: NativeRowNode[]) => NativeRowNode,
  field: (...path: (string | number)[]) => unknown,
) => NativeRowNode): Template {
  let next = 1;
  return { id: 0, type: "Stack", props: { gap: 0, align: "stretch" }, children: [build(
    (type, props, children = []) => ({ id: next++, type, props, children }),
    (...path) => ({ $value: 0, path: ["values", 0, ...path] }),
  )] };
}
type NativeRowNode = { id: number; type: string; props: Record<string, unknown>; children: NativeRowNode[] };
