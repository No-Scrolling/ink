import { basename, dirname, resolve, relative, extname } from "node:path";
import { realpath } from "node:fs/promises";
import { isBuiltin } from "node:module";
import { parseEnv } from "node:util";
import { collectIconSizes } from "./icon-usage.js";
import { compileDataViews } from "./data-views.js";
import { compileNativeLists } from "./native-lists.js";
import { webEntry } from "./web-usage.js";
const [root, entry, output, profile = "release", routing, target] = Bun.argv.slice(2);
const development = profile === "development";
// Links the entries of a release, which already have a bundle each, into what one program compiles.
// `entry` is then JSON naming each entry's file, and `output` a directory.
const linking = profile === "program";
const native = profile === "native" || linking;

// Keep Preact's component/key/ref reconciliation, replacing only its browser
// element driver. The hash guards the private helper ABI of Preact 10.29.3.
function nativePreact(contents) {
  const hash = new Bun.CryptoHasher("sha256").update(contents).digest("hex");
  if (hash !== "0e45430f304ba64df2a5611b0c97043d5480491c044c139b503d1f2e5a3f7729")
    throw new Error("Preact core changed: update Ink's native element driver and runtime contracts");
  const start = contents.indexOf("function G(");
  const end = contents.indexOf("function J(", start);
  const driver = `function G(dom, next, previous, context, namespace, excess, commits, hydrating, refs) {
    const type = next.type;
    const props = next.props;
    if (type == null) {
      if (!dom) return document.createTextNode(props);
      if (previous.props !== props) dom.data = props;
      return dom;
    }
    if (!dom) dom = document.createElementNS(namespace, type);
    l.__inkHost(dom, type, props, next);
    const value = props.text ?? props.children;
    const primitive = type === "Text" && (typeof value === "string" || typeof value === "number" || typeof value === "bigint");
    const children = primitive ? null : props.children;
    if (children != null || previous.__k && previous.__k.length) {
      L(dom, g(children) ? children : [children], next, previous, context,
        namespace, null, commits, previous.__k && $(previous, 0), false, refs);
    } else next.__k = w;
    return dom;
  }`;
  contents = contents.slice(0, start) + driver + contents.slice(end);
  // React omits empty string children, including conditional expressions and
  // component returns. Preact otherwise creates native text outside Text.
  contents = contents.replace('null!=(o=l[r])&&"boolean"!=typeof o', 'null!=(o=l[r])&&""!==o&&"boolean"!=typeof o');
  // Host nodes have no hooks, refresh signatures or component lifecycles.
  contents = contents.replace("(s=l.__b)&&s(u);n:if", '"function"==typeof j&&(s=l.__b)&&s(u);n:if');
  contents = contents.replace("return(s=l.diffed)&&s(u),128&u.__u", 'return("function"==typeof j||j==null)&&(s=l.diffed)&&s(u),128&u.__u');
  // Release retired vnode cycles promptly in a reference-counted interpreter.
  // Reparent cached host children first; placement still sees the old links.
  contents = contents.replace("?(u.__k=t.__k,u.__e=t.__e):f=u.__e=G", "?(u.__k=t.__k,u.__e=t.__e,u.__k&&u.__k.length&&u.__k.forEach(function(child){if(child)child.__=u})):f=u.__e=G");
  contents = contents.replace("p.__u&=-7);return u.__e=y,f", "p.__u&=-7,h!==d&&h!==p&&(h.__=null,h.__k=null));return u.__e=y,f");
  // Only the browser driver used these, and a regular expression brings its engine with it.
  contents = contents.replace("s=/(PointerCapture)$|Capture$/i,h=0,p=V(!1),v=V(!0),", "");
  return contents + "\nl.__inkNative = true;\n";
}
// Ink has no DOM, so its compatibility layer does not need to rewrite attribute and
// event names. The renderer's vnode hook already kept that from Ink's elements.
function nativeCompat(contents) {
  const hash = new Bun.CryptoHasher("sha256").update(contents).digest("hex");
  if (hash !== "76007ad86b994ca2707fc8f03a35c72cd9e59c1e498c3d6f596093aa4f990edc")
    throw new Error("Preact compatibility layer changed: update what Ink leaves out of it");
  const cut = (from, to, replacement = "") => {
    const start = contents.indexOf(from);
    contents = contents.slice(0, start) + replacement + contents.slice(contents.indexOf(to, start));
  };
  // The tables of names that the rewriting matched.
  cut(",G=/^(?:accent", ";function nn(");
  cut("var en=e.event;", "n.$$typeof=q", "var rn,on=e.vnode;e.vnode=function(n){");
  cut("var t=n.props,e=n.__e;null!=e", "rn=null}");
  return contents;
}
if (routing === "routes") {
  const { generateFileRoutes } = await import("./file-routes.js");
  await generateFileRoutes(root, resolve(dirname(entry), "routes.tsx"));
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
const moduleCapabilities = new Map();
const inspectedNativeModules = new Set();
const assets = new Map();
const icons = new Map();
const svgIcons = new Map();
const svgReferences = new Map();
const iconSizes = new Map();
const inspectedIconModules = new Set();
const declarations = new Map();
const inspectedPackages = new Map();
const shared = new Map();
const components = new Set();
const persistentModules = new Map();
const sourceMaps = new Map();
const bundleDirectory = await realpath(process.cwd());
const ts = await import(Bun.resolveSync("typescript", root));
const iconPath = await realpath(Bun.resolveSync("ink/icons", root));
const iconSource = await Bun.file(iconPath).text();
const materialIcons = new Map(Array.from(
  iconSource.matchAll(/export const (\w+) = "((?:outlined|filled):[a-z0-9_]+)"/g),
  ([, name, reference]) => [name, reference],
));
ts.getParsedCommandLineOfConfigFile(resolve(root, "tsconfig.json"), {}, {
  ...ts.sys,
  readFile(path) {
    const contents = ts.sys.readFile(path);
    if (contents !== undefined) inputs.add(resolve(path));
    return contents;
  },
  onUnRecoverableConfigFileDiagnostic(diagnostic) {
    throw new Error(ts.flattenDiagnosticMessageText(diagnostic.messageText, "\n"));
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
    throw new Error("Installed ink differs from the SDK selected in package.json; update Ink file: dependencies and overrides, then run bun install");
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
          if (declaration.version !== 1 || !declaration.modules || typeof declaration.modules !== "object" || Array.isArray(declaration.modules) || Object.values(declaration.modules).some(names => !Array.isArray(names) || names.some(name => typeof name !== "string"))) throw new Error(`Unsupported native requirements declaration: ${declarationPath}`);
        } else if (pkg.name === "ink" || pkg.name?.startsWith("@ink/") || pkg.name === "ink-framework" || pkg.name?.startsWith("ink-framework-")) {
          throw new Error(`Package ${pkg.name} is missing ink-native.json; reinstall a compatible Ink package or declare its native requirements.`);
        }
        declarations.set(directory, { pkg, declaration });
      }
      const { pkg, declaration } = declarations.get(directory);
      if (declaration) {
        const module = relative(directory, path).replaceAll("\\", "/");
        const names = [...(declaration.modules["*"] ?? []), ...(declaration.modules[module] ?? [])];
        moduleCapabilities.set(path, [...new Set([...(moduleCapabilities.get(path) ?? []), ...names])]);
        if (development) for (const name of names) capabilities.add(name);
      }
      if (pkg.name === "@ink/network" && path === resolve(directory, "src/index.ts")) networkEntry = path;
      inspectedPackages.set(path, pkg.name);
      return pkg.name;
    }
    const parent = dirname(directory);
    if (parent === directory) return;
    directory = parent;
  }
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
function buildOptions(bootstrap = false) { return {
  entrypoints: [entry], target: "browser", format: development && !bootstrap ? "cjs" : "iife", minify: !development,
  sourcemap: development ? "external" : "none",
  metafile: true,
  define: { self: "globalThis", "process.env.NODE_ENV": JSON.stringify(development ? "development" : "production"), "import.meta.env": JSON.stringify(publicEnvironment), "import.meta": JSON.stringify({ env: publicEnvironment }), ...process.env.INK_APP && { "globalThis.__INK_APP__": process.env.INK_APP } },
  plugins: [{ name: "ink-resolved-inputs", setup(build) {
    build.onLoad({ filter: /\.svg$/i }, async ({ path }) => {
      return { contents: `export default ${JSON.stringify(await svgReference(path))}`, loader: "js" };
    });
    build.onLoad({ filter: /\.(?:png|jpe?g|gif|webp|mp3|mp4|mov|webm|db)$/i }, async ({ path }) => ({ contents: `export default ${JSON.stringify(await addAsset(path))}`, loader: "js" }));
    build.onResolve({ filter: /.*/ }, async ({ path, importer }) => {
      const aliases = {
        react: resolve(frameworkDirectory, "react-compat.ts"),
        "react-dom": "preact/compat",
        "react-dom/client": "preact/compat/client",
        "react-dom/test-utils": "preact/test-utils",
        "react/jsx-runtime": resolve(frameworkDirectory, "jsx-runtime.ts"),
        "react/jsx-dev-runtime": resolve(frameworkDirectory, "jsx-runtime.ts"),
        "react/compiler-runtime": resolve(frameworkDirectory, "compiler-runtime.ts"),
      };
      // Bun resolves other packages for the browser, as `resolveSync` does not.
      if (!development && !(path in aliases) && !/^(?:[./]|(?:react|ink|preact|@ink|@prefresh)(?:\/|$))/.test(path)) return;
      const target = aliases[path] ?? path;
      const found = Bun.resolveSync(target, /^@prefresh(?:\/|$)/.test(path) ? toolingDirectory : path in aliases || /^preact(?:\/|$)/.test(path) ? frameworkDirectory : /^(?:react|ink)(?:\/|$)/.test(path) ? root : importer ? dirname(importer) : root);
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
      if (path === iconPath) return { contents: iconSource, loader: "ts" };
      const extension = extname(path).slice(1);
      let contents = await Bun.file(path).text();
      if (packageName === "preact" && path.endsWith("/dist/preact.mjs")) contents = nativePreact(contents);
      if (path.endsWith("/compat/dist/compat.mjs")) contents = nativeCompat(contents);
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
        const families = {
          Canvas: "ui-canvas", CanvasIcon: "ui-canvas", CanvasPath: "ui-canvas", CanvasRectangle: "ui-canvas", CanvasText: "ui-canvas",
          List: "ui-lists", NativeList: "ui-lists", MediaGridRow: "ui-lists", MediaCell: "ui-lists",
          PlayingScreen: "ui-playing", PlayingTransport: "ui-playing", PlayingLabel: "ui-playing",
          MessageContent: "ui-messages", Message: "ui-messages", MessageQuote: "ui-messages", ConversationComposer: "ui-messages",
          CameraPreview: "camera-permission", VideoView: "video", MapView: "maps",
        };
        // Local names bound to defineConnection, including aliased imports. Imports are hoisted,
        // so collect them before visiting calls.
        const connectionFactories = new Set(["defineConnection"]);
        for (const statement of source.statements) {
          const bindings = ts.isImportDeclaration(statement) ? statement.importClause?.namedBindings : undefined;
          if (bindings && ts.isNamedImports(bindings)) for (const element of bindings.elements) {
            if ((element.propertyName ?? element.name).text === "defineConnection") connectionFactories.add(element.name.text);
          }
        }
        function visit(node) {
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
                if (Object.hasOwn(families, kind.text)) requirements.add(families[kind.text]);
                if (["PlayingLayout", "PlayingProgress"].includes(kind.text) && packageName !== "@ink/video") requirements.add("ui-playing");
                if (kind.text === "TextInput") requirements.add("text-input");
                if (["Image", "Avatar", "RowContent", "PlayingScreen"].includes(kind.text)) {
                  requirements.add("image"); requirements.add("network");
                }
              } else if (!path.startsWith(frameworkDirectory + "/") && !path.includes("/.ink/")) {
                // Dynamic host descriptions need every optional family.
                for (const feature of ["ui-canvas", "ui-lists", "ui-playing", "ui-messages"]) requirements.add(feature);
                requirements.add("image"); requirements.add("network"); requirements.add("text-input");
              }
            }
          }
          ts.forEachChild(node, visit);
        }
        visit(source);
        moduleCapabilities.set(path, [...requirements]);
        if (development) for (const name of requirements) capabilities.add(name);
      }
      if (!inspectedIconModules.has(path) && (contents.includes("ink/icons") || contents.includes(".svg"))) {
        inspectedIconModules.add(path);
        const sizes = await collectIconSizes(ts, path, contents, materialIcons,
          module => svgReference(Bun.resolveSync(module, dirname(path))));
        for (const [reference, size] of sizes) iconSizes.set(reference, Math.max(iconSizes.get(reference) ?? 0, size));
      }
      let compilerMap;
      const appSource = path.startsWith(root + "/") && !path.includes("/node_modules/") && !path.includes("/.ink/");
      if (dataViewsAvailable && appSource && !path.startsWith(frameworkDirectory + "/")
        && packageName !== "ink" && !packageName?.startsWith("@ink/")
        && packageName !== "ink-framework" && !packageName?.startsWith("ink-framework-")) {
        contents = compileDataViews(ts, path, contents);
      }
      contents = compileNativeLists(ts, path, contents);
      const refresh = development && !bootstrap && !path.includes("/node_modules/");
      if (appSource || refresh) {
        const cacheKey = path + ":" + refresh;
        const compiled = compiledModules.get(cacheKey) ?? await oxc.transform(path, contents, {
          reactCompiler: appSource ? { target: "19" } : false,
          jsx: { runtime: "automatic", development, refresh }, sourcemap: development,
        });
        if (compiled.fatal || compiled.errors.length) throw new Error(`Oxc could not compile ${path}: ${JSON.stringify(compiled.errors)}`);
        compiledModules.set(cacheKey, compiled);
        contents = compiled.code;
        compilerMap = compiled.map;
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

// The web APIs as a script, for the bundle which `networkEntry` is in.
async function webFactory(bundle) {
  const webDirectory = dirname(networkEntry);
  const webGlobals = resolve(webDirectory, "web-globals.ts");
  // A shared web runtime serves two bundles, so only a compiled program leaves parts of it out.
  const reached = native
    ? webEntry(ts, bundle, await Bun.file(webGlobals).text(), webDirectory)
    : undefined;
  const web = await Bun.build({
    entrypoints: [webGlobals],
    files: reached === undefined ? {} : { [webGlobals]: reached },
    target: "browser", format: "cjs", minify: true,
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
  const factory = 'globalThis.__inkWebFactory = function(inkNative) { const module = {exports:{}}; const exports = module.exports;\n' + await web.outputs[0].text() + '\nreturn module.exports; };\n';
  return factory;
}

// A release's entries, as chunks they share and the order in which each entry evaluates the modules
// in them. Bun's own order of the chunks' modules differs from a single bundle's.
async function link() {
  const entries = Object.entries(JSON.parse(entry));
  const readable = { whitespace: false, identifiers: false, syntax: false };
  const orders = {};
  for (const [name, path] of entries) {
    const single = await Bun.build({ ...buildOptions(), entrypoints: [path], format: "esm", minify: readable });
    if (!single.success) throw new AggregateError(single.logs, `Could not order the modules of ${name}`);
    // A module loaded on demand has no place in the order.
    if (Object.values(single.metafile.inputs).some(input => input.imports.some(item => item.kind === "dynamic-import"))) return;
    // Bun heads each module's code with its path.
    const inputs = new Set(Object.keys(single.metafile.inputs));
    const paths = [...(await single.outputs[0].text()).matchAll(/^\/\/ (.+)$/gm)].map(match => match[1]).filter(path => inputs.has(path));
    // A module imported as a namespace is headed twice, first where Bun declares the namespace.
    orders[name] = paths.filter((path, index) => paths.lastIndexOf(path) === index);
  }
  const linked = await Bun.build({
    ...buildOptions(), entrypoints: entries.map(([, path]) => path), splitting: true, format: "esm",
    minify: { whitespace: false, identifiers: true, syntax: true },
  });
  if (!linked.success) throw new AggregateError(linked.logs, "Could not link the entries");
  const modules = [];
  for (const artifact of linked.outputs) {
    await Bun.write(resolve(output, artifact.path), artifact);
    modules.push(await artifact.text());
  }
  // Chunks are ES modules, whatever the app's package says of its own files.
  await Bun.write(resolve(output, "package.json"), '{"type":"module"}\n');
  const web = networkEntry ? await webFactory(modules.join("\n")) : undefined;
  if (web) await Bun.write(resolve(output, "web.js"), web);
  const manifest = { web: web ? "web.js" : undefined, entries: {} };
  for (const [name, path] of entries) {
    const file = `${basename(path, extname(path))}.js`;
    manifest.entries[name] = { file, order: orders[name] };
  }
  await Bun.write(resolve(output, "program.json"), JSON.stringify(manifest));
}
if (linking) {
  await link();
  process.exit(0);
}

let result = await Bun.build(buildOptions());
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
    result = await Bun.build(buildOptions());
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
if (!result.success) { for (const log of result.logs) console.error(log); process.exit(1); }
if (!development) {
  for (const bundle of Object.values(result.metafile.outputs)) {
    for (const [path, contribution] of Object.entries(bundle.inputs)) {
      if (contribution.bytesInOutput === 0) continue;
      for (const name of moduleCapabilities.get(resolve(bundleDirectory, path)) ?? []) capabilities.add(name);
    }
  }
}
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
if (inlineWeb) {
  bundledCode = inlineWeb + bundledCode;
  await Bun.write(output, bundledCode);
}
if (development) {
  const usedIcons = await Bun.build({ ...buildOptions(true), minify: true, sourcemap: "none" });
  if (!usedIcons.success) throw new AggregateError(usedIcons.logs, "Could not determine application icons");
  bundledCode = await usedIcons.outputs[0].text();
}
// Read references after tree-shaking, including those passed through props or collections.
function collectIcons(node) {
  if (ts.isStringLiteral(node) || ts.isNoSubstitutionTemplateLiteral(node)) {
    const reference = node.text;
    const match = /^(outlined|filled):([a-z0-9_]+)$/.exec(reference);
    if (match) icons.set(reference, { name: match[2], filled: match[1] === "filled", reference, size: iconSizes.get(reference) ?? 56, svg: svgIcons.get(match[2]) });
  }
  ts.forEachChild(node, collectIcons);
}
collectIcons(ts.createSourceFile(output, bundledCode, ts.ScriptTarget.Latest, false, ts.ScriptKind.JS));
await Bun.write(`${output}.metadata.json`, JSON.stringify({ devRuntimeHash, refreshCompatibilityHash: development ? new Bun.CryptoHasher("sha256").update(JSON.stringify([...persistentModules].sort())).digest("hex") : undefined, inputs: [...inputs].sort(), capabilities: [...capabilities].sort(), assets: [...assets].map(([name,path])=>({name,path})), icons: [...icons.values()] }));
