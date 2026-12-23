/** React's element shape and the functions which make one. */
export type Props = Record<string, unknown>;
export type Element = { $$typeof: symbol; type: any; key: string | null; props: Props };

export const ELEMENT = Symbol.for("react.transitional.element");
export const Fragment = Symbol.for("react.fragment") as any;
export const StrictMode = Fragment;
export const Profiler = Fragment;

function element(type: any, key: unknown, props: Props): Element {
  return { $$typeof: ELEMENT, type, key: key === undefined ? null : "" + key, props };
}

// React 19 keeps `defaultProps` for classes alone.
function defaults(type: any, props: Props) {
  if (typeof type === "function" && type.defaultProps) {
    for (const name in type.defaultProps) if (props[name] === undefined) props[name] = type.defaultProps[name];
  }
}

export function jsx(type: any, incoming: Props | null, key?: unknown): Element {
  let props = incoming ?? {};
  if (props.key !== undefined) {
    const { key: spread, ...rest } = props;
    if (key === undefined) key = spread;
    props = rest;
  }
  defaults(type, props);
  return element(type, key, props);
}

export function createElement(type: any, config?: Props | null, ...children: unknown[]): Element {
  const props: Props = {};
  let key: unknown;
  for (const name in config) {
    if (name === "key") key = config[name];
    else if (name !== "__self" && name !== "__source") props[name] = config[name];
  }
  if (children.length) props.children = children.length === 1 ? children[0] : children;
  defaults(type, props);
  return element(type, key, props);
}

export function isValidElement(value: unknown): value is Element {
  return value !== null && typeof value === "object" && (value as Element).$$typeof === ELEMENT;
}

export function cloneElement(source: Element, config?: Props | null, ...children: unknown[]): Element {
  const props: Props = { ...source.props };
  let key: unknown = source.key ?? undefined;
  for (const name in config) {
    if (name === "key") {
      if (config[name] !== undefined) key = config[name];
    } else if (name !== "__self" && name !== "__source") props[name] = config[name];
  }
  if (children.length) props.children = children.length === 1 ? children[0] : children;
  return element(source.type, key, props);
}

export function createRef<T>(): { current: T | null } {
  return { current: null };
}
