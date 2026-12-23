// A compiled app carries only the parts of the web runtime that it can reach. Each app here uses it in one
// way and is bundled as a release is, then run by Bun with a stand-in for Ink's native calls.
import { expect, test } from "bun:test";
import { mkdir, mkdtemp, rm, symlink, writeFile } from "node:fs/promises";
import { dirname, resolve } from "node:path";

const repository = resolve(import.meta.dir, "../..");

// What the Rust and Kotlin halves answer with, over a local server.
const host = `
// The app replaces the globals which Bun also has.
const realFetch = fetch, RealURL = URL, RealResponse = Response, RealBlob = Blob;
const server = Bun.serve({ port: 0, async fetch(request) {
  const { pathname } = new RealURL(request.url), sent = await request.text();
  if (pathname === "/json") return RealResponse.json({ n: 1 }, { headers: { "x-name": "ink" } });
  if (pathname === "/text") return new RealResponse("plain words", { headers: { "content-type": "text/plain" } });
  if (pathname === "/form") return new RealResponse("a=1&b=two+words", { headers: { "content-type": "application/x-www-form-urlencoded" } });
  if (pathname === "/moved" || pathname === "/kept") return new RealResponse(null, { status: pathname === "/moved" ? 302 : 307, headers: { location: "/echo" } });
  return RealResponse.json({ method: request.method, type: request.headers.get("content-type")?.replace(/----ink-[a-z0-9]+-[a-z0-9]+/, "B") ?? null, sent: sent.replace(/----ink-[a-z0-9]+-[a-z0-9]+/g, "B") });
} });
globalThis.base = "http://localhost:" + server.port;
let next = 0;
const uploads = new Map(), streams = new Map();
const names = ["protocol", "username", "password", "host", "hostname", "port", "pathname", "search", "hash"];
globalThis.__inkUrl = (operation, input, against) => {
  try {
    if (!operation) return new RealURL(input, against).href;
    const url = new RealURL(against);
    url[names[operation - 1]] = input;
    return url.href;
  } catch { return null; }
};
globalThis.__inkNextId = () => ++next;
const answer = async ({ operation, payload }, bytes) => {
  switch (operation) {
    case "stream-upload-open": { const id = "u" + ++next; uploads.set(id, []); return [id]; }
    case "stream-upload-write": uploads.get(payload.upload).push(bytes.slice()); return [""];
    case "stream-upload-close": return [""];
    case "stream-open": {
      const response = await realFetch(payload.url, { method: payload.method, headers: payload.headers, redirect: "manual",
        body: payload.upload ? new RealBlob(uploads.get(payload.upload)) : undefined });
      const id = "s" + ++next;
      streams.set(id, [new Uint8Array(await response.arrayBuffer())]);
      return [JSON.stringify({ status: response.status, statusText: response.statusText, url: payload.url, headers: [...response.headers], stream: id })];
    }
    case "stream-read-bytes": {
      const chunk = streams.get(payload.stream).shift();
      return [JSON.stringify({ done: !chunk?.length }), chunk];
    }
    case "stream-close": return [""];
    default: throw Error("unexpected call " + operation);
  }
};
const post = (message, bytes) => {
  if (message.type === "done") { console.log(JSON.stringify(message.value)); server.stop(true); return; }
  if (message.type !== "call") return;
  answer(message, bytes).then(([value, data]) => __inkReceive({ type: "result", id: message.id, value }, data),
    error => __inkResolveNativeResult(message.id, undefined, "host", String(error)));
};
globalThis.__inkPost = post;
globalThis.__inkPostBytes = post;
`;

async function run(body: string): Promise<unknown> {
  const output = resolve(repository, ".test-output");
  await mkdir(output, { recursive: true });
  const root = await mkdtemp(resolve(output, "web-runtime-"));
  try {
    await mkdir(resolve(root, "node_modules/@ink"), { recursive: true });
    for (const [name, path] of [
      ["ink", resolve(repository, "packages/ink")],
      ["@ink/network", resolve(repository, "packages/network")],
      ["react", dirname(Bun.resolveSync("react/package.json", resolve(repository, "packages/ink")))],
      ["typescript", dirname(Bun.resolveSync("typescript/package.json", repository))],
    ] as const) await symlink(path, resolve(root, "node_modules", name));
    await writeFile(resolve(root, "package.json"), '{"name":"web-runtime","private":true}\n');
    await writeFile(resolve(root, "tsconfig.json"), '{"compilerOptions":{"noEmit":true},"files":["entry.js"]}\n');
    await writeFile(resolve(root, "entry.js"), `import "@ink/network";
(async () => { ${body} })().then(value => __inkPost({ type: "done", value }), error => __inkPost({ type: "done", value: String(error.stack) }));
`);
    const app = resolve(root, "app.js");
    const bundle = Bun.spawn([process.execPath, "--no-env-file", resolve(repository, "crates/ink-compiler/src/bundle-javascript.js"),
      root, resolve(root, "entry.js"), app, "native"], { cwd: root, stdout: "pipe", stderr: "pipe" });
    if (await bundle.exited) throw new Error(await new Response(bundle.stderr).text());
    await writeFile(resolve(root, "run.js"), `${host}\n(0, eval)(await Bun.file(${JSON.stringify(app)}).text());\n`);
    const child = Bun.spawn([process.execPath, resolve(root, "run.js")], { stdout: "pipe", stderr: "pipe", timeout: 20_000 });
    const [code, stdout, stderr] = await Promise.all([child.exited, new Response(child.stdout).text(), new Response(child.stderr).text()]);
    if (code || !stdout) throw new Error(stderr || "the app did not answer");
    return JSON.parse(stdout);
  } finally { await rm(root, { recursive: true, force: true }); }
}

const echo = (method: string, type: string | null, sent: string) => ({ method, type, sent });
const apps: [string, string, unknown][] = [
  ["JSON and headers", `const response = await fetch(base + "/json", { signal: new AbortController().signal });
    return [response.status, response.ok, await response.json(), Object.fromEntries(response.headers)["x-name"]];`, [200, true, { n: 1 }, "ink"]],
  ["a body read once", `const response = await fetch(base + "/text");
    return [await response.text(), response.bodyUsed, await response.text().catch(error => error.name)];`, ["plain words", true, "TypeError"]],
  ["a reader", `const reader = (await fetch(base + "/text")).body.getReader(); let text = "";
    for (;;) { const { value, done } = await reader.read(); if (done) return text; text += new TextDecoder().decode(value); }`, "plain words"],
  ["iteration over a body", `const response = await fetch(base + "/text"); let size = 0;
    for await (const chunk of response.body) size += chunk.length;
    return [size, response.bodyUsed];`, [11, true]],
  ["a clone", `const response = await fetch(base + "/text"), copy = response.clone();
    return [await response.text(), await copy.text()];`, ["plain words", "plain words"]],
  ["a blob", `const blob = await (await fetch(base + "/text")).blob();
    return [blob.size, blob.type, await blob.text()];`, [11, "text/plain", "plain words"]],
  ["a form answered", `return [...await (await fetch(base + "/form")).formData()];`, [["a", "1"], ["b", "two words"]]],
  ["a string sent", `return (await fetch(base + "/echo", { method: "post", body: "hi" })).json();`, echo("POST", "text/plain;charset=UTF-8", "hi")],
  ["a blob sent", `return (await fetch(base + "/echo", { method: "PUT", body: new Blob(["ab", "c"], { type: "a/b" }) })).json();`, echo("PUT", "a/b", "abc")],
  ["search parameters sent", `return (await fetch(base + "/echo", { method: "POST", body: new URLSearchParams({ q: "a b" }) })).json();`,
    echo("POST", "application/x-www-form-urlencoded;charset=UTF-8", "q=a+b")],
  ["a form sent", `const form = new FormData(); form.append("a", "1");
    return (await fetch(base + "/echo", { method: "POST", body: form })).json();`,
    echo("POST", "multipart/form-data; boundary=B", '--B\r\nContent-Disposition: form-data; name="a"\r\n\r\n1\r\n--B--\r\n')],
  ["a request sent", `const request = new Request(base + "/echo", { method: "POST", body: "one" });
    return (await fetch(request)).json();`, echo("POST", "text/plain;charset=UTF-8", "one")],
  // A request given where the options go hands over its body, though the app never reads `body`.
  ["a request given as the options", `const request = new Request(base + "/echo", { method: "POST", body: "two" });
    return (await fetch(base + "/echo", request)).json();`, echo("POST", "text/plain;charset=UTF-8", "two")],
  ["redirects", `const send = async path => (await fetch(base + path, { method: "POST", body: "x" })).json();
    return [await send("/moved"), await send("/kept")];`, [echo("GET", null, ""), echo("POST", "text/plain;charset=UTF-8", "x")]],
  ["a response made here", `const response = Response.json({ a: [1] });
    return [await response.json(), response.headers.get("content-type")];`, [{ a: [1] }, "application/json"]],
  // As `ky` and `ofetch` do: the methods are named by the keys of an object.
  ["methods named by a list", `const types = { json: "application/json", text: "text/*", arrayBuffer: "*/*" };
    const sizes = [];
    for (const [type] of Object.entries(types)) { const value = await (await fetch(base + "/json"))[type](); sizes.push(value.byteLength ?? value.length ?? value.n); }
    return sizes;`, [1, 7, 7]],
  ["an address alone", `const url = new URL("b?c=1#d", "https://a.test/x/"); return [url.href, url.host, url.pathname];`,
    ["https://a.test/x/b?c=1#d", "a.test", "/x/b"]],
  // The parameters are read from what `search` was set to, however late they are asked for.
  ["parameters after the search is set", `const url = new URL("https://a.test/"); url.search = "?q=a b\\t&r"; url.hash = "h";
    return [url.search, [...url.searchParams], (url.href = "https://a.test/?z=2", url.searchParams.get("z"))];`,
    ["?q=a%20b&r", [["q", "a b\t"], ["r", ""]], "2"]],
  ["a blob as a stream", `const reader = new Blob(["ab"]).stream().getReader();
    return [...(await reader.read()).value];`, [97, 98]],
];

test.each(apps)("an app with %s behaves as with the whole web runtime", async (_, body, expected) => {
  expect(await run(body)).toEqual(expected);
}, 60_000);
