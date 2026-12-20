import { deepStrictEqual, equal, match } from "node:assert/strict";
import { mkdir, rm, writeFile } from "node:fs/promises";
import { homedir } from "node:os";
import { resolve } from "node:path";
import "./prepare-app";

const args = process.argv.slice(2);
if (args.length !== 2 || args[0] !== "--serial" || !/^[\w.:-]+$/.test(args[1])) {
  throw new Error("Usage: bun test/android/app.ts --serial SERIAL");
}
const serial = args[1];
const root = resolve(import.meta.dir, "../..");
const fixture = resolve(root, "test/fixtures/android-app/contracts");
const packageName = "com.vandam.ink.sdkcontracts";
const output = resolve(root, ".test-output/android-app", new Date().toISOString().replaceAll(":", "-") + `-${process.pid}`);
await mkdir(output, { recursive: true });
const lock = resolve(root, ".test-output", `android-${serial}.lock`);
const devicePort = 18765;
let phase = 1;
const requests: { path: string; method: string; bytes: number[]; contentType: string | null; fixtureHeader: string | null; authorization: string | null; cookie: string | null }[] = [];
const multipartRequests: unknown[] = [];
type SocketData = { connection?: boolean };
const connection = { opened: 0, openedBeforeEcho: 0, expected: 0, authorizations: [] as (string | null)[], received: [] as unknown[], sockets: new Set<Bun.ServerWebSocket<SocketData>>() };
const upload = [0, 255, 99, 97, 102, 195, 169];
const streamed = [0, 255, 13, 10, 226, 130, 172];
const server = Bun.serve<SocketData>({
  hostname: "127.0.0.1", port: 0,
  async fetch(request) {
    const path = new URL(request.url).pathname;
    if (path === "/connection") {
      connection.authorizations.push(request.headers.get("authorization"));
      return server.upgrade(request, { data: { connection: true }, headers: { "Sec-WebSocket-Protocol": "ink-contract" } }) ? undefined : new Response("Upgrade failed", { status: 400 });
    }
    if (path === "/connection-expected") return new Response(String(connection.expected));
    if (path === "/socket") return server.upgrade(request, { headers: { "Sec-WebSocket-Protocol": "ink-contract" } }) ? undefined : new Response("Upgrade failed", { status: 400 });
    if (path === "/multipart") {
      const form = await request.formData();
      const attachment = form.get("attachment") as File;
      multipartRequests.push({ caption: form.get("caption"), name: attachment.name, bytes: Array.from(new Uint8Array(await attachment.arrayBuffer())) });
      return new Response("multipart received");
    }
    requests.push({ path, method: request.method, bytes: Array.from(new Uint8Array(await request.arrayBuffer())),
      contentType: request.headers.get("content-type"), fixtureHeader: request.headers.get("x-ink-fixture"), authorization: request.headers.get("authorization"), cookie: request.headers.get("cookie") });
    if (path === "/download") return new Response(new Uint8Array([0, 17, 34, 51, 255, 13, 10]), { headers: { "content-type": "application/octet-stream", etag: '"fixture-v1"' } });
    if (path === "/stream-upload") return new Response("stream received");
    if (path === "/missing") return new Response("Missing fixture", { status: 404 });
    if (path === "/set-cookie") return new Response("cookie sent", { headers: { "set-cookie": "fixture=server; Path=/" } });
    if (path === "/cookies") return new Response(request.headers.get("cookie") ?? "no cookie");
    if (path === "/cross-origin") return new Response(null, { status: 302, headers: { location: `http://localhost:${devicePort}/credentials` } });
    if (path === "/credentials") return new Response(JSON.stringify({ authorization: request.headers.get("authorization"), cookie: request.headers.get("cookie") }));
    if (path === "/delayed") { await Bun.sleep(500); return new Response("late"); }
    if (path === "/phase") return new Response(String(phase));
    if (path === "/echo" || path === "/retained") return new Response(new Uint8Array(upload), { status: 201, headers: { "x-ink-reply": "received" } });
    if (path === "/redirect307") return new Response(null, { status: 307, headers: { location: "/retained" } });
    if (path === "/redirect303") return new Response(null, { status: 303, headers: { location: "/rewritten" } });
    if (path === "/rewritten") return new Response("GET without upload");
    if (path === "/stream") return new Response(new ReadableStream({
      start(controller) {
        controller.enqueue(new Uint8Array([0, 255, 13]));
        controller.enqueue(new Uint8Array([10, 226, 130, 172]));
        controller.close();
      },
    }));
    if (path === "/held") return new Response(new ReadableStream({ start(controller) { controller.enqueue(new Uint8Array([7])); } }));
    if (path === "/healthy") return new Response("ready after abort");
    return new Response("Unexpected fixture request", { status: 404 });
  },
  websocket: {
    open(socket) {
      if (!socket.data?.connection) return;
      connection.sockets.add(socket);
      socket.send(JSON.stringify({ kind: "welcome", count: ++connection.opened }));
    },
    close(socket) { connection.sockets.delete(socket); },
    message(socket, message) {
      if (!socket.data?.connection) { socket.send(message); return; }
      const command = JSON.parse(String(message));
      connection.received.push(command);
      if (command.kind === "echo" && !connection.openedBeforeEcho) connection.openedBeforeEcho = connection.opened;
      if (command.kind === "echo") socket.send(JSON.stringify({ kind: "echo", text: command.text }));
      else if (command.kind === "binary") socket.send(new Uint8Array([0, 255, 1, 2]));
      else if (command.kind === "close") socket.close(1012, "Restarting");
    },
  },
});

async function command(argv: string[], name: string, timeoutMs = 30_000, env = process.env) {
  const child = Bun.spawn(argv, { cwd: root, env, detached: true, stdout: "pipe", stderr: "pipe" });
  const timer = setTimeout(() => {
    try { process.kill(-child.pid, "SIGKILL"); }
    catch (error) {
      if (!(error instanceof Error && "code" in error && error.code === "ESRCH")) console.error(error);
    }
  }, timeoutMs);
  try {
    const [stdout, stderr, code] = await Promise.all([new Response(child.stdout).text(), new Response(child.stderr).text(), child.exited]);
    await writeFile(resolve(output, `${name}.log`), stdout + stderr);
    if (code !== 0) throw new Error(`${name} failed (${code}); see ${output}/${name}.log`);
    return stdout;
  } finally { clearTimeout(timer); }
}
const adb = (args: string[], name: string) => command(["adb", "-s", serial, ...args], name);
async function observe(expectedPhase: number): Promise<Record<string, unknown>> {
  await adb(["shell", "am", "start", "-W", "-S", "-n", `${packageName}/com.vandam.ink.MainActivity`], `launch-${expectedPhase}`);
  const deadline = Date.now() + 90_000;
  while (Date.now() < deadline) {
    const pid = (await adb(["shell", "pidof", packageName], `pid-${expectedPhase}`)).trim();
    if (pid) {
      const log = await adb(["logcat", "--pid", pid, "-d", "-v", "raw", "-s", "Ink:I"], `observations-${expectedPhase}`);
      const marker = log.split("\n").find(line => line.startsWith("INK_CONTRACT_RESULT "));
      if (marker) {
        const result = JSON.parse(marker.slice("INK_CONTRACT_RESULT ".length));
        await writeFile(resolve(output, `phase-${expectedPhase}.json`), JSON.stringify(result, null, 2) + "\n");
        equal(result.version, 1);
        equal(result.phase, expectedPhase);
        if (result.error) throw new Error(`Fixture failed: ${result.error}`);
        return result.details;
      }
    }
    await Bun.sleep(250);
  }
  throw new Error(`SDK phase ${expectedPhase} did not finish; see ${output}`);
}

let locked = false, installed = false, reversed = false;
const failures: string[] = [];
const errors: string[] = [];
let passed = 0;
function contract(name: string, verify: () => void) {
  try { verify(); passed++; console.log(`PASS ${name}`); }
  catch (error) { failures.push(name); console.error(`FAIL ${name}: ${error}`); }
}
try {
  if ((await adb(["shell", "getprop", "sys.boot_completed"], "boot")).trim() !== "1") throw new Error("Device has not completed boot.");
  await mkdir(lock); locked = true;
  const packages = await adb(["shell", "pm", "list", "packages", packageName], "existing-package");
  if (packages.split("\n").some(line => line.trim() === `package:${packageName}`)) throw new Error(`Refusing to replace existing fixture ${packageName}.`);
  const reverse = await adb(["reverse", "--list"], "existing-reverse");
  if (reverse.split("\n").some(line => line.split(/\s+/)[1] === `tcp:${devicePort}`)) throw new Error(`Device port ${devicePort} already has a reverse mapping.`);
  let javaHome = process.env.JAVA_HOME;
  if (!javaHome && process.platform === "darwin") javaHome = (await command(["/usr/libexec/java_home", "-v", "17"], "java-home")).trim();
  const sdk = process.env.ANDROID_HOME ?? process.env.ANDROID_SDK_ROOT ?? resolve(homedir(), "Library/Android/sdk");
  await command(["cargo", "run", "--profile", "ink-dev", "-p", "ink-cli", "--", "-C", fixture, "build", "--debug"], "build", 600_000,
    { ...process.env, JAVA_HOME: javaHome, ANDROID_HOME: sdk, INK_SDK_ROOT: root });
  const apk = resolve(fixture, ".ink/build/android/outputs/apk/debug/app-debug.apk");
  const entries = await command([resolve(javaHome!, "bin/jar"), "tf", apk], "apk-entries");
  contract("app Rust and Ink are packaged as one shared library", () => {
    deepStrictEqual(entries.split("\n").filter(name => name.endsWith(".so")), ["lib/arm64-v8a/libink_android.so"]);
  });
  await adb(["reverse", `tcp:${devicePort}`, `tcp:${server.port}`], "reverse"); reversed = true;
  await adb(["install", apk], "install"); installed = true;
  const first = await observe(1);
  // Leave the app: the foreground service keeps the background handlers receiving.
  await adb(["shell", "input", "keyevent", "KEYCODE_HOME"], "leave-app");
  await Bun.sleep(15_000);
  const away = await (async () => {
    const pid = (await adb(["shell", "pidof", packageName], "pid-away")).trim();
    const services = await adb(["shell", "dumpsys", "activity", "services", packageName], "services-away");
    for (const socket of connection.sockets) socket.send(JSON.stringify({ kind: "push", text: "while away" }));
    const deadline = Date.now() + 15_000;
    while (Date.now() < deadline) {
      const log = await adb(["logcat", "--pid", pid, "-d", "-v", "raw", "-s", "InkWorker:I"], "push-away");
      if (log.includes("INK_CONNECTION_PUSH while away")) return { delivered: true, foreground: services.includes("InkConnectionService") && services.includes("isForeground=true") };
      await Bun.sleep(250);
    }
    return { delivered: false, foreground: services.includes("InkConnectionService") && services.includes("isForeground=true") };
  })();
  connection.expected = connection.opened + 1;
  phase = 2;
  await adb(["shell", "am", "force-stop", packageName], "stop-between-phases");
  const reopened = await observe(2);
  contract("app Rust JNI exports load from the combined Ink library", () => equal(first.rustPackaging, "31415"));
  contract("store migration decodes and commits the upgraded value", () => {
    equal(first.migrated, 42); equal(first.migrations, 1); equal(first.committedMigration, 42);
  });
  contract("competing SDK updates preserve both increments", () => equal(first.concurrent, 44));
  contract("sibling SDK subscriptions see committed data", () => equal(first.subscribed, 44));
  contract("older SDK store cannot read a newer schema", () => match(String(first.downgrade), /uses a newer version/));
  contract("stored migration and updates survive process restart", () => { equal(reopened.persisted, 44); equal(reopened.migrations, 0); });
  contract("public fetch transfers exact binary request and response bytes", () => {
    deepStrictEqual(first.echo, { status: 201, header: "received", bytes: upload });
    const echo = requests.find(request => request.path === "/echo");
    equal(echo?.method, "POST"); equal(echo?.fixtureHeader, "binary"); deepStrictEqual(echo?.bytes, upload);
  });
  contract("307 redirect replays the upload and preserves POST", () => {
    deepStrictEqual(first.redirect307, { redirected: true, url: `http://127.0.0.1:${devicePort}/retained`, bytes: upload });
    const initial = requests.find(request => request.path === "/redirect307");
    equal(initial?.method, "POST"); deepStrictEqual(initial?.bytes, upload);
    const retained = requests.find(request => request.path === "/retained");
    equal(retained?.method, "POST"); deepStrictEqual(retained?.bytes, upload);
  });
  contract("303 redirect rewrites POST and removes body headers", () => {
    deepStrictEqual(first.redirect303, { redirected: true, body: "GET without upload" });
    const initial = requests.find(request => request.path === "/redirect303");
    equal(initial?.method, "POST"); deepStrictEqual(initial?.bytes, [100, 105, 115, 99, 97, 114, 100, 32, 109, 101]);
    match(initial?.contentType ?? "", /^text\/plain;\s*charset=utf-8$/i);
    const rewritten = requests.find(request => request.path === "/rewritten");
    equal(rewritten?.method, "GET"); deepStrictEqual(rewritten?.bytes, []); equal(rewritten?.contentType, null);
  });
  contract("response reader preserves binary bytes and reaches EOF", () => deepStrictEqual(first.stream, { bytes: streamed, bodyUsed: true }));
  contract("abort rejects body reads and later requests still work", () => {
    deepStrictEqual(first.beforeAbort, [7]); equal(first.abort, "fixture-abort"); equal(first.recovered, "ready after abort");
  });
  contract("pre-aborted public fetch never reaches the server", () => {
    equal(first.preAbort, "before-send"); equal(requests.filter(request => request.path === "/must-not-arrive").length, 0);
  });
  contract("manual and error redirect policies remain observable", () => {
    deepStrictEqual(first.manual, { status: 303, location: "/rewritten", redirected: false });
    match(String(first.redirectError), /redirect was not allowed/);
  });
  contract("HTTP error statuses return readable responses", () => deepStrictEqual(first.missing, { status: 404, ok: false, text: "Missing fixture" }));
  contract("requests do not persist cookies and cross-origin redirects strip credentials", () => {
    equal(first.cookies, "no cookie"); deepStrictEqual(JSON.parse(String(first.crossOrigin)), { authorization: null, cookie: null });
    const initial = requests.find(request => request.path === "/cross-origin");
    equal(initial?.authorization, "Bearer fixture"); equal(initial?.cookie, "fixture=1");
  });
  contract("public timeout aborts a pending HTTP response", () => equal(first.timeout, "TimeoutError"));
  contract("stream request bodies preserve binary upload bytes", () => {
    equal(first.uploadStream, "stream received"); deepStrictEqual(requests.find(request => request.path === "/stream-upload")?.bytes, [0, 13, 255, 226, 130, 172]);
  });
  contract("durable downloads deduplicate jobs and expose exact managed-file bytes", () => {
    deepStrictEqual(first.download, { duplicate: true, received: 7, total: 7, bytes: [0, 17, 34, 51, 255, 13, 10] });
  });
  contract("downloads accept more than 1,024 jobs and keep key conflicts", () => {
    const bulk = first.bulkDownloads as { count: number; conflict: string; removed: string };
    equal(bulk.count, 1_100); match(bulk.conflict, /Download key already identifies different content/); match(bulk.removed, /Download not found/);
  });
  contract("multipart uploads retain native-file slices and UTF-8 text", () => {
    equal(first.multipart, "multipart received"); deepStrictEqual(multipartRequests, [{ caption: "café", name: "slice.bin", bytes: [17, 34, 51, 255] }]);
  });
  contract("WebSockets negotiate protocols, echo text and binary, and close cleanly", () => {
    deepStrictEqual(first.socket, { protocol: "ink-contract", messages: ["café", [0, 255, 13, 10]], code: 1000, reason: "Finished", clean: true });
  });
  contract("connections run handlers in the background runtime with secure-store credentials", () => {
    const result = first.connection as { open: { status: string; foreground: boolean; error: unknown }; log: string[] };
    deepStrictEqual(result.open, { status: "open", foreground: true, error: null });
    deepStrictEqual(connection.authorizations.slice(0, 4), Array(4).fill("Bearer fixture-token"));
    deepStrictEqual(result.log.slice(0, 4), ["connect:0", "open:ink-contract", "welcome:1", "echo:café"]);
  });
  contract("connection start is idempotent and handlers send in order", () => {
    equal(connection.openedBeforeEcho, 1);
    deepStrictEqual(connection.received.slice(0, 4), [{ kind: "hello" }, { kind: "echo", text: "café" }, { kind: "binary" }, { kind: "close" }]);
  });
  contract("connections decode binary frames and recover after the server closes", () => {
    const log = (first.connection as { log: string[] }).log;
    const close = log.indexOf("close:1012:Restarting");
    equal(log.includes("binary:0,255,1,2"), true);
    equal(close > log.indexOf("binary:0,255,1,2"), true);
    equal(log.indexOf("welcome:2") > close, true);
    equal(log.slice(close + 1).some(entry => /^connect:[1-9]/.test(entry)), true);
  });
  contract("reconnect, stop and offline sends follow the connection intent", () => {
    const result = first.connection as { stopped: string; offlineSend: string; log: string[]; statuses: string[] };
    equal(result.log.includes("welcome:3"), true);
    equal(result.stopped, "stopped");
    equal(result.offlineSend, "Connection is not open");
    equal(result.log.includes("echo:lost"), false);
    equal(result.log.includes("welcome:4"), true);
    const lifecycle = result.statuses.filter(status => status === "open" || status === "stopped").filter((status, index, all) => status !== all[index - 1]);
    deepStrictEqual(lifecycle, ["stopped", "open", "stopped", "open"]);
  });
  contract("the foreground service keeps handlers receiving after leaving the app", () => deepStrictEqual(away, { delivered: true, foreground: true }));
  contract("started connections are restored after the process stops", () => {
    deepStrictEqual(reopened.restoredConnection, { status: "open", push: true, stopped: "stopped" });
  });
  console.log(`${passed} pass\n${failures.length} fail`);
  if (failures.length) process.exitCode = 1;
} catch (error) {
  errors.push(String(error)); console.error(error); process.exitCode = 1;
} finally {
  server.stop(true);
  if (installed) try { await adb(["uninstall", packageName], "uninstall"); } catch (error) { errors.push(String(error)); console.error(error); process.exitCode = 1; }
  if (reversed) try { await adb(["reverse", "--remove", `tcp:${devicePort}`], "remove-reverse"); } catch (error) { errors.push(String(error)); console.error(error); process.exitCode = 1; }
  if (locked) await rm(lock, { recursive: true, force: true });
  await writeFile(resolve(output, "requests.json"), JSON.stringify(requests, null, 2) + "\n");
  await writeFile(resolve(output, "result.json"), JSON.stringify({ passed, failures, errors }, null, 2) + "\n");
}
