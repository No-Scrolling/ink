import { deepStrictEqual, equal, match, ok } from "node:assert/strict";
import { appendFile, cp, mkdir, readdir, rm, symlink, writeFile } from "node:fs/promises";
import { homedir } from "node:os";
import { resolve } from "node:path";
import { parseArgs } from "node:util";
import { limitedTo, lockDevice, withTurns } from "../turns";
import "./prepare-app";

const { values: { serial, engine } } = parseArgs({
  options: { serial: { type: "string" }, engine: { type: "string", default: "compiled" } },
});
if (!serial || !/^[\w.:-]+$/.test(serial) || (engine !== "quickjs" && engine !== "compiled")) {
  throw new Error("Usage: bun test/android/app.ts --serial SERIAL [--engine compiled|quickjs]");
}
// Only a release build compiles the app.
const compiled = engine === "compiled";
const root = resolve(import.meta.dir, "../..");
const fixture = resolve(root, "test/fixtures/android-app/contracts");
const packageName = "com.vandam.ink.sdkcontracts";
const output = resolve(root, ".test-output/android-app", new Date().toISOString().replaceAll(":", "-") + `-${process.pid}`);
await mkdir(output, { recursive: true });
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
    if (path.startsWith("/clock/")) { await setClock(path.slice("/clock/".length)); return new Response("set"); }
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
/** Sets the device's 24-hour switch, which `unset` leaves to its language. */
const setClock = (value: string) => adb(["shell", "settings", ...value === "unset" ? ["delete", "system", "time_12_24"] : ["put", "system", "time_12_24", value]], `clock-${value}`);
async function appProcess(name: string) {
  // pidof fails when there is no process.
  return (await adb(["shell", `pidof ${packageName} || true`], name)).trim();
}

/** Waits for the worker of a process other than `previous`, started by Android, to finish a job. */
async function workerFinished(key: string, previous: string) {
  const deadline = Date.now() + 120_000;
  while (Date.now() < deadline) {
    const pid = await appProcess(`worker-pid-${key}`);
    if (pid && pid !== previous) {
      const log = await adb(["logcat", `--pid=${pid}`, "-d", "-v", "raw", "-s", "InkWorker:I"], `worker-${key}`);
      if (log.includes(`Task ${key} returned {"status":"success"}`)) return;
    }
    await Bun.sleep(500);
  }
  throw new Error(`Job ${key} did not finish in a new process; see ${output}`);
}

async function build(app: string, argv: string[], name: string, env: Record<string, string> = {}) {
  await withTurns(4, async () => {
    const limited = { ...process.env, ...limitedTo(4), ...toolchain };
    await command(["cargo", "build", "--profile", "ink-dev", "-p", "ink-cli"], `${name}-cli`, 900_000, limited);
    await command([resolve(root, "target/ink-dev/ink"), "-C", app, "build", ...argv], name, 900_000, { ...limited, INK_SDK_ROOT: root, ...env });
  });
  const directory = resolve(app, ".ink/build/android/outputs/apk", argv.includes("--debug") ? "debug" : "release");
  return resolve(directory, (await readdir(directory)).find(file => file.endsWith(".apk"))!);
}

/** A copy of an app which releases sign with a key made for this run. */
async function releaseCopy(source: string, name: string) {
  const app = resolve(root, ".test-output/android-app", `${name}-${serial}`);
  await rm(app, { recursive: true, force: true });
  await cp(source, app, { recursive: true, filter: path => !/\/(\.ink|dist|node_modules)$/.test(path) });
  await symlink(resolve(source, "node_modules"), resolve(app, "node_modules"));
  const keystore = resolve(output, `${name}.jks`), password = "throwaway";
  const keytool = resolve(toolchain.JAVA_HOME, "bin/keytool");
  await command([keytool, "-genkeypair", "-keystore", keystore, "-storepass", password, "-alias", "app",
    "-keyalg", "RSA", "-keysize", "2048", "-validity", "1", "-dname", "CN=Ink contracts"], `keystore-${name}`);
  const listing = await command([keytool, "-list", "-v", "-keystore", keystore, "-storepass", password, "-alias", "app"], `certificate-${name}`);
  const fingerprint = listing.match(/SHA256: ([0-9A-F:]+)/)![1];
  await appendFile(resolve(app, "ink.toml"),
    `\n[signing]\nkeystore = ${JSON.stringify(keystore)}\nkey_alias = "app"\ncertificate_sha256 = "${fingerprint}"\n`);
  return { app, keystore, password };
}

/** What a library's linker wrote to tell it from every other. */
function buildId(library: Buffer) {
  const at = library.indexOf("\x03\0\0\0GNU\0");
  ok(at > 0, "the library has a build ID");
  return library.subarray(at + 8, at + 8 + library.readUInt32LE(at - 4)).toString("hex");
}

/** Runs the app's one queued job now, which must be waiting as long as it asked to. */
async function runQueuedJob(latency: string, name: string) {
  const jobs = await adb(["shell", "dumpsys", "jobscheduler", packageName], `jobs-${name}`);
  const ids = [...new Set([...jobs.matchAll(/JOB ink\.javascript:u\d+a\d+\/(\d+):/g)].map(match => match[1]!))];
  equal(ids.length, 1, `one queued job is waiting: ${name}`);
  ok(jobs.includes(`Minimum latency: ${latency}`), `the job waits ${latency}: ${name}`);
  await adb(["shell", "cmd", "jobscheduler", "run", "-f", "-n", "ink.javascript", packageName, ids[0]!], `run-${name}`);
}

async function observe(expectedPhase: number): Promise<Record<string, unknown>> {
  await adb(["shell", "am", "start", "-W", "-S", "-n", `${packageName}/com.vandam.ink.MainActivity`], `launch-${expectedPhase}`);
  const deadline = Date.now() + 150_000;
  while (Date.now() < deadline) {
    const pid = await appProcess(`pid-${expectedPhase}`);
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

let unlock: (() => void) | undefined, installed = false, reversed = false, clock: string | undefined;
const toolchain = {
  JAVA_HOME: process.env.JAVA_HOME ?? "",
  ANDROID_HOME: process.env.ANDROID_HOME ?? process.env.ANDROID_SDK_ROOT ?? resolve(homedir(), "Library/Android/sdk"),
};
const failures: string[] = [];
const errors: string[] = [];
let passed = 0;
function contract(name: string, verify: () => void) {
  try { verify(); passed++; console.log(`PASS ${name}`); }
  catch (error) { failures.push(name); console.error(`FAIL ${name}: ${error}`); }
}
try {
  if ((await adb(["shell", "getprop", "sys.boot_completed"], "boot")).trim() !== "1") throw new Error("Device has not completed boot.");
  unlock = await lockDevice(serial);
  const packages = await adb(["shell", "pm", "list", "packages", packageName], "existing-package");
  if (packages.split("\n").some(line => line.trim() === `package:${packageName}`)) throw new Error(`Refusing to replace existing fixture ${packageName}.`);
  const reverse = await adb(["reverse", "--list"], "existing-reverse");
  if (reverse.split("\n").some(line => line.split(/\s+/)[1] === `tcp:${devicePort}`)) throw new Error(`Device port ${devicePort} already has a reverse mapping.`);
  if (!toolchain.JAVA_HOME && process.platform === "darwin") {
    toolchain.JAVA_HOME = (await command(["/usr/libexec/java_home", "-v", "17"], "java-home")).trim();
  }
  let apk: string, previous: string | undefined, symbols: string | undefined;
  if (compiled) {
    const { app, keystore, password } = await releaseCopy(fixture, "fixture");
    // The install which the release updates, as a release made before apps were compiled: it runs
    // JavaScript and keeps a copy of its worker for each queued job.
    previous = resolve(output, "previous.apk");
    await cp(await build(app, ["--debug"], "build-previous", { INK_PUBLIC_BUILD: "previous" }), previous);
    await command([resolve(toolchain.ANDROID_HOME, "build-tools", (await readdir(resolve(toolchain.ANDROID_HOME, "build-tools"))).sort().at(-1)!, "apksigner"),
      "sign", "--ks", keystore, "--ks-pass", `pass:${password}`, previous], "sign-previous", 30_000, { ...process.env, ...toolchain });
    apk = await build(app, [], "build", { INK_KEYSTORE_PASSWORD: password });
    symbols = resolve(app, "dist/symbols", (await readdir(resolve(app, "dist/symbols")))[0]!, "libink_android.so");
  } else apk = await build(fixture, ["--debug"], "build");
  // The template uses all that Ink offers, and a release is refused if it holds anything Ink does not expect.
  // It builds while the device is busy, but not beside the build above, which locks the same Cargo directory.
  const refused = compiled ? releaseCopy(resolve(root, "examples/light-template"), "template")
    .then(({ app, password }) => build(app, [], "build-template", { INK_KEYSTORE_PASSWORD: password, INK_QUICK_PACKAGE: "1" })).then(() => null, String) : null;
  const entries = await command([resolve(toolchain.JAVA_HOME, "bin/jar"), "tf", apk], "apk-entries");
  contract("app Rust and Ink are packaged as one shared library", () => {
    deepStrictEqual(entries.split("\n").filter(name => name.endsWith(".so")), ["lib/arm64-v8a/libink_android.so"]);
  });
  if (compiled) contract("the release ships no JavaScript", () => {
    deepStrictEqual(entries.split("\n").filter(name => name.endsWith(".js")), []);
  });
  if (compiled) contract("the release leaves out what only the build reads", () => {
    deepStrictEqual(entries.split("\n").filter(name => /^META-INF\/|capabilities/.test(name)), []);
  });
  if (symbols) {
    const packaged = await Bun.$`unzip -p ${apk} lib/arm64-v8a/libink_android.so`.quiet().then(result => result.stdout);
    const kept = Buffer.from(await Bun.file(symbols).bytes());
    contract("the release keeps the symbols which match its library", () => {
      ok(packaged.indexOf(".symtab") < 0 && kept.indexOf(".symtab") > 0);
      equal(buildId(packaged), buildId(kept));
    });
  }
  await adb(["reverse", `tcp:${devicePort}`, `tcp:${server.port}`], "reverse"); reversed = true;
  clock = (await adb(["shell", "settings", "get", "system", "time_12_24"], "clock")).trim();
  await adb(["install", previous ?? apk], "install"); installed = true;
  await adb(["shell", "appops", "set", packageName, "SYSTEM_ALERT_WINDOW", "allow"], "allow-overlays");
  if (previous) {
    phase = 0;
    await observe(0);
    await adb(["install", "-r", apk], "update");
    // The update kept the job, whose retry is an hour away.
    await runQueuedJob("+1h0m0s0ms", "upgraded");
    await workerFinished("upgraded", "");
    phase = 1;
  }
  const first = await observe(1);
  // The last job is waiting to be retried. Android must start a process for it.
  await adb(["shell", "input", "keyevent", "HOME"], "leave-app");
  const scheduling = await appProcess("pid-before-kill");
  // Android refuses to kill the app until it has finished leaving the screen.
  const killed = Date.now() + 15_000;
  while (await appProcess("pid-after-kill") === scheduling) {
    if (Date.now() > killed) throw new Error("Android did not kill the app");
    await adb(["shell", "am", "kill", packageName], "kill-process");
    await Bun.sleep(250);
  }
  // Left alone, Android can take a minute to run it.
  await runQueuedJob("+20s0ms", "later");
  await workerFinished("later", scheduling);
  phase = 2;
  await adb(["shell", "am", "force-stop", packageName], "stop-between-phases");
  await adb(["shell", "cmd", "locale", "set-app-locales", packageName, "--user", "0", "--locales", "sv-SE"], "speak-swedish");
  const reopened = await observe(2);
  phase = 3;
  await adb(["shell", "am", "force-stop", packageName], "stop-before-connections");
  const connected = await observe(3);
  // Leave the app: the foreground service keeps the background handlers receiving.
  await adb(["shell", "input", "keyevent", "KEYCODE_HOME"], "leave-connected-app");
  await Bun.sleep(15_000);
  const away = await (async () => {
    const pid = await appProcess("pid-away");
    const services = await adb(["shell", "dumpsys", "activity", "services", packageName], "services-away");
    const foreground = services.includes("InkConnectionService") && services.includes("isForeground=true");
    for (const socket of connection.sockets) socket.send(JSON.stringify({ kind: "push", text: "while away" }));
    const deadline = Date.now() + 15_000;
    while (Date.now() < deadline) {
      const log = await adb(["logcat", "--pid", pid, "-d", "-v", "raw", "-s", "InkWorker:I"], "push-away");
      if (log.includes("INK_CONNECTION_PUSH while away")) return { delivered: true, foreground };
      await Bun.sleep(250);
    }
    return { delivered: false, foreground };
  })();
  connection.expected = connection.opened + 1;
  phase = 4;
  await adb(["shell", "am", "force-stop", packageName], "stop-between-connections");
  const restored = await observe(4);
  /** What `ink trace` makes of the app's log once it has what is expected. */
  const traced = async (name: string, complete: RegExp) => {
    const device = ["cargo", "run", "--profile", "ink-dev", "-p", "ink-cli", "--", "-C", resolve(root, ".test-output/android-app", `fixture-${serial}`), "trace", "--device", serial];
    for (const deadline = Date.now() + 60_000; ; await Bun.sleep(1_000)) {
      const log = await command(device, `trace-${name}`, 60_000, { ...process.env, ...toolchain, INK_SDK_ROOT: root }).catch(() => "");
      if (complete.test(log)) return log;
      if (Date.now() > deadline) throw new Error(`The log never had ${complete}; see ${output}`);
    }
  };
  const breaks = async (next: number, name: string, complete: RegExp) => {
    phase = next;
    await adb(["shell", "am", "force-stop", packageName], `stop-before-${name}`);
    await adb(["shell", "am", "start", "-W", "-S", "-n", `${packageName}/com.vandam.ink.MainActivity`], `launch-${name}`);
    return traced(name, complete);
  };
  const broken = compiled ? {
    errors: await breaks(5, "errors", /Unhandled promise rejection[^]*at rejectFixture/),
    memory: await breaks(6, "memory", /out of memory\n.*at /),
    panic: await breaks(7, "panic", /SIGTRAP[^]*#00.*\n/),
    segfault: await breaks(8, "segfault", /SIGSEGV[^]*#00.*\n/),
  } : null;
  const templateRefused = await refused;
  if (compiled) contract("an app which uses every part of Ink builds as a release", () => equal(templateRefused, null));
  // UTS #46 as the URL Standard applies it: nontransitional, hyphens and lengths allowed, bidi and joiners checked.
  contract("domain names beyond ASCII follow the URL Standard", () => deepStrictEqual(first.hosts, [
    "xn--mnchen-3ya.de", "xn--fa-hia.de", "xn--zca.de", "lookout.net", "-x.xn--zca", `${"a".repeat(64)}.xn--zca`, "a..xn--zca.",
    null, null, null]));
  const zone = (await adb(["shell", "getprop", "persist.sys.timezone"], "time-zone")).trim();
  contract("dates, times in other zones and money follow the locale", () => deepStrictEqual(first.formatted, [
    "1 May 2026", "09:05", "-£1,234.50", "morgen", "5/1/2026, 6:35:09 PM", "2569", zone]));
  contract("times follow the device's 24-hour setting as it changes, unless the app chooses", () => deepStrictEqual(first.clocks, [
    ["13:05", "1:05 PM", "13:05", "1:05 PM", "13:05", "en-US", "h23"],
    ["1:05 PM", "1:05 PM", "13:05", "1:05 PM", "13:05", "en-US", "h12"],
    ["1:05 PM", "1:05 PM", "13:05", "1:05 PM", "13:05", "en-US", "h12"]]));
  contract("names sort by the device's Unicode data", () => deepStrictEqual(first.sorted, {
    names: "adam Adam Edith Édith élan Öst zoe Zoe", swedish: "orm zebra åska ängel öl", taiwan: "一 丁 丙", differences: [] }));
  contract("names sort by the language the app is set to", () => equal(reopened.swedish, "a z å ö"));
  contract("app Rust JNI exports load from the combined Ink library", () => equal(first.rustPackaging, "31415"));
  contract("native adapters receive text as it is and other payloads as JSON", () =>
    deepStrictEqual(first.nativePayloads, ["", 'a "quoted"\nline', '{"text":"é 😀"}', "null"]));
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
  contract("clipboard, connectivity and accounts work in an app which imports them", () => {
    equal(first.clipboard, 'a "quoted"\nline'); match(String(first.connection), /^(connected|offline)$/);
    deepStrictEqual(first.account, { status: "ready", data: { status: "signed-out" } });
  });
  contract("a stored secret survives process restart", () => equal(reopened.secret, "café"));
  contract("WebSockets negotiate protocols, echo text and binary, and close cleanly", () => {
    deepStrictEqual(first.socket, { protocol: "ink-contract", messages: ["café", [0, 255, 13, 10]], code: 1000, reason: "Finished", clean: true });
  });
  contract("a worker runs a job with its input and reaches the network", () => {
    deepStrictEqual((first.echoes as unknown[])[1], { input: "café", reply: "ready after abort" });
  });
  contract("a job asking to be retried runs again", () => equal(first.attempts, 2));
  contract("a failed job reports its reason", () => equal(first.failed, "fixture-failure"));
  contract("cancelling a worker which waits, or never yields, lets the next job run", () => {
    deepStrictEqual((first.echoes as { input: string }[]).map(echo => echo.input), ["beside overlay", "café", "after wait", "after spin"]);
  });
  contract("a queued retry outlives its process", () => deepStrictEqual(reopened.later, ["current", "current"]));
  if (compiled) contract("a job queued before an update runs the updated worker", () => {
    deepStrictEqual(reopened.upgraded, ["previous", "current"]);
  });
  contract("an overlay runs beside the app and its worker", () => {
    deepStrictEqual(first.visible, { visible: true, id: "contract.panel" });
    deepStrictEqual(first.hidden, { visible: false, id: null });
    deepStrictEqual((first.overlay as unknown[]).slice(0, 2), [
      { label: "first", mounts: 1, reply: "ready after abort" }, { label: "second", mounts: 1, reply: "ready after abort" },
    ]);
  });
  contract("a reopened overlay starts a new runtime", () => {
    deepStrictEqual((first.overlay as unknown[])[2], { label: "reopened", mounts: 1, reply: "ready after abort" });
  });
  contract("connections run handlers in the background runtime with secure-store credentials", () => {
    const result = connected.connection as { open: { status: string; foreground: boolean; error: unknown }; log: string[] };
    deepStrictEqual(result.open, { status: "open", foreground: true, error: null });
    deepStrictEqual(connection.authorizations.slice(0, 4), Array(4).fill("Bearer fixture-token"));
    deepStrictEqual(result.log.slice(0, 4), ["connect:0", "open:ink-contract", "welcome:1", "echo:café"]);
  });
  contract("connection start is idempotent and handlers send in order", () => {
    equal(connection.openedBeforeEcho, 1);
    deepStrictEqual(connection.received.slice(0, 4), [{ kind: "hello" }, { kind: "echo", text: "café" }, { kind: "binary" }, { kind: "close" }]);
  });
  contract("connections decode binary frames and recover after the server closes", () => {
    const log = (connected.connection as { log: string[] }).log;
    const close = log.indexOf("close:1012:Restarting");
    equal(log.includes("binary:0,255,1,2"), true);
    equal(close > log.indexOf("binary:0,255,1,2"), true);
    equal(log.indexOf("welcome:2") > close, true);
    equal(log.slice(close + 1).some(entry => /^connect:[1-9]/.test(entry)), true);
  });
  contract("reconnect, stop and offline sends follow the connection intent", () => {
    const result = connected.connection as { stopped: string; offlineSend: string; log: string[]; statuses: string[] };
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
    deepStrictEqual(restored.restoredConnection, { status: "open", push: true, stopped: "stopped" });
  });
  if (broken) {
    const lines = (await Bun.file(resolve(fixture, "errors.ts")).text()).split("\n");
    const at = (name: string, text: string) => `at ${name} (errors.ts:${lines.findIndex(line => line.includes(text)) + 1})`;
    /** Each error comes with where it was made and what called that. */
    const has = (log: string, title: string, ...places: string[]) => {
      const from = log.indexOf(title), after = log.slice(from).split("\n").slice(1, places.length + 1);
      ok(from >= 0, title);
      places.forEach((place, index) => ok(after[index]?.includes(place), `${title}: ${after[index]} is not ${place}`));
    };
    const thrown = [at("FixtureError", "super("), at("readFixture", "throw new FixtureError")];
    contract("ink trace names where the errors of the app, a worker and an overlay come from", () => {
      has(broken.errors, "FixtureError: broken app", ...thrown, "at brokenEverywhere (app/index.tsx:");
      has(broken.errors, "Overlay contract.panel stopped: FixtureError: broken overlay", ...thrown, "at Panel (overlays.tsx:");
      has(broken.errors, "FixtureError: broken worker", ...thrown, "at run (workers.ts:");
      has(broken.errors, "Unhandled promise rejection: \"late fixture\"", at("rejectFixture", 'throw "late'));
    });
    contract("ink trace names what ran out of memory", () => has(broken.memory, "out of memory", at("exhaustMemory", "kept = {")));
    contract("ink trace names where a panic and a signal stopped the native code of a release", () => {
      match(broken.panic, /#00 pc .*fixture_panic \(src\/lib\.rs:\d+\)/);
      match(broken.segfault, /#00 pc .*fixture_segfault \(src\/lib\.rs:\d+\)/);
      match(broken.segfault, /called by Java_com_vandam_ink_RustPackagingProbe_crash \(src\/lib\.rs:\d+\)/);
    });
  }
  console.log(`${passed} pass\n${failures.length} fail`);
  if (failures.length) process.exitCode = 1;
} catch (error) {
  errors.push(String(error)); console.error(error); process.exitCode = 1;
} finally {
  server.stop(true);
  if (clock) try { await setClock(clock === "null" ? "unset" : clock); } catch (error) { errors.push(String(error)); console.error(error); process.exitCode = 1; }
  if (installed) try { await adb(["uninstall", packageName], "uninstall"); } catch (error) { errors.push(String(error)); console.error(error); process.exitCode = 1; }
  if (reversed) try { await adb(["reverse", "--remove", `tcp:${devicePort}`], "remove-reverse"); } catch (error) { errors.push(String(error)); console.error(error); process.exitCode = 1; }
  unlock?.();
  await writeFile(resolve(output, "requests.json"), JSON.stringify(requests, null, 2) + "\n");
  await writeFile(resolve(output, "result.json"), JSON.stringify({ passed, failures, errors }, null, 2) + "\n");
}
