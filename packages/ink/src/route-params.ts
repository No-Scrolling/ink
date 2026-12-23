import { createContext, createElement, useContext } from "./react";
import { provide, type Params } from "./navigation";
import { parameterNames, type PathParams } from "./route-path";

// A PURE call, so that a program which never reads parameters drops the context and its provider.
function createRouteContext() {
  const context = createContext<Params | undefined>(undefined);
  provide.params = (params, child) => createElement(context.Provider, { value: params }, child);
  return context;
}
const RouteContext = /* @__PURE__ */ createRouteContext();

export function useRouteParams<Path extends string>(path: Path): PathParams<Path>;
export function useRouteParams(): Readonly<Partial<Params>>;
export function useRouteParams<T extends object>(decode: (value: unknown) => T): T;
export function useRouteParams(decode?: string | ((value: unknown) => object)): object {
  const params = useContext(RouteContext);
  if (!params) throw new Error("useRouteParams must be used inside a page");
  if (typeof decode === "function") return decode(params);
  if (typeof decode === "string") {
    for (const name of parameterNames(decode)) {
      if (typeof params[name] !== "string" || !params[name]) throw new Error(`Missing route parameter: ${name}`);
    }
  }
  return params;
}
