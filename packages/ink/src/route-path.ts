export type PathParams<Path extends string> =
  Path extends `${string}[${infer Name}]${infer Rest}`
    ? { [Key in Name | keyof PathParams<Rest>]: string }
    : Record<never, never>;

// Scanned by hand: a regular expression would add the engine to every compiled app.
function isName(text: string) {
  for (let index = 0; index < text.length; index++) {
    const code = text.charCodeAt(index);
    const letter = code === 95 || (code | 32) >= 97 && (code | 32) <= 122;
    if (!letter && (index === 0 || code < 48 || code > 57)) return false;
  }
  return text !== "";
}

export function parameterNames(path: string): string[] {
  return path.split("[").slice(1).flatMap(part => {
    const name = part.slice(0, part.indexOf("]"));
    return part.includes("]") && isName(name) ? [name] : [];
  });
}

export function matchPath(pattern: string, path: string): Record<string, string> | undefined {
  const expected = pattern.split("/");
  const actual = path.split("/");
  if (expected.length !== actual.length) return;
  const params: Record<string, string> = {};
  for (let index = 0; index < expected.length; index++) {
    const segment = expected[index];
    const name = segment.startsWith("[") && segment.endsWith("]") ? segment.slice(1, -1) : "";
    if (isName(name)) {
      if (!actual[index]) return;
      try {
        Object.defineProperty(params, name, {
          value: decodeURIComponent(actual[index]), enumerable: true, writable: true, configurable: true,
        });
      } catch { return; }
    } else if (expected[index] !== actual[index]) return;
  }
  return params;
}

// Compare each segment so a static name wins over a parameter at the same depth.
export function comparePaths(left: string, right: string): number {
  const a = left.split("/");
  const b = right.split("/");
  for (let index = 0; index < Math.min(a.length, b.length); index++) {
    const difference = Number(a[index].startsWith("[")) - Number(b[index].startsWith("["));
    if (difference) return difference;
  }
  // Routes which can match the same path differ only in ASCII parameter names. Code units
  // give those one order, where localeCompare's depends on the locale.
  return left < right ? -1 : left > right ? 1 : 0;
}
