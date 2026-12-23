/** `Children`, with React's keys. */
import { cloneElement, isValidElement, ELEMENT } from "./element";

function escape(key: string) {
  return "$" + key.replaceAll("=", "=0").replaceAll(":", "=2");
}

function walk(child: any, result: unknown[], prefix: string, name: string, callback: (child: unknown) => unknown): void {
  if (child !== null && typeof child === "object" && child.$$typeof !== ELEMENT && typeof child[Symbol.iterator] === "function") {
    let index = 0;
    for (const item of child) walk(item, result, prefix, (name || ".") + (name ? ":" : "") + segment(item, index++), callback);
    return;
  }
  if (typeof child === "boolean" || child === undefined) child = null;
  const mapped = callback(child);
  const own = name || "." + segment(child, 0);
  if (Array.isArray(mapped)) {
    const nested = escapeSlashes(own) + "/";
    for (let i = 0; i < mapped.length; i++) walk(mapped[i], result, nested, "", value => value);
    return;
  }
  if (mapped === null || mapped === undefined) return;
  if (!isValidElement(mapped)) return void result.push(mapped);
  const key = mapped.key !== null && (!isValidElement(child) || child.key !== mapped.key) ? escapeSlashes(mapped.key) + "/" : "";
  result.push(cloneElement(mapped, { key: prefix + key + own }));
}
function segment(child: unknown, index: number) {
  return isValidElement(child) && child.key !== null ? escape(child.key) : index.toString(36);
}
function escapeSlashes(key: string) {
  return key.split("/").join("//");
}

function map(children: unknown, callback: (child: any, index: number) => unknown, context?: unknown): any {
  if (children === null || children === undefined) return children;
  const result: unknown[] = [];
  let count = 0;
  walk(children, result, "", "", child => callback.call(context, child, count++));
  return result;
}

export const Children = {
  map,
  forEach(children: unknown, callback: (child: any, index: number) => void, context?: unknown) {
    map(children, (child, index) => { callback.call(context, child, index); });
  },
  count(children: unknown): number {
    let count = 0;
    map(children, () => { count++; });
    return count;
  },
  toArray(children: unknown): any[] {
    return map(children, child => child) ?? [];
  },
  only(children: unknown) {
    if (!isValidElement(children)) throw new Error("React.Children.only expected to receive a single React element child.");
    return children;
  },
};
