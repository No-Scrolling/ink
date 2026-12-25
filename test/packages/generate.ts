// Turns published Vitest files into modules that an app can bundle. A file registers its tests
// when required.
import { mkdir, readdir, rm } from "node:fs/promises";
import { dirname, relative, resolve } from "node:path";

const root = import.meta.dirname;
const output = resolve(root, ".generated/zod");
// These need Node, a schema validator for Node, or Vitest's module registry.
const nodeOnly = /from "(node:|@seriousme|@web-std|recheck)|vi\.resetModules/;

await rm(output, { recursive: true, force: true });
await mkdir(output, { recursive: true });
const files: [string, string][] = [];
for (const [group, directory] of [["v3", "v3/tests"], ["classic", "v4/classic/tests"], ["mini", "v4/mini/tests"]]) {
  const source = resolve(root, "node_modules/zod/src", directory);
  for (const file of (await readdir(source)).filter((name) => name.endsWith(".test.ts")).sort()) {
    const code = await Bun.file(resolve(source, file)).text();
    if (nodeOnly.test(code)) continue;
    const name = `${group}/${file.slice(0, -".test.ts".length)}`;
    const target = resolve(output, `${name.replace("/", "_")}.js`);
    const javascript = new Bun.Transpiler({ loader: "ts" }).transformSync(code)
      .replace(/(from\s+|import\()"([^"]+)"/g, (match, keyword, specifier) => {
        if (specifier === "vitest") return `${keyword}"${relative(dirname(target), resolve(root, "vitest.js"))}"`;
        if (!specifier.startsWith(".")) return match;
        const path = resolve(source, specifier).replace(/\.js$/, ".ts");
        return `${keyword}"${relative(dirname(target), path)}"`;
      });
    await Bun.write(target, javascript);
    files.push([name, `./${name.replace("/", "_")}.js`]);
  }
}
await Bun.write(resolve(output, "index.js"), [
  `export { tests } from "../../vitest.js";`,
  `export const files = [`,
  ...files.map(([name, path]) => `  [${JSON.stringify(name)}, () => require(${JSON.stringify(path)})],`),
  `];`,
  "",
].join("\n"));
