/** Matching of routes which take parameters. The file router imports this only for an app which has one. */
import { resolver, type Destination, type Params } from "./navigation";
import { comparePaths, matchPath, parameterNames } from "./route-path";

resolver.resolve = (routes: ReadonlySet<string>, destination: Destination) => {
  const target = typeof destination === "string" ? { path: destination, params: {} as Params } : destination;
  if (routes.has(target.path)) {
    const params: Params = { ...target.params };
    for (const name of parameterNames(target.path)) {
      const value = params[name];
      if ((typeof value !== "string" && typeof value !== "number") || String(value) === "") throw new Error(`Missing route parameter: ${name}`);
      params[name] = String(value);
    }
    return { path: target.path, params };
  }
  for (const pattern of [...routes.keys()].sort(comparePaths)) {
    const params = matchPath(pattern, target.path);
    if (params) return { path: pattern, params: { ...target.params, ...params } };
  }
  throw new Error(`Unknown route: ${target.path}`);
};
