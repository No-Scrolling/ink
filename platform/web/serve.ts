// Serves an Ink app to the browser host on localhost.
//
//   bun serve.ts --app <assets directory> --wasm <ink_web.wasm> --name <app name> --package <id>
//     [--icon <launcher icon PNG>] [--native <app web/native.js>] [--page <app web directory>]
//     [--port 4173] [--open]
//
// An app's web directory supplies its own index.html and the files it uses, such as images.
//
// It listens on the loopback interface only, so its open fetch proxy stays on this machine.

import { parseArgs } from "node:util";
import { resolve, sep } from "node:path";
import { watch } from "node:fs";
import { proxy } from "./proxy.js";

const { values } = parseArgs({
  options: {
    app: { type: "string" },
    wasm: { type: "string" },
    name: { type: "string", default: "Ink" },
    package: { type: "string", default: "app" },
    port: { type: "string", default: "4173" },
    icon: { type: "string" },
    native: { type: "string" },
    page: { type: "string" },
    open: { type: "boolean", default: false },
  },
});
const { app, wasm } = values;
if (!app || !wasm) throw new Error("usage: bun serve.ts --app <assets> --wasm <ink_web.wasm>");

const host = import.meta.dir;
const assets = resolve(app);
const shader = resolve(host, "../../crates/ink-renderer-vulkan/src/shader.wgsl");
const fonts = resolve(host, "../../assets/fonts");
// The host's scripts are read from disk on each request, so new modules need no restart.
const hostScript = (pathname: string) => {
  if (!/^\/(native\/)?[\w-]+\.js$/.test(pathname) || pathname === "/proxy.js") return null;
  return resolve(host, pathname.slice(1));
};
const fresh = { "cache-control": "no-cache" };
const page = values.page ? resolve(values.page) : null;
// A file from the app's web directory, other than native.js, which is served as app-native.js.
async function pageFile(pathname: string) {
  if (!page || pathname === "/native.js") return null;
  // A folder serves its index.html, and a page its .html file, as Cloudflare's static assets do.
  const path = resolve(page, decodeURIComponent(pathname.slice(1)) + (pathname.endsWith("/") ? "index.html" : ""));
  if (!path.startsWith(page + sep)) return null;
  for (const candidate of [path, `${path}.html`]) {
    const file = Bun.file(candidate);
    if (await file.exists()) return file;
  }
  return null;
}

// After a rebuild, pages refresh the app in place when its framework modules and icons are
// unchanged, as `ink dev` does on Android. Anything else reloads the page.
const clients = new Set<ReadableStreamDefaultController>();
const broadcast = (event: string) => { for (const client of clients) client.enqueue(`data: ${event}\n\n`); };
async function bundleIdentity() {
  try {
    const manifest = await Bun.file(resolve(assets, "ink-bundle-v1.json")).json();
    const icons = Bun.hash(await Bun.file(resolve(assets, "ink-icons-v1.bin")).arrayBuffer());
    return manifest.refreshCompatibilityHash ? `${manifest.refreshCompatibilityHash}:${icons}` : null;
  } catch {
    return null;
  }
}
let identity = await bundleIdentity();
let generation = 0;
let bundleTimer: Timer | undefined;
watch(assets, { recursive: true }, () => {
  clearTimeout(bundleTimer);
  bundleTimer = setTimeout(async () => {
    const next = await bundleIdentity();
    const refresh = next !== null && next === identity;
    identity = next;
    broadcast(refresh ? `refresh ${++generation}` : "reload");
  }, 150);
});
let reloadTimer: Timer | undefined;
const reload = () => {
  clearTimeout(reloadTimer);
  reloadTimer = setTimeout(() => broadcast("reload"), 150);
};
watch(host, { recursive: true }, (_event, name) => { if (name && /\.(js|html)$/.test(name)) reload(); });
if (page) watch(page, { recursive: true }, reload);
else if (values.native) watch(resolve(values.native), reload);

function events(request: Request) {
  let client: ReadableStreamDefaultController;
  const stream = new ReadableStream({
    start(controller) { client = controller; clients.add(client); },
    cancel() { clients.delete(client); },
  });
  request.signal.addEventListener("abort", () => clients.delete(client));
  return new Response(stream, { headers: { "content-type": "text/event-stream", "cache-control": "no-store" } });
}

const server = Bun.serve({
  idleTimeout: 0,
  hostname: "127.0.0.1",
  port: Number(values.port),
  async fetch(request) {
    // Only pages served from this address may use it, not a DNS-rebound name or another site.
    const origin = request.headers.get("host");
    if (origin !== `127.0.0.1:${server.port}` && origin !== `localhost:${server.port}`) return new Response("Forbidden", { status: 403 });
    const url = new URL(request.url);
    if (url.pathname === "/__ink/fetch") return proxy(request, { sameOrigin: true });
    if (url.pathname === "/__ink/events") return events(request);
    if (url.pathname === "/ink.wasm") return new Response(Bun.file(wasm), { headers: { "content-type": "application/wasm", ...fresh } });
    if (/^\/fonts\/NotoSansSymbols-[\w-]+\.ttf$/.test(url.pathname)) return new Response(Bun.file(resolve(fonts, url.pathname.slice(7))), { headers: { "content-type": "font/ttf", ...fresh } });
    if (url.pathname === "/fonts/DroidSansMono.woff2") return new Response(Bun.file(resolve(fonts, "DroidSansMono.woff2")), { headers: { "content-type": "font/woff2", ...fresh } });
    if (url.pathname === "/shader.wgsl") return new Response(Bun.file(shader), { headers: fresh });
    if (url.pathname === "/icon.png" && values.icon) return new Response(Bun.file(resolve(values.icon)), { headers: { "content-type": "image/png", ...fresh } });
    if (url.pathname === "/app/ink-web.json") return Response.json({ name: values.name, package: values.package, native: !!values.native, development: true });
    if (url.pathname === "/app-native.js" && values.native) return new Response(Bun.file(resolve(values.native)), { headers: { "content-type": "text/javascript", ...fresh } });
    if (url.pathname.startsWith("/app/")) {
      const path = resolve(assets, decodeURIComponent(url.pathname.slice(5)));
      const file = Bun.file(path);
      if (path.startsWith(assets + sep) && await file.exists()) return new Response(file, { headers: fresh });
      return new Response("Not found", { status: 404 });
    }
    if (url.pathname === "/") return new Response(await pageFile("/index.html") ?? Bun.file(resolve(host, "index.html")), { headers: fresh });
    const script = hostScript(url.pathname);
    if (script && await Bun.file(script).exists()) return new Response(Bun.file(script), { headers: { "content-type": "text/javascript", ...fresh } });
    const file = await pageFile(url.pathname);
    if (file) return new Response(file, { headers: fresh });
    return new Response("Not found", { status: 404 });
  },
});
console.log(`Ink is serving ${values.name} at ${server.url}`);
if (values.open) Bun.spawn([process.platform === "darwin" ? "open" : "xdg-open", server.url.href], { stdout: "ignore", stderr: "ignore" });
