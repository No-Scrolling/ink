import { basename, dirname, resolve, relative, extname } from "node:path";
import { realpath, rm } from "node:fs/promises";
import { isBuiltin } from "node:module";
import { parseEnv } from "node:util";
import { compileDataViews } from "./data-views.js";
import { compileNativeLists } from "./native-lists.js";
import { webEntry } from "./web-usage.js";
import { allFormats, codeFormats } from "./code-formats.js";
import { shippedCode } from "./shipped.js";
import { callsOf, namesIn } from "./native-calls.js";
import { absentModule, describe, importLines, mark, missing, nameLines, unmark, webNames } from "./missing.js";
import { codeAndMap, joinedLines, keptLines, linesOf, originalLines } from "./sources.js";
import elementGroups from "./elements.json";
const [root, entry, output, profile = "release", target] = Bun.argv.slice(2);
const started = Date.now();
const development = profile === "development";
// Links the entries of a release, which already have a bundle each, into what one program compiles.
// `entry` is then JSON naming each entry's file, and `output` a directory.
const linking = profile === "program" || profile === "bundles";
const native = profile === "native" || linking;

// What is wrong with the app, by file and line where they are known. A build carries on after most of it, to name it all.
const problems = [];
const shown = path => path.match(/^.*\/(node_modules\/.*)$/)?.[1] ?? (path.startsWith(root + "/") ? relative(root, path) : path);
const place = (path, line) => line ? `${shown(path)}:${line}: ` : "";
/** Ends the build. `javascript.rs` takes this status to mean that every message is for whoever writes the app. */
function stop(...messages) {
  for (const message of new Set(messages)) console.error(`error: ${message}`);
  process.exit(3);
}

const appMetadata = Bun.file(resolve(dirname(output), "app.js.metadata.json"));
const sharedWorkerWeb = output.endsWith("/worker.js") && await appMetadata.exists()
  && (await appMetadata.json()).assets.some(asset => asset.name === "ink-web.js");
// A program compiled to machine code cannot load script, so it carries the web runtime itself.
const splitWeb = !development && !native && process.env.INK_SPLIT_WEB !== "0"
  && (output.endsWith("/app.js") || sharedWorkerWeb);
const inputs = new Set();
const environment = {};
for (const name of [".env", ".env.local"]) {
  const path = resolve(root, name);
  if (await Bun.file(path).exists()) {
    inputs.add(path);
    Object.assign(environment, parseEnv(await Bun.file(path).text()));
  }
}
Object.assign(environment, process.env);
const publicEnvironment = Object.fromEntries(Object.entries(environment).filter(([key]) => key.startsWith("INK_PUBLIC_")));
const capabilities = new Set();
// What native calls of the program ask for, which counts if any part of the app offers it.
const asked = new Set();
const offered = new Set();
const moduleFormats = new Map();
const moduleCapabilities = new Map();
// Which of its package's capabilities each native call needs, by the path of the module which makes it.
const moduleCalls = new Map();
// What the elements of the host need, by their type.
const elementCapabilities = {
  Canvas: ["ui-canvas"], CanvasIcon: ["ui-canvas"], CanvasPath: ["ui-canvas"], CanvasRectangle: ["ui-canvas"], CanvasText: ["ui-canvas"],
  List: ["ui-lists"], NativeList: ["ui-lists"], MediaGridRow: ["ui-lists"], MediaCell: ["ui-lists", "image", "network"],
  PlayingScreen: ["ui-playing", "image", "network"], PlayingTransport: ["ui-playing"], PlayingLabel: ["ui-playing"],
  PlayingLayout: ["ui-playing"], PlayingProgress: ["ui-playing"],
  MessageContent: ["ui-messages", "image", "network"], Message: ["ui-messages"], MessageQuote: ["ui-messages"], ConversationComposer: ["ui-messages"],
  CameraPreview: ["camera-permission"], VideoView: ["video"], MapView: ["maps"], TextInput: ["text-input"],
  Image: ["image", "network"], Avatar: ["image", "network"], RowContent: ["image", "network"],
};
// `props` are the names of the properties which the element can have, if they are known.
function capabilitiesOf(type, packageName, props) {
  if ((type === "PlayingLayout" || type === "PlayingProgress") && packageName === "@ink/video") return [];
  if (type === "RowContent" && props && !props.has("image")) return [];
  return Object.hasOwn(elementCapabilities, type) ? elementCapabilities[type] : [];
}
// What an element of a type that is not known can need.
const everyElement = ["every-element", "ui-canvas", "ui-lists", "ui-playing", "ui-messages", "image", "network", "text-input"];
const inspectedNativeModules = new Set();
// What modules use that Ink does not have, but that nothing else refuses before the app runs. Something of React fails by name as
// any import does, but as a property it would only be undefined.
const unsupported = new Map();
const reactExports = async file => new Set(new Bun.Transpiler({ loader: "ts" }).scan(await Bun.file(resolve(frameworkDirectory, file)).text()).exports);
// Modules which make elements of types that are not written there.
const makersOfAny = new Set();
// What modules import that does nothing in Ink.
const notes = [];
const assets = new Map();
const icons = new Map();
const svgIcons = new Map();
const svgReferences = new Map();
const declarations = new Map();
const inspectedPackages = new Map();
const shared = new Map();
const components = new Set();
const persistentModules = new Map();
const sourceMaps = new Map();
const bundleDirectory = await realpath(process.cwd());
const ts = await import(Bun.resolveSync("typescript", root));
const iconPath = await realpath(Bun.resolveSync("ink/icons", root));
ts.getParsedCommandLineOfConfigFile(resolve(root, "tsconfig.json"), {}, {
  ...ts.sys,
  readFile(path) {
    const contents = ts.sys.readFile(path);
    if (contents !== undefined) inputs.add(resolve(path));
    return contents;
  },
  onUnRecoverableConfigFileDiagnostic(diagnostic) {
    stop(ts.flattenDiagnosticMessageText(diagnostic.messageText, "\n"));
  },
});
for (let directory = root; ; directory = dirname(directory)) {
  for (const name of ["bun.lock", "bun.lockb", "package-lock.json", "pnpm-lock.yaml", "yarn.lock"]) {
    const path = resolve(directory, name);
    if (await Bun.file(path).exists()) inputs.add(await realpath(path));
  }
  if (dirname(directory) === directory) break;
}
const projectManifest = await Bun.file(resolve(root, "package.json")).json();
const inkDependency = projectManifest.dependencies?.ink;
let selectedSdk;
if (!process.env.INK_RELEASE_ROOT && inkDependency?.startsWith("file:")) {
  selectedSdk = dirname(dirname(await realpath(resolve(root, inkDependency.slice(5)))));
} else if (inkDependency?.startsWith("workspace:")) {
  for (let directory = root; ; directory = dirname(directory)) {
    if (await Bun.file(resolve(directory, "sdk.json")).exists()) { selectedSdk = directory; break; }
    if (dirname(directory) === directory) break;
  }
}
const frameworkEntry = Bun.resolveSync("ink", root);
if (selectedSdk) {
  const installedEntry = await realpath(frameworkEntry);
  if (installedEntry !== await realpath(resolve(selectedSdk, "packages/ink/src/index.ts"))) {
    stop("Installed ink differs from the SDK selected in package.json; update Ink file: dependencies and overrides, then run bun install");
  }
}
const frameworkDirectory = dirname(frameworkEntry);
let dataViewsAvailable = false;
try {
  Bun.resolveSync("ink/internal/data", root);
  dataViewsAvailable = true;
} catch {
  // Older SDKs do not export the internal helpers.
}
const toolingDirectory = process.env.INK_RELEASE_ROOT ?? frameworkDirectory;
const oxc = await import(Bun.resolveSync("oxc-transform-react", toolingDirectory));
const parser = development ? await import(Bun.resolveSync("oxc-parser", toolingDirectory)) : null;
let networkEntry;
const remapping = development ? (await import(Bun.resolveSync("@jridgewell/remapping", toolingDirectory))).default : null;

const compiledModules = new Map();
const mixedExportsByPath = new Map();
const pendingConversions = new Map();
const convertedModules = new Map();
let discovering = development;
const deferredDecoders = new Map();
let deferHtmlDecodeTree = target === "web-export" && !development;
/** The name by which apps import a package of Ink, which is published under another. */
const importName = name => name === "ink-framework" ? "ink" : name?.replace(/^ink-framework-/, "@ink/");
async function inspect(path) {
  path = await realpath(path);
  if (inspectedPackages.has(path)) return inspectedPackages.get(path);
  inputs.add(path);
  let directory = dirname(path);
  while (true) {
    const metadataPath = resolve(directory, "package.json");
    if (await Bun.file(metadataPath).exists()) {
      inputs.add(metadataPath);
      if (!declarations.has(directory)) {
        const pkg = await Bun.file(metadataPath).json();
        if (selectedSdk && (pkg.name === "ink" || pkg.name?.startsWith("@ink/"))) {
          const expectedPackage = resolve(selectedSdk, "packages", pkg.name === "ink" ? "ink" : pkg.name.slice(5), "package.json");
          if (!await Bun.file(expectedPackage).exists() || await realpath(metadataPath) !== await realpath(expectedPackage)) {
            throw new Error(`Installed ${pkg.name} differs from the selected SDK; run ink add ${pkg.name} to relink its dependencies`);
          }
        }
        const declarationPath = resolve(directory, "ink-native.json");
        let declaration;
        if (await Bun.file(declarationPath).exists()) {
          inputs.add(declarationPath);
          declaration = await Bun.file(declarationPath).json();
          if (declaration.version !== 1 || !declaration.modules || typeof declaration.modules !== "object" || Array.isArray(declaration.modules) || Object.values(declaration.modules).some(names => !Array.isArray(names) || names.some(name => typeof name !== "string")) || declaration.calls && !namesIn(declaration.calls)) throw new Error(`Unsupported native requirements declaration: ${declarationPath}`);
        } else if (pkg.name === "ink" || pkg.name?.startsWith("@ink/") || pkg.name === "ink-framework" || pkg.name?.startsWith("ink-framework-")) {
          throw new Error(`Package ${pkg.name} is missing ink-native.json; reinstall a compatible Ink package or declare its native requirements.`);
        }
        declarations.set(directory, { pkg, declaration });
      }
      const { pkg, declaration } = declarations.get(directory);
      const packageName = importName(pkg.name);
      if (declaration) {
        const module = relative(directory, path).replaceAll("\\", "/");
        const names = [...(declaration.modules["*"] ?? []), ...(declaration.modules[module] ?? [])];
        moduleCapabilities.set(path, [...new Set([...(moduleCapabilities.get(path) ?? []), ...names])]);
        if (development) for (const name of names) capabilities.add(name);
      }
      if (packageName === "@ink/network" && path === resolve(directory, "src/index.ts")) networkEntry = path;
      if (declaration?.calls) moduleCalls.set(path, declaration.calls);
      inspectedPackages.set(path, packageName);
      return packageName;
    }
    const parent = dirname(directory);
    if (parent === directory) return;
    directory = parent;
  }
}
// React Compiler in Oxc 0.149 takes a BigInt literal in a component or hook for `undefined`, without an error.
function callForBigInts(path, contents) {
  if (!/\dn\b/i.test(contents)) return contents;
  const source = ts.createSourceFile(path, contents, ts.ScriptTarget.Latest, true);
  const literals = [];
  function visit(node) {
    if (ts.isTypeNode(node) && !ts.isExpressionWithTypeArguments(node)) return;
    // The name of a property is text already.
    if (ts.isBigIntLiteral(node) && node.parent.name !== node) literals.push(node);
    ts.forEachChild(node, visit);
  }
  visit(source);
  for (const node of literals.reverse()) {
    contents = `${contents.slice(0, node.getStart())}BigInt("${node.text.slice(0, -1)}")${contents.slice(node.end)}`;
  }
  return contents;
}
async function addAsset(path) {
  inputs.add(await realpath(path));
  const bytes = await Bun.file(path).bytes();
  const name = `${new Bun.CryptoHasher("sha256").update(bytes).digest("hex")}${extname(path).toLowerCase()}`;
  assets.set(name, path);
  return `${/\.(?:mp3|mp4|mov|webm)$/i.test(path) ? "asset:///" : "asset://"}ink-assets/${name}`;
}
async function svgReference(path) {
  path = await realpath(path);
  if (svgReferences.has(path)) return svgReferences.get(path);
  inputs.add(path);
  const bytes = await Bun.file(path).bytes();
  const name = `svg_${new Bun.CryptoHasher("sha256").update(bytes).digest("hex")}`;
  const reference = `outlined:${name}`;
  svgIcons.set(name, path);
  svgReferences.set(path, reference);
  return reference;
}
/** What the package of a module replaces for browsers. */
async function browserOf(path) {
  await inspect(path);
  let directory = dirname(await realpath(path));
  while (!declarations.has(directory) && dirname(directory) !== directory) directory = dirname(directory);
  const browser = declarations.get(directory)?.pkg.browser;
  return typeof browser === "object" && browser ? browser : {};
}
const isOwn = path => path.startsWith(root + "/") && !path.includes("/node_modules/");
function unresolved(path) {
  if (/^[./]/.test(path)) return `Cannot find ${path}`;
  const [name] = /^(?:@[^/]+\/)?[^/]+/.exec(path) ?? [path];
  return `Cannot find ${path}; run \`${name.startsWith("@ink/") ? "ink" : "bun"} add ${name}\` if ${name} is not installed`;
}
/** Ends the build if it failed, or if what it found on the way means that the app cannot run. */
function check(result) {
  if (result.success && !problems.length) return;
  stop(...problems, ...result.logs.filter(log => log.level === "error").map(({ message, position }) => {
    const [, path] = /^Could not resolve: "(.+?)"/.exec(message) ?? [];
    return `${place(position?.file ?? "", position?.line)}${path ? unresolved(path) : message}`;
  }));
}
function buildOptions(bootstrap = false) { return {
  throw: false,
  // A worker is what packages call a place with neither Node.js nor a page.
  entrypoints: [entry], target: "browser", conditions: ["worker"], format: development && !bootstrap ? "cjs" : "iife", minify: !development,
  // Bun names this without making it for a package that only asks whether there is a `require`.
  banner: development || native ? undefined : "var __require;",
  sourcemap: development || native ? "external" : "none",
  metafile: true,
  define: { self: "globalThis", "process.env.NODE_ENV": JSON.stringify(development ? "development" : "production"), "import.meta.env": JSON.stringify(publicEnvironment), "import.meta": JSON.stringify({ env: publicEnvironment }), ...Object.fromEntries(Object.entries(publicEnvironment).map(([name, value]) => [`process.env.${name}`, JSON.stringify(value)])), ...process.env.INK_APP && { "globalThis.__INK_APP__": process.env.INK_APP } },
  plugins: [{ name: "ink-resolved-inputs", setup(build) {
    build.onLoad({ filter: /\.svg$/i }, async ({ path }) => {
      return { contents: `export default ${JSON.stringify(await svgReference(path))}`, loader: "js" };
    });
    build.onLoad({ filter: /\.(?:png|jpe?g|gif|webp|mp3|mp4|mov|webm|db)$/i }, async ({ path }) => ({ contents: `export default ${JSON.stringify(await addAsset(path))}`, loader: "js" }));
    build.onLoad({ filter: /.*/, namespace: "ink-absent" }, ({ path }) => {
      const [name, thrown] = path.split("?"), value = native && !linking ? mark(name) : "{}";
      return { contents: `module.exports = ${value};\n${thrown === undefined ? "" : `throw new Error(${JSON.stringify(`Ink has no ${name}`)});`}`, loader: "js" };
    });
    build.onLoad({ filter: /.*/, namespace: "ink-nothing" }, () => ({ contents: "", loader: "js" }));
    build.onResolve({ filter: /.*/ }, async ({ path, importer, kind }) => {
      if (/\.(?:css|less|s[ac]ss)$/.test(path)) {
        const lines = importLines(ts, importer, await Bun.file(importer).text(), name => name === path);
        notes.push({ own: isOwn(importer), path: importer, text: `${place(importer, lines[0])}Ink has no style sheets, so ${path} does nothing; use the properties of Ink's components` });
        return { path, namespace: "ink-nothing" };
      }
      const absent = isBuiltin(path) && !importer.startsWith("/bun-vfs") && absentModule(path);
      // A package can say that it does without the module in a browser, which Bun reads itself.
      if (absent && !Object.hasOwn(await browserOf(importer), path)) {
        // Bun has an empty module for `fs`, and others make `require` throw.
        return { path: absent.startsWith("fs") || kind === "import-statement" ? absent : `${absent}?`, namespace: "ink-absent" };
      }
      const aliases = {
        react: resolve(frameworkDirectory, "react-compat.ts"),
        "react-dom": resolve(frameworkDirectory, "react-dom.ts"),
        "react/jsx-runtime": resolve(frameworkDirectory, "jsx-runtime.ts"),
        "react/jsx-dev-runtime": resolve(frameworkDirectory, "jsx-runtime.ts"),
        "react/compiler-runtime": resolve(frameworkDirectory, "compiler-runtime.ts"),
      };
      // Bun resolves other packages for the browser, as `resolveSync` does not.
      if (!development && !(path in aliases) && !/^(?:[./]|(?:react|ink|@ink)(?:\/|$))/.test(path)) return;
      const target = aliases[path] ?? path;
      let found;
      try {
        found = Bun.resolveSync(target, path in aliases ? frameworkDirectory : /^(?:react|ink)(?:\/|$)/.test(path) ? root : importer ? dirname(importer) : root);
      } catch (error) {
        // A package may try to load something and do without it, which Bun allows for.
        if (!importer || !isOwn(importer) && kind !== "import-statement") return;
        const lines = importLines(ts, importer, await Bun.file(importer).text(), name => name === path);
        problems.push(`${place(importer, lines[0])}${unresolved(path)}`);
        return { path, namespace: "ink-nothing" };
      }
      // Node's modules have no file. Bun supplies its browser versions.
      if (isBuiltin(found)) return;
      const resolved = await realpath(found);
      const name = await inspect(resolved);
      if (development && !bootstrap && importer && (name === "ink" || name === "react" || name?.startsWith("@ink/") || resolved.includes("/node_modules/"))) {
        shared.set(path, resolved);
        shared.set(resolved, resolved);
        return { path: resolved, external: true };
      }
      return { path: resolved };
    });
    build.onLoad({ filter: /\.[cm]?[jt]sx?$/ }, async ({ path }) => {
      const packageName = await inspect(path);
      if (path === iconPath) return { contents: await Bun.file(path).text(), loader: "ts" };
      const extension = extname(path).slice(1);
      let contents = await Bun.file(path).text();
      if (packageName === "linkify-it") contents = contents.replace("tlds: unpackTlds(),", "tlds: /* @__PURE__ */ unpackTlds(),");
      if (deferHtmlDecodeTree && path.endsWith("/node_modules/entities/dist/esm/decode.js")) {
        const initializer = "const htmlDecoder = /* #__PURE__ */ getDecoder(htmlDecodeTree);";
        if (contents.includes(initializer)) {
          const table = resolve(dirname(path), "generated/decode-data-html.js");
          const name = new Bun.CryptoHasher("sha256").update(await Bun.file(table).bytes()).digest("hex") + ".js";
          deferredDecoders.set(path, { table, name });
          contents = contents.replace(initializer, `let decodeHtml;
function htmlDecoder(...args) {
  return (decodeHtml ??= getDecoder(globalThis.__inkLoadAsset(${JSON.stringify(name)})))(...args);
}`);
        }
      }
      if (!inspectedNativeModules.has(path)) {
        inspectedNativeModules.add(path);
        const source = ts.createSourceFile(path, contents, ts.ScriptTarget.Latest, true);
        const requirements = new Set(moduleCapabilities.get(path) ?? []);
        // Local names bound to defineConnection, including aliased imports. Imports are hoisted,
        // so collect them before visiting calls.
        const connectionFactories = new Set(["defineConnection"]);
        const reactFiles = { react: "react-compat.ts", "react-dom": "react-dom.ts" }, reactNames = new Map();
        for (const statement of source.statements) {
          const bindings = ts.isImportDeclaration(statement) ? statement.importClause?.namedBindings : undefined;
          if (bindings && ts.isNamedImports(bindings)) for (const element of bindings.elements) {
            if ((element.propertyName ?? element.name).text === "defineConnection") connectionFactories.add(element.name.text);
          }
          const from = ts.isImportDeclaration(statement) && Object.hasOwn(reactFiles, statement.moduleSpecifier.text) ? statement.moduleSpecifier.text : undefined;
          if (from) for (const name of [statement.importClause?.name, bindings && ts.isNamespaceImport(bindings) && bindings.name]) {
            if (name) reactNames.set(name.text, { from, exports: await reactExports(reactFiles[from]) });
          }
        }
        const own = isOwn(path);
        const refuse = (node, text) => {
          const { line } = source.getLineAndCharacterOfPosition(node.getStart());
          unsupported.set(path, [...unsupported.get(path) ?? [], { own, text: `${place(path, line + 1)}${text}` }]);
        };
        function visit(node) {
          if (ts.isPropertyAccessExpression(node) && ts.isIdentifier(node.expression) && !ts.isPartOfTypeNode(node)) {
            const react = reactNames.get(node.expression.text), name = node.name.text;
            if (react && !react.exports.has(name) && !(name in Object.prototype)) {
              refuse(node, `Ink does not have \`${name}\` from "${react.from}"`);
            }
          }
          // TypeScript allows the elements of a page, which come with React's types.
          if (ts.isJsxOpeningLikeElement(node) && ts.isIdentifier(node.tagName) && /^[a-z]/.test(node.tagName.text)) refuse(node, `Ink has no <${node.tagName.text}> element; use the components of "ink"`);
          if (own && (ts.isAwaitExpression(node) || ts.isForOfStatement(node) && node.awaitModifier) && !ts.findAncestor(node, ts.isFunctionLike)) refuse(node, "`await` works only inside an async function");
          // The web shim installs all globals lazily. Only consumers need the
          // optional socket transport; inspecting the shim itself would retain it.
          if (packageName !== "@ink/network" && packageName !== "ink" && ts.isIdentifier(node)) {
            if (node.text === "WebSocket") requirements.add("web-sockets");
            if (node.text === "globalThis") {
              const parent = node.parent;
              const staticProperty = ts.isPropertyAccessExpression(parent) && parent.expression === node;
              const staticElement = ts.isElementAccessExpression(parent) && parent.expression === node && ts.isStringLiteral(parent.argumentExpression);
              if ((staticElement && parent.argumentExpression.text === "WebSocket") ||
                  (!staticProperty && !staticElement && !ts.isTypeOfExpression(parent))) requirements.add("web-sockets");
            }
          }
          if (ts.isCallExpression(node)) {
            const callee = node.expression;
            const name = ts.isPropertyAccessExpression(callee) ? callee.name.text : ts.isIdentifier(callee) ? callee.text : "";
            // A connection with a `foreground` notification needs the foreground service and its
            // permissions. Definitions that are not plain object literals keep the service available.
            if (connectionFactories.has(name) && packageName !== "@ink/network") {
              const definition = node.arguments[0];
              const literal = definition && ts.isObjectLiteralExpression(definition)
                && definition.properties.every(property => !ts.isSpreadAssignment(property));
              const key = name => ts.isComputedPropertyName(name)
                ? (ts.isStringLiteralLike(name.expression) ? name.expression.text : null)
                : ts.isIdentifier(name) || ts.isStringLiteral(name) ? name.text : undefined;
              // An unresolved computed key could be `foreground`, so it keeps the service.
              if (!literal || definition.properties.some(property => property.name && [null, "foreground"].includes(key(property.name)))) {
                requirements.add("connections-foreground");
              }
            }
            if (["node", "createElement", "jsx", "jsxs"].includes(name) && node.arguments[0]) {
              const kind = node.arguments[0];
              if (ts.isStringLiteral(kind)) {
                // A compiled program is asked which elements it still makes.
                if (!native) for (const name of capabilitiesOf(kind.text, packageName)) requirements.add(name);
              } else if (!path.startsWith(frameworkDirectory + "/") && !path.includes("/.ink/")) {
                if (native) makersOfAny.add(path); else for (const name of everyElement) requirements.add(name);
              }
            }
          }
          ts.forEachChild(node, visit);
        }
        visit(source);
        moduleFormats.set(path, codeFormats(ts, source, packageName));
        moduleCapabilities.set(path, [...requirements]);
        if (development) for (const name of requirements) capabilities.add(name);
      }
      let compilerMap;
      const appSource = path.startsWith(root + "/") && !path.includes("/node_modules/") && !path.includes("/.ink/");
      if (dataViewsAvailable && appSource && !path.startsWith(frameworkDirectory + "/")
        && packageName !== "ink" && !packageName?.startsWith("@ink/")) {
        contents = compileDataViews(ts, path, contents);
      }
      contents = compileNativeLists(ts, path, contents);
      if (appSource) contents = callForBigInts(path, contents);
      const refresh = development && !bootstrap && !path.includes("/node_modules/");
      if (appSource || refresh) {
        const cacheKey = path + ":" + refresh;
        const compiled = compiledModules.get(cacheKey) ?? await oxc.transform(path, contents, {
          reactCompiler: appSource ? { target: "19" } : false,
          jsx: { runtime: "automatic", development, refresh }, sourcemap: development || native,
        });
        if (compiled.fatal || compiled.errors.length) {
          // The app's own text, which `contents` may no longer be, has the lines.
          const source = await Bun.file(path).text(), { errors } = await oxc.transform(path, source, { jsx: { runtime: "automatic" } });
          for (const { message, labels, helpMessage } of errors.length ? errors : compiled.errors) {
            const line = errors.length && labels[0] ? source.slice(0, labels[0].start).split("\n").length : 0;
            problems.push(`${line ? place(path, line) : `${shown(path)}: `}${message}${helpMessage ? ` ${helpMessage}` : ""}`);
          }
          return { contents: "", loader: "js" };
        }
        compiledModules.set(cacheKey, compiled);
        contents = compiled.code;
        compilerMap = compiled.map;
        if (native) sourceMaps.set(path, compiled.map);
      }
      if (!development && path === networkEntry) {
        contents = 'import * as native from "ink/native";\nlet web;\nfunction loadWeb() { if (!web) { ' + (splitWeb ? '__inkLoadWeb(); ' : '') + 'web = globalThis.__inkWebFactory(native); delete globalThis.__inkWebFactory; } return web; }\n' + contents.replace('require("./web-globals")[name]', 'loadWeb()[name]');
      }
      if (refresh) {
        let mixedExports = mixedExportsByPath.get(path);
        if (mixedExports === undefined) {
          const parsed = parser.parseSync(path, contents, { lang: "js" });
          if (parsed.errors.length) throw new Error(`Could not analyse ${path}: ${JSON.stringify(parsed.errors)}`);
          mixedExports = parsed.program.body.some(node => {
            if (node.type === "ExportAllDeclaration") return true;
            if (node.type !== "ExportNamedDeclaration") return false;
            if (node.specifiers.length) return true;
            const declaration = node.declaration;
            if (declaration?.type === "FunctionDeclaration") return !/^[A-Z]/.test(declaration.id?.name ?? "");
            if (declaration?.type === "VariableDeclaration") return declaration.declarations.some(item => item.id.type !== "Identifier" || !/^[A-Z]/.test(item.id.name));
            return !!declaration;
          });
          mixedExportsByPath.set(path, mixedExports);
        }
        let transformed = { code: contents, map: compilerMap };
        let prefix = 'const $RefreshReg$ = (type, id) => globalThis.__inkFramework.refresh.register(type, ' + JSON.stringify(path + ' ') + ' + id);\nconst $RefreshSig$ = globalThis.__inkFramework.refresh.createSignatureFunctionForTransform;\n';
        let suffix = "";
        if (transformed.code.includes("$RefreshReg$(") && !mixedExports) {
          components.add(path);
        } else if (!path.includes("/.ink/")) {
          persistentModules.set(path, new Bun.CryptoHasher("sha256").update(contents).digest("hex"));
          if (discovering) {
            pendingConversions.set(path, transformed);
            return { contents: transformed.code, loader: "js" };
          }
          transformed = convertedModules.get(path);
          if (!transformed) throw new Error("Missing prepared module: " + path);
          const key = JSON.stringify(path);
          prefix = 'if (globalThis.__inkFramework.appModules[' + key + ']) { module.exports = globalThis.__inkFramework.appModules[' + key + ']; } else {\n' + prefix;
          suffix = '\nglobalThis.__inkFramework.appModules[' + key + '] = module.exports;\n}';
        }
        transformed = { ...transformed, map: structuredClone(transformed.map) };
        transformed.map.mappings = ";".repeat(prefix.split("\n").length - 1) + transformed.map.mappings;
        transformed.map.sources = [path];
        sourceMaps.set(path, transformed.map);
        contents = prefix + transformed.code + suffix;
      }
      return { contents, loader: extension === "tsx" || extension === "jsx" ? extension : ["ts", "mts", "cts"].includes(extension) ? "ts" : "js" };
    });
    build.onLoad({ filter: /\.json$/ }, async ({ path }) => {
      await inspect(path);
      return { contents: await Bun.file(path).text(), loader: "json" };
    });
  }}],
}; }

// Keeps the paths that head the code of each module, and the names of functions.
const readable = { whitespace: false, identifiers: false, syntax: true };

const crates = async file => resolve(process.env.INK_RELEASE_ROOT ?? resolve(await realpath(frameworkDirectory), "../../.."), "crates", file);
const nativeTools = async file => import(await crates(`ink-runtime/native/${file}`));

// The web APIs as a script, for the bundles which use `networkEntry`. With `whole`, all that `bundle`
// can name is left in and still a module, to find which names the web runtime reads.
async function webFactory(bundle, whole) {
  const webDirectory = dirname(networkEntry);
  const webGlobals = resolve(webDirectory, "web-globals.ts");
  // A shared web runtime serves two bundles, so only a compiled program leaves parts of it out.
  const { namesRead, runtimeNames } = native ? await nativeTools("members.ts") : {};
  const read = native ? namesRead(bundle) : undefined;
  const reached = native
    ? webEntry(ts, bundle, read, await Bun.file(webGlobals).text(), webDirectory)
    : undefined;
  const build = async (source, format, minify) => {
    const web = await Bun.build({
      entrypoints: [webGlobals],
      files: source === undefined ? {} : { [webGlobals]: source },
      target: "browser", format, minify,
      define: { "process.env.NODE_ENV": '"production"' },
      plugins: [{ name: "ink-web-shared-native", setup(build) {
        build.onResolve({ filter: /.*/ }, async ({ path, importer }) => {
          const resolved = await realpath(Bun.resolveSync(path, importer ? dirname(importer) : frameworkDirectory));
          await inspect(resolved);
          return resolved === resolve(frameworkDirectory, "native.ts")
            ? { path: resolved, namespace: "ink-native" } : { path: resolved };
        });
        build.onLoad({ filter: /.*/, namespace: "ink-native" }, () => ({
          contents: 'export const { NativeError, callNative, callNativeBytes, onNativeMessage } = inkNative;', loader: "js",
        }));
      } }],
    });
    if (!web.success) throw new AggregateError(web.logs, "Could not build web runtime");
    return web.outputs[0].text();
  };
  let code;
  if (!native) code = await build(undefined, "cjs", true);
  else {
    const source = await build(reached, "esm", readable);
    if (whole) return source;
    // A compiled program leaves out the members that neither the app nor the runtime reads.
    const { specialise } = await nativeTools("specialise.ts");
    const outside = new Set([...read, ...runtimeNames()]);
    const { text } = specialise(source, { modules: new Set(), own: () => true, outside });
    code = await build(text, "cjs", true);
  }
  const factory = 'globalThis.__inkWebFactory = function(inkNative) { const module = {exports:{}}; const exports = module.exports;\n' + code + '\nreturn module.exports; };\n';
  return factory;
}

// Bun finds modules in a different order each time, and numbers names that several modules use in that order. Names
// that are shortened once the code is in an order of its own are the same in every build.
async function shortenNames(text, modules) {
  const file = resolve(output, "program.js");
  // Bun leaves comments out, so a call says where each module starts. The export makes this a module, whatever it mentions.
  const source = text.replace(/^\/\/ (.+)$/gm, (line, module) => modules.has(module) ? `__inkModule(${JSON.stringify(line)});` : line);
  const result = await Bun.build({
    entrypoints: [file], files: { [file]: `${source}\nexport {};\n` }, target: "browser", format: "esm", external: ["*"],
    minify: { whitespace: false, identifiers: true, syntax: false }, sourcemap: "external",
  });
  check(result);
  let [{ code, map }] = (await codeAndMap(result.outputs)).values();
  if (/^\/\/ .+\n/.test(code)) { code = code.slice(code.indexOf("\n") + 1); map = { ...map, mappings: map.mappings.slice(1) }; }
  return { map, code: code.replace(/^__inkModule\((".+")\);$/gm, (_, head) => JSON.parse(head)) };
}

// What `specialise` has to know of the code that Bun made of some modules.
async function sourcesOf(source, metafile) {
  const { namesRead, runtimeNames } = await nativeTools("members.ts");
  const packages = new Map(Object.keys(metafile.inputs).map(path => [path, inspectedPackages.get(resolve(bundleDirectory, path))]));
  const own = module => /^(?:ink|@ink\/.*)$/.test(packages.get(module) ?? "");
  // Without the paths, no module would show what it needs, and the app would ship without it.
  if (![...source.matchAll(/^\/\/ (.+)$/gm)].some(([, path]) => packages.has(path))) throw new Error("This version of Bun does not head the code of modules with their paths, which Ink needs");
  const outside = runtimeNames();
  if (networkEntry) for (const name of namesRead(await webFactory(source, true), true)) outside.add(name);
  return {
    outside, packages, own,
    modules: new Set(packages.keys()),
    answers: elements => ({
      // Ink's own modules never pass on what could be a link.
      __INK_TEXT_LINKS__: elements.some(({ type = "Text", props, module }) => type === "Text" && (props ? props.has("href") || props.has("url") : !own(module))),
    }),
  };
}

// The code of all entries of a release as one script, without what its own calls show can never happen, and the
// order in which each entry evaluates the modules in it. Bun's own order of the chunks that the entries share
// differs from a single bundle's.
async function link() {
  const entries = Object.entries(JSON.parse(entry));
  const orders = {};
  for (const [name, path] of entries) {
    // The entry's modules come first, with what the other entries keep in them.
    const first = resolve(output, `order-${name}.js`);
    await Bun.write(first, [path, ...entries.map(([, other]) => other)].map(each => `import ${JSON.stringify(resolve(each))};\n`).join(""));
    const single = await Bun.build({ ...buildOptions(), entrypoints: [first], format: "esm", minify: { ...readable, syntax: false } });
    await rm(first);
    check(single);
    // A module loaded on demand has no place in the order.
    if (Object.values(single.metafile.inputs).some(input => input.imports.some(item => item.kind === "dynamic-import"))) return;
    // Bun heads each module's code with its path.
    const inputs = new Map(Object.keys(single.metafile.inputs).map(input => [input, resolve(bundleDirectory, input)]));
    const paths = [...(await single.outputs.find(item => item.kind !== "sourcemap").text()).matchAll(/^\/\/ (.+)$/gm)].map(match => match[1]).filter(path => inputs.has(path));
    // A module imported as a namespace is headed twice, first where Bun declares the namespace.
    const order = paths.filter((path, index) => paths.lastIndexOf(path) === index);
    const own = await realpath(path), last = order.findIndex(each => inputs.get(each) === own);
    if (last < 0) throw new Error(`Could not order the modules of ${name}`);
    orders[name] = order.slice(0, last + 1);
  }
  const linked = await Bun.build({
    ...buildOptions(), entrypoints: entries.map(([, path]) => path), splitting: true, format: "esm", minify: readable,
  });
  check(linked);
  const { joinModules } = await nativeTools("link.ts"), { specialise } = await nativeTools("specialise.ts");
  const chunks = resolve(output, "chunks");
  const originals = new Map();
  for (const [file, { code, map }] of await codeAndMap(linked.outputs)) {
    await Bun.write(resolve(chunks, file), code);
    originals.set(resolve(chunks, file), { code, lines: originalLines(map, path => resolve(bundleDirectory, path), sourceMaps) });
  }
  const { text: source, origins } = joinModules(chunks, Object.fromEntries(entries.map(([name, path]) => [name, { file: `${basename(path, extname(path))}.js`, order: orders[name] }])));
  await rm(chunks, { recursive: true });
  const sources = await sourcesOf(source, linked.metafile);
  const { text: used } = specialise(source, sources), before = keptLines(source, used);
  const { code: text, map } = await shortenNames(used, sources.modules);
  await Bun.write(resolve(output, "program.js"), text);
  const originally = joinedLines(source, origins, originals);
  await Bun.write(resolve(output, "program.js.sources.json"), JSON.stringify(linesOf(text, map, (line, column) => before[line] === undefined ? undefined : originally(before[line], column), root)));
  const web = networkEntry ? await webFactory(text) : undefined;
  if (web) await Bun.write(resolve(output, "web.js"), web);
  const manifest = { web: web ? "web.js" : undefined, program: "program.js", entries: orders };
  await Bun.write(resolve(output, "program.json"), JSON.stringify(manifest));
}
if (linking) {
  const program = resolve(output, "program.json");
  if (profile === "program") await link();
  // Their own bundles may not be there yet, so this runs again for `bundles`.
  if (profile === "program" && !await Bun.file(program).exists()) process.exit(0);
  // What the entries need for a locale shows only in all of them together, as they are compiled.
  const { intlCapabilities } = await nativeTools("link.ts");
  const bundles = await Promise.all(["app", "worker", "overlay"].map(async name => {
    const path = resolve(dirname(output), `${name}.js`);
    return name in JSON.parse(entry) && await Bun.file(path).exists() ? path : undefined;
  }));
  await Bun.write(resolve(output, "capabilities.json"), JSON.stringify(intlCapabilities(await Bun.file(program).exists() ? program : "", bundles)));
  process.exit(0);
}

/** Which line of which file each part of the bundle comes from, for the symbols of a release. */
let lines;
// The barcode formats that all uses in the shipped code ask for, or `undefined` for one whose uses do not all show that.
let shippedFormats = {};
const known = uses => uses.length && uses.every(names => names?.every(name => allFormats.includes(name))) ? [...new Set(uses.flat())].sort() : undefined;

/** Adds to `unsupported` what the text of a program uses of the globals and modules that Ink does not have. */
async function findMissing(text, isShipped) {
  const [{ parse }, { asksForGlobal, resolve: resolveNames }, { Library }, { writtenGlobals }] = await Promise.all(["parse.ts", "scope.ts", "library.ts", "link.ts"].map(nativeTools));
  const names = resolveNames(parse(text, "module"));
  const imported = new Set(names.program.node.body.filter(({ type }) => type === "ImportDeclaration").flatMap(({ specifiers }) => specifiers.map(({ local }) => local.name)));
  const known = new Set([...new Library(await crates("ink-runtime/native/runtime")).globals(), ...writtenGlobals]);
  if (networkEntry) for (const name of webNames) known.add(name);
  const heads = [...text.matchAll(/^\/\/ (.+)$/gm)].map(({ index, 1: module }) => ({ index, path: resolve(bundleDirectory, module) })).filter(({ path }) => inspectedPackages.has(path));
  const moduleOf = ({ start }) => heads.findLast(({ index }) => index < start)?.path ?? "";
  for (const { name, node } of missing({ text, names, known, imported, asksForGlobal, isOwn, moduleOf })) {
    const path = moduleOf(node);
    if (!path || !isShipped(node)) continue;
    const source = await Bun.file(path).text(), own = isOwn(path);
    const imports = absentModule(name) && importLines(ts, path, source, module => module.replace(/^node:/, "") === name) || [];
    for (const line of imports.length ? imports : nameLines(ts, path, source, name, text.slice(node.start))) {
      if (!own && unsupported.get(path)?.some(item => item.text.endsWith(describe(name)))) continue;
      unsupported.set(path, [...unsupported.get(path) ?? [], { own, text: `${place(path, line)}${describe(name)}` }]);
    }
  }
}

const stampFile = `${output}.stamp.json`;
const hashOf = async paths => {
  const hash = new Bun.CryptoHasher("sha256");
  for (const path of paths) hash.update(path).update(await Bun.file(path).exists() ? await Bun.file(path).bytes() : "");
  return hash.digest("hex");
};
/** All that decides what a release's bundle becomes: its code, the files it was read from, and Ink's own compiler. */
async function stampOf(source, files) {
  const tools = await crates("ink-runtime/native");
  const own = [...new Bun.Glob("**/*").scanSync(tools)].map(path => resolve(tools, path));
  const scripts = [...new Bun.Glob("*.{js,json}").scanSync(import.meta.dir)].map(name => resolve(import.meta.dir, name));
  const settings = [Bun.version, root, entry, process.env.INK_APP, publicEnvironment, source];
  return new Bun.CryptoHasher("sha256").update(JSON.stringify(settings))
    .update(await hashOf([...own, ...scripts, await crates("ink-protocol/src/props.json"), ...files].sort())).digest("hex");
}
/** Ends the build if the last one made the same. Working out what can never happen takes most of the time. */
async function reuse(source) {
  const last = await Bun.file(stampFile).json().catch(() => undefined);
  if (last && last.made === await hashOf([output, `${output}.metadata.json`, `${output}.sources.json`]) && last.stamp === await stampOf(source, last.files)) process.exit(0);
  await rm(stampFile, { force: true });
}
async function stamp(source) {
  const files = [...inputs].sort();
  // A file that changed since may not be what this build read.
  if (files.some(path => Bun.file(path).lastModified >= started)) return;
  await Bun.write(stampFile, JSON.stringify({ files, stamp: await stampOf(source, files), made: await hashOf([output, `${output}.metadata.json`, `${output}.sources.json`]) }));
}

let stamped;

// A bundle to compile, without what its own calls show can never happen.
async function specialised() {
  const { specialise } = await nativeTools("specialise.ts");
  const built = await Bun.build({ ...buildOptions(), format: "esm", minify: readable });
  check(built);
  const [{ code: source, map }] = (await codeAndMap(built.outputs)).values();
  stamped = source;
  await reuse(source);
  const sources = await sourcesOf(source, built.metafile), { own, packages } = sources;
  const { text, elements, calls, scans, unnamed, statements } = specialise(source, sources);
  // Bun takes a script which only mentions `module` or `exports` for a CommonJS module, and nothing would run it. An
  // export prevents that, and the format in which Bun adds no code for its sake is the one of modules.
  // What the text still imports is what the first build could not find.
  const result = await Bun.build({ entrypoints: [entry], files: { [entry]: `${unmark(text)}\nexport {};\n` }, target: "browser", format: "esm", banner: "(() => {", footer: "})();", minify: true, external: ["*"], define: { require: "undefined" }, sourcemap: "external" });
  check(result);
  // This build leaves out more, and only what it ships counts.
  const { code, isShipped } = await shippedCode(result, text);
  await findMissing(text, isShipped);
  const originally = originalLines(map, path => resolve(bundleDirectory, path), sourceMaps), before = keptLines(source, text);
  const [{ map: last }] = (await codeAndMap(result.outputs)).values();
  lines = linesOf(code, last, (line, column) => before[line] === undefined ? undefined : originally(before[line], column), root);
  for (const { type, props, module } of elements.filter(isShipped)) {
    const needs = type !== undefined ? capabilitiesOf(type, packages.get(module), props) : makersOfAny.has(resolve(bundleDirectory, module)) ? everyElement : [];
    for (const name of needs) capabilities.add(name);
  }
  // These modules of Ink take names from lists that they write out, or from elements whose own names are asked about.
  if (unnamed.filter(isShipped).some(({ module }) => !own(module) || !/\/ink(?:-framework)?\/src\/(?:conversation|fixed-list-row|fiber\/memo)\.ts$/.test(module))) capabilities.add("every-property");
  const modules = new Set(statements.filter(isShipped).map(({ module }) => module));
  for (const call of calls.filter(isShipped)) {
    const needs = moduleCalls.get(resolve(bundleDirectory, call.module));
    if (needs) for (const name of callsOf(needs, call) ?? namesIn(needs)) asked.add(name);
  }
  for (const { inputs } of Object.values(built.metafile.outputs)) {
    for (const path of Object.keys(inputs)) if (!modules.has(path)) delete inputs[path];
  }
  const drawn = elements.filter(each => each.type === "Barcode" && isShipped(each)).map(({ values }) => values("format"));
  shippedFormats = { Barcode: known(drawn), useCodeScanner: known(scans.filter(isShipped).map(({ formats }) => formats)) };
  return { success: true, outputs: [new Blob([code])], metafile: built.metafile };
}

const build = async () => {
  const result = await (native ? specialised() : Bun.build(buildOptions()));
  check(result);
  return result;
};
let result = await build();
if (result.success && deferredDecoders.size) {
  const contributions = new Set();
  for (const { inputs } of Object.values(result.metafile.outputs)) {
    for (const [path, input] of Object.entries(inputs)) {
      if (input.bytesInOutput) contributions.add(resolve(bundleDirectory, path));
    }
  }
  // Some parsers import the typed array itself. Keep the original build when it is
  // still reachable so those parsers and the decoder continue to share the same table.
  if ([...deferredDecoders.values()].some(({ table }) => contributions.has(table))) {
    deferHtmlDecodeTree = false;
    result = await build();
  } else {
    for (const [decoder, { table, name }] of deferredDecoders) {
      if (!contributions.has(decoder)) continue;
      const asset = await Bun.build({ entrypoints: [table], target: "browser", format: "cjs", minify: true });
      if (!asset.success) throw new AggregateError(asset.logs, "Could not build the HTML entity table");
      const path = resolve(dirname(output), name);
      await Bun.write(path, 'globalThis.__inkAsset = (() => { const module = { exports: {} };\n'
        + await asset.outputs[0].text() + '\nreturn module.exports.htmlDecodeTree; })();\n');
      assets.set(name, path);
    }
  }
}
if (development && result.success) {
  // Bun builds cannot be nested inside onLoad. Convert discovered modules between passes.
  for (const [path, prepared] of pendingConversions) {
    const converted = await Bun.build({
      entrypoints: [path], files: { [path]: prepared.code }, target: "browser", format: "cjs",
      external: ["*"], sourcemap: "external", minify: false,
    });
    if (!converted.success) throw new AggregateError(converted.logs, `Could not convert ${path}`);
    const code = await converted.outputs.find(item => item.kind !== "sourcemap").text();
    const map = JSON.parse(await converted.outputs.find(item => item.kind === "sourcemap").text());
    convertedModules.set(path, { code, map: remapping([map, prepared.map], () => null) });
  }
  discovering = false;
  const options = buildOptions();
  if (components.size) {
    const refreshEntry = resolve(dirname(output), "refresh-entry.js");
    await Bun.write(refreshEntry, [...components].sort().map(path => "import " + JSON.stringify(path) + ";").join("\n") + "\nimport " + JSON.stringify(entry) + ";\n");
    options.entrypoints = [refreshEntry];
  }
  result = await Bun.build(options);
  check(result);
}
let inlineWeb = "";
if (!development && networkEntry && result.success) {
  const factory = await webFactory(await result.outputs.find(item => item.kind !== "sourcemap").text());
  if (splitWeb) {
    const path = resolve(dirname(output), "ink-web.js");
    await Bun.write(path, factory);
    assets.set("ink-web.js", path);
  } else {
    inlineWeb = factory;
  }
  for (const name of moduleCapabilities.get(networkEntry) ?? []) capabilities.add(name);
}
const warnings = [];
{
  const used = new Set(Object.values(result.metafile.outputs).flatMap(({ inputs }) => Object.keys(inputs).filter(path => inputs[path].bytesInOutput).map(path => resolve(bundleDirectory, path))));
  // An import of nothing leaves no code of its own behind.
  const refused = [...notes, ...[...unsupported].flatMap(([path, items]) => used.has(path) ? items : [])];
  const failures = refused.filter(({ own }) => own);
  const texts = items => [...new Set(items.map(({ text }) => text))].sort((a, b) => a.localeCompare(b, "en", { numeric: true }));
  if (failures.length) stop(...texts(failures));
  // A package may ask whether React has something and do without it.
  warnings.push(...texts(refused));
}
const formats = { Barcode: { asked: false, open: development, names: new Set() }, useCodeScanner: { asked: false, open: development, names: new Set() } };
if (!development) {
  for (const bundle of Object.values(result.metafile.outputs)) {
    for (const [path, contribution] of Object.entries(bundle.inputs)) {
      if (contribution.bytesInOutput === 0) continue;
      const byCall = native ? namesIn(moduleCalls.get(resolve(bundleDirectory, path)) ?? {}) : new Set();
      for (const name of moduleCapabilities.get(resolve(bundleDirectory, path)) ?? []) (byCall.has(name) ? offered : capabilities).add(name);
      for (const [caller, { asked, open, names }] of Object.entries(moduleFormats.get(resolve(bundleDirectory, path)) ?? {})) {
        formats[caller].asked ||= asked;
        formats[caller].open ||= open;
        for (const name of names) formats[caller].names.add(name);
      }
    }
  }
}
// Codes which something other than a call in sight asks for can have any format.
const formatsOf = (caller, capability) => shippedFormats[caller] ?? (formats[caller].open || capabilities.has(capability) && !formats[caller].asked ? allFormats : [...formats[caller].names].sort());
let devRuntimeHash;
if (development) {
  const bootstrapEntry = resolve(dirname(output), "framework-entry.js");
  const refreshPath = resolve(frameworkDirectory, "refresh.ts");
  let bootstrapSource = 'import * as Refresh from ' + JSON.stringify(refreshPath) + ';\nglobalThis.__inkFramework = {refresh: Refresh, modules: Object.create(null), appModules: Object.create(null)};\n';
  for (const path of [...shared.keys()].sort()) bootstrapSource += 'globalThis.__inkFramework.modules[' + JSON.stringify(path) + '] = require(' + JSON.stringify(shared.get(path)) + ');\n';
  await Bun.write(bootstrapEntry, bootstrapSource);
  const options = buildOptions(true);
  options.entrypoints = [bootstrapEntry];
  options.sourcemap = "none";
  const bootstrap = await Bun.build(options);
  if (!bootstrap.success) throw new AggregateError(bootstrap.logs, "Could not build development framework");
  const framework = await bootstrap.outputs[0].text();
  devRuntimeHash = new Bun.CryptoHasher("sha256").update(framework).digest("hex");
  const prefix = 'if (!globalThis.__inkFramework) {\n' + framework + '\n}\n(function(require, module, exports) {\n';
  const suffix = '\n})(id => { if (!(id in globalThis.__inkFramework.modules)) throw new Error("Development module missing: " + id); return globalThis.__inkFramework.modules[id]; }, {exports:{}}, {});\nglobalThis.__inkFramework.refresh.performReactRefresh();\n';
  const code = await result.outputs.find(item => item.kind !== "sourcemap").text();
  await Bun.write(output, prefix + code + suffix);
  const mapArtifact = result.outputs.find(item => item.kind === "sourcemap");
  if (mapArtifact) {
    const map = JSON.parse(await mapArtifact.text());
    map.mappings = ";".repeat(prefix.split("\n").length - 1) + map.mappings;
    const originalMap = remapping(map, (source, context) => context.depth === 1 ? sourceMaps.get(resolve(bundleDirectory, source)) : null);
    await Bun.write(output + ".map", JSON.stringify(originalMap));
  }
} else {
  for (const artifact of result.outputs) await Bun.write(artifact.kind === "sourcemap" ? output + ".map" : output, artifact);
}
let bundledCode = await Bun.file(output).text();
if (lines) {
  // The web runtime comes before the app's own code.
  for (const place of [...lines.parts, ...lines.names]) place[0] += inlineWeb.length;
  await Bun.write(`${output}.sources.json`, JSON.stringify(lines));
}
if (inlineWeb) {
  bundledCode = inlineWeb + bundledCode;
  await Bun.write(output, bundledCode);
}
if (development) {
  const usedIcons = await Bun.build({ ...buildOptions(true), minify: true, sourcemap: "none" });
  if (!usedIcons.success) throw new AggregateError(usedIcons.logs, "Could not determine application icons");
  bundledCode = await usedIcons.outputs[0].text();
}
if (!native) capabilities.add("every-property");
if (development) for (const name of ["intl", "intl-dates", "intl-numbers"]) capabilities.add(name);
else for (const name of (await nativeTools("link.ts")).intlCapabilities("", [output])) capabilities.add(name);
// The groups of elements and properties the program can name: an element by a string which is not
// only compared with, a `.property` by a key or string it can set, and a `=value` by its string.
const elements = new Set();
const named = new Map();
const properties = (await Bun.file(await crates("ink-protocol/src/props.json")).json()).map(name => `.${name}`);
const groups = { ...elementGroups, ...Object.fromEntries(properties.map(name => [name, [name]])) };
for (const [group, names] of Object.entries(groups)) {
  for (const name of names) named.set(name, [...named.get(name) ?? [], group]);
}
function use(name) {
  for (const group of named.get(name) ?? []) elements.add(group);
}
if (capabilities.delete("every-element") || development) Object.keys(groups).forEach(group => elements.add(group));
// An element can have properties whose names the program does not write.
if (capabilities.delete("every-property")) for (const name of properties) use(name);
const comparisons = new Set([ts.SyntaxKind.EqualsEqualsToken, ts.SyntaxKind.EqualsEqualsEqualsToken, ts.SyntaxKind.ExclamationEqualsToken, ts.SyntaxKind.ExclamationEqualsEqualsToken]);
// Read references after tree-shaking, including those passed through props or collections.
function collect(node) {
  if (ts.isObjectLiteralElementLike(node) && node.name && ts.isObjectLiteralExpression(node.parent)) {
    if (ts.isIdentifier(node.name) || ts.isStringLiteral(node.name)) use("." + node.name.text);
  } else if (ts.isBinaryExpression(node) && ts.isAssignmentOperator(node.operatorToken.kind) && ts.isPropertyAccessExpression(node.left)) {
    use("." + node.left.name.text);
  }
  if (ts.isStringLiteral(node) || ts.isNoSubstitutionTemplateLiteral(node)) {
    const reference = node.text;
    if (!ts.isCaseClause(node.parent) && !(ts.isBinaryExpression(node.parent) && comparisons.has(node.parent.operatorToken.kind))) {
      use(reference);
      use("." + reference);
      use("=" + reference);
    }
    const match = /^(outlined|filled):([a-z0-9_]+)$/.exec(reference);
    if (match) icons.set(reference, { name: match[2], filled: match[1] === "filled", svg: svgIcons.get(match[2]) });
  }
  ts.forEachChild(node, collect);
}
collect(ts.createSourceFile(output, bundledCode, ts.ScriptTarget.Latest, true, ts.ScriptKind.JS));
await Bun.write(`${output}.metadata.json`, JSON.stringify({ devRuntimeHash, refreshCompatibilityHash: development ? new Bun.CryptoHasher("sha256").update(JSON.stringify([...persistentModules].sort())).digest("hex") : undefined, inputs: [...inputs].sort(), capabilities: [...capabilities].sort(), asked: [...asked].sort(), offered: [...offered].sort(), drawnFormats: formatsOf("Barcode", "barcode-generate"), scannedFormats: formatsOf("useCodeScanner", "code-scanner"), elements: [...elements].sort(), assets: [...assets].map(([name,path])=>({name,path})), icons: [...icons.values()], warnings }));
if (native) await stamp(stamped);
