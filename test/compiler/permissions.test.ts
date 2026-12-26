import { beforeAll, expect, test } from "bun:test";
import { mkdir, mkdtemp, readdir, readFile, rm, symlink, writeFile } from "node:fs/promises";
import { availableParallelism } from "node:os";
import { dirname, resolve } from "node:path";

const repository = resolve(import.meta.dir, "../..");

// A release asks for nothing that its code cannot use, and for all that it can. The permissions expected here are those
// that Android's documentation names for what each app does, and not taken from Ink's own catalogue.
interface App { imports?: string; code?: string; action?: string; element?: string }
const network = ["ACCESS_NETWORK_STATE", "INTERNET"];
const notify = { imports: 'import { notifications } from "@ink/notifications";' }, note = '{ id: "a", title: "a", body: "a" }';
const reminder = ["POST_NOTIFICATIONS", "RECEIVE_BOOT_COMPLETED"], exactReminder = [...reminder, "USE_EXACT_ALARM"];
const locate = { imports: 'import { location } from "@ink/location";' }, positions = ["ACCESS_COARSE_LOCATION", "ACCESS_FINE_LOCATION"];
const tracking = [...positions, "FOREGROUND_SERVICE", "FOREGROUND_SERVICE_LOCATION", "POST_NOTIFICATIONS"];
const pick = { imports: 'import { MediaPicker } from "@ink/files/media";' }, library = { imports: 'import { mediaLibrary } from "@ink/files/library";' };
const media = ["READ_MEDIA_IMAGES", "READ_MEDIA_VIDEO"], manage = ["MANAGE_EXTERNAL_STORAGE", "MANAGE_MEDIA"];
const cases: Record<string, App & { permissions: string[] }> = {
  "an app without native features": { permissions: [] },

  // Code that never runs, by who finds that out.
  "a call behind an environment variable that is off": {
    imports: 'import { contacts } from "@ink/contacts";', action: 'if (process.env.INK_PUBLIC_ZERO === "1") void contacts.list();', permissions: [],
  },
  "a call behind a constant": {
    imports: 'import { contacts } from "@ink/contacts";', code: 'const debug = import.meta.env.INK_PUBLIC_ZERO === "1";', action: "if (debug) void contacts.list();", permissions: [],
  },
  "a component that nothing shows": {
    imports: 'import { MapView } from "@ink/maps";', code: "export function Hidden() { return <MapView initialCentre={{ latitude: 0, longitude: 0 }} />; }", permissions: [],
  },
  "a hidden component behind text of several bytes a letter": {
    imports: 'import { contacts } from "@ink/contacts";', code: 'const greeting = "日本語 😀 é";', action: 'console.log(greeting, "😀"); if (process.env.INK_PUBLIC_ZERO === "1") void contacts.list();', permissions: [],
  },

  // The same features, when they are used.
  "contacts": { imports: 'import { contacts } from "@ink/contacts";', action: "void contacts.list();", permissions: ["READ_CONTACTS"] },
  "contacts after text of several bytes a letter": {
    imports: 'import { contacts } from "@ink/contacts";', code: 'const greeting = "日本語 😀 é";', action: 'console.log(greeting, "😀"); void contacts.list();', permissions: ["READ_CONTACTS"],
  },
  "contacts behind a condition that the phone answers": {
    imports: 'import { contacts } from "@ink/contacts";', action: "if (Date.now() % 2) void contacts.list();", permissions: ["READ_CONTACTS"],
  },
  "contacts loaded on demand": { action: 'void import("@ink/contacts").then(({ contacts }) => contacts.list());', permissions: ["READ_CONTACTS"] },
  "a map": {
    imports: 'import { MapView } from "@ink/maps";', element: "<MapView initialCentre={{ latitude: 0, longitude: 0 }} />", permissions: network,
  },

  // Notifications: https://developer.android.com/develop/ui/views/notifications/notification-permission,
  // https://developer.android.com/develop/background-work/services/alarms
  "a notification shown at once": { ...notify, action: `void notifications.show(${note});`, permissions: ["POST_NOTIFICATIONS"] },
  "a cancelled notification": { ...notify, action: 'void notifications.cancel("a");', permissions: ["POST_NOTIFICATIONS"] },
  "the notification that opened the app": {
    imports: 'import { useNotificationTap } from "@ink/notifications";', code: "function Tap() { const { state } = useNotificationTap(); return <Text>{state.status}</Text>; }", element: "<Tap />", permissions: ["POST_NOTIFICATIONS"],
  },
  "a reminder": { ...notify, action: `void notifications.schedule({ ...${note}, at: Date.now() + 1e5 });`, permissions: reminder },
  "a reminder that is not exact": { ...notify, action: `void notifications.schedule({ ...${note}, at: Date.now() + 1e5, exact: false });`, permissions: reminder },
  "an exact reminder": { ...notify, action: `void notifications.schedule({ ...${note}, at: Date.now() + 1e5, exact: true });`, permissions: exactReminder },
  "a reminder that can be exact": { ...notify, action: `void notifications.schedule({ ...${note}, at: Date.now() + 1e5, exact: Date.now() % 2 > 0 });`, permissions: exactReminder },
  "a reminder that comes from data": { ...notify, action: 'void notifications.schedule(JSON.parse(String(Date.now())));', permissions: exactReminder },
  "a reminder with options from elsewhere": {
    ...notify, code: "function remind(options: object) { return notifications.schedule({ id: \"a\", title: \"a\", body: \"a\", at: 1, ...options }); }", action: "void remind({}); void remind({ exact: true });", permissions: exactReminder,
  },
  "an alert": { ...notify, action: `void notifications.schedule({ ...${note}, at: Date.now() + 1e5, href: "/", alert: true });`, permissions: exactReminder },
  "a reminder that is not an alert": { ...notify, action: `void notifications.schedule({ ...${note}, at: Date.now() + 1e5, alert: false });`, permissions: reminder },
  "a reminder that is never set": { ...notify, code: "export function remind() { return notifications.schedule({ id: \"a\", title: \"a\", body: \"a\", at: 1, exact: true }); }", action: `void notifications.show(${note});`, permissions: ["POST_NOTIFICATIONS"] },
  "notifications passed on whole": { ...notify, action: "console.log(notifications);", permissions: exactReminder },

  // Location: https://developer.android.com/develop/sensors-and-location/location/permissions,
  // https://developer.android.com/develop/background-work/services/fgs/service-types#location
  "the location saved in LightOS": { ...locate, action: "void location.default();", permissions: [] },
  "the location saved in LightOS, once location is allowed": {
    imports: `${locate.imports}\nimport { lightos } from "@ink/lightos";`, action: 'void lightos.requestPermission("location-approximate").then(() => location.default());', permissions: positions,
  },
  "the current position": { ...locate, action: "void location.current();", permissions: positions },
  "a watch of the position": { ...locate, action: "void (async () => { for await (const fix of location.watch()) console.log(fix); })();", permissions: positions },
  "tracking": { ...locate, action: "void location.startTracking();", permissions: tracking },
  "a location method chosen on the phone": { ...locate, action: 'void location[Date.now() % 2 ? "current" : "startTracking"]();', permissions: tracking },

  // Photos and videos: https://developer.android.com/about/versions/14/changes/partial-photo-video-access. Previews come through the image loader.
  "a picker of photos": { ...pick, element: '<MediaPicker kind="image" onSelect={() => {}} />', permissions: ["READ_MEDIA_IMAGES", ...network] },
  "a picker of videos": { ...pick, element: '<MediaPicker kind="video" onSelect={() => {}} />', permissions: ["READ_MEDIA_VIDEO", ...network] },
  "a picker of both": { ...pick, element: "<MediaPicker onSelect={() => {}} />", permissions: [...media, ...network] },
  "a picker for each": { ...pick, element: '<><MediaPicker kind="image" onSelect={() => {}} /><MediaPicker kind="video" onSelect={() => {}} /></>', permissions: [...media, ...network] },
  "a picker whose kind comes from data": { ...pick, element: "<MediaPicker kind={JSON.parse(String(Date.now()))} onSelect={() => {}} />", permissions: [...media, ...network] },
  "a picker with properties from data": { ...pick, element: '<MediaPicker kind="image" onSelect={() => {}} {...JSON.parse(String(Date.now()))} />', permissions: [...media, ...network] },
  "a picker of photos after asking for both": {
    imports: `${pick.imports}\nimport { lightos } from "@ink/lightos";`, action: 'void lightos.requestPermission("photos-and-videos");', element: '<MediaPicker kind="image" onSelect={() => {}} />', permissions: [...media, ...network],
  },
  "a list of photos": { ...library, action: 'void mediaLibrary.list({ kind: "image" });', permissions: ["READ_MEDIA_IMAGES"] },
  "a list of everything": { ...library, action: "void mediaLibrary.list();", permissions: media },
  // Changing items without asking about each: https://developer.android.com/reference/android/Manifest.permission#MANAGE_MEDIA
  "deleting photos and videos": { ...library, action: 'void mediaLibrary.remove(["image:1"]);', permissions: [...media, ...manage] },
  "rotating photos": { ...library, action: 'void mediaLibrary.rotate("image:1", 90);', permissions: ["READ_MEDIA_IMAGES", ...manage] },
};

beforeAll(() => {
  const { success, stderr } = Bun.spawnSync(["cargo", "build", "--profile", "ink-dev", "-p", "ink-compiler"], { cwd: repository, stderr: "pipe" });
  if (!success) throw new Error(stderr.toString());
}, 600_000);

interface Built { capabilities: string[]; reasons: Record<string, string[]>; drawnFormats: string[] | null; scannedFormats: string[] | null }
const catalogue = JSON.parse(await readFile(resolve(repository, "crates/ink-compiler/capabilities-v1.json"), "utf8")).capabilities as Record<string, { permissions: string[] }>;
const permissionsOf = ({ capabilities }: Built) => [...new Set(capabilities.flatMap(name => catalogue[name].permissions))].map(name => name.replace("android.permission.", "")).sort();

// Each compile fills a processor.
const turns = Array.from({ length: availableParallelism() }, () => Promise.resolve());
let next = 0;

/** What a release of an app has, from the files that its Android build reads. */
function release({ imports = "", code = "", action = "", element = "" }: App, files: Record<string, string> = {}, config = ""): Promise<Built> {
  const turn = next++ % turns.length;
  const result = turns[turn].then(async () => {
    await mkdir(resolve(repository, ".test-output"), { recursive: true });
    const root = await mkdtemp(resolve(repository, ".test-output/permissions-"));
    try {
      await mkdir(resolve(root, "node_modules/@ink"), { recursive: true });
      for (const name of await readdir(resolve(repository, "packages"))) await symlink(resolve(repository, "packages", name), resolve(root, "node_modules", name === "ink" ? name : `@ink/${name}`));
      await symlink(dirname(Bun.resolveSync("react/package.json", resolve(repository, "packages/ink"))), resolve(root, "node_modules/react"));
      for (const [name, text] of Object.entries({
        "package.json": '{"name":"permissions","private":true}\n',
        // Types are checked by other suites, and take most of a compile.
        "tsconfig.json": JSON.stringify({ compilerOptions: { jsx: "react-jsx", module: "ESNext", moduleResolution: "bundler", noEmit: true, skipLibCheck: true, noCheck: true, noResolve: true, types: [], target: "ES2022" }, include: ["app/**/*.tsx", "*.ts", "*.tsx"] }),
        "ink.toml": `name = "Permissions"\npackage = "dev.ink.permissions"\n${config}`,
        "app/index.tsx": `import { Screen, Text } from "ink";\n${imports}\n${code}\nexport default function Page() { return <Screen><Text onPress={() => { ${action} }}>Press</Text>${element}</Screen>; }\n`,
        ...files,
      })) await Bun.write(resolve(root, name), text);
      const child = Bun.spawn([resolve(repository, "target/ink-dev/ink-compiler"), "native", resolve(root, "ink.toml")], {
        cwd: repository, stdout: "pipe", stderr: "pipe", env: { ...process.env, INK_PUBLIC_ZERO: "0" },
      });
      const [exitCode, stdout, stderr] = await Promise.all([child.exited, new Response(child.stdout).text(), new Response(child.stderr).text()]);
      if (exitCode) throw new Error(stdout + stderr);
      const read = async (path: string) => JSON.parse(await readFile(resolve(root, ".ink", path), "utf8"));
      return { ...await read("android/assets/ink-capabilities-v1.json"), reasons: (await read("bundle/ink-bundle-v1.json")).permissions } as Built;
    } finally { await rm(root, { recursive: true, force: true }); }
  });
  turns[turn] = result.then(() => {}, () => {});
  return result;
}

const builds = new Map<string, Promise<Built>>();
/** The release of one of `cases`, which is built once. */
function released(name: string) {
  const { permissions, ...app } = cases[name];
  return builds.getOrInsertComputed(name, () => release(app));
}

for (const [name, { permissions }] of Object.entries(cases)) {
  test.concurrent(`permissions of ${name}`, async () => { expect(permissionsOf(await released(name))).toEqual([...permissions].sort()); }, 120_000);
}

test.concurrent("loading a package on demand brings what importing it does", async () => {
  const cancel = 'notifications.cancel("a")';
  const [onDemand, imported] = await Promise.all([
    release({ action: `void import("@ink/notifications").then(({ notifications }) => ${cancel});` }),
    released("a cancelled notification"),
  ]);
  expect(onDemand.capabilities).toEqual(imported.capabilities);
  // Neither opens a browser nor shares anything.
  expect(onDemand.capabilities).not.toContain("external");
}, 120_000);

test.concurrent("only an app with alerts lets LightOS open it", async () => {
  const names = ["an alert", "a reminder that comes from data", "an exact reminder", "a reminder", "a reminder that is not an alert"];
  const built = await Promise.all(names.map(released));
  expect(built.map(({ capabilities }) => capabilities.includes("notifications-alerts"))).toEqual([true, true, false, false, false]);
}, 120_000);

test.concurrent("each permission has the features that need it as its reason", async () => {
  const { reasons } = await release({
    imports: `${notify.imports}\n${locate.imports}`, action: `void notifications.show(${note}); void location.startTracking();`,
  });
  // `ink check` and `ink build` print these.
  expect(reasons["android.permission.POST_NOTIFICATIONS"].sort()).toEqual(["location-tracking", "notifications"]);
  expect(reasons["android.permission.FOREGROUND_SERVICE_LOCATION"]).toEqual(["location-tracking"]);
  expect(Object.keys(reasons).map(name => name.replace("android.permission.", "")).sort()).toEqual([...tracking].sort());
}, 120_000);

test.concurrent("a permission that the app asks for is kept for what its worker and overlay do", async () => {
  const worker = 'import { mediaLibrary } from "@ink/files/library";\nimport { defineTask } from "@ink/background";\nexport const scan = defineTask({ id: "scan", decode: () => null, run: async () => { await mediaLibrary.list({ kind: "image" }); } });\n';
  const overlay = 'import { defineOverlay } from "@ink/overlays";\nimport { location } from "@ink/location";\nimport { Text } from "ink";\nexport const here = defineOverlay({ id: "here", decode: () => null, component: () => <Text onPress={() => { void location.current(); }}>Here</Text> });\n';
  const config = '\n[background]\nentry = "./workers.ts"\n[overlays]\nentry = "./overlays.tsx"\nhost = "application"\n';
  const asks = { imports: 'import { lightos } from "@ink/lightos";', action: 'void lightos.requestPermission("photos-and-videos");' };
  const has = permissionsOf(await release(asks, { "workers.ts": worker, "overlays.tsx": overlay }, config));
  expect(has.filter(name => /MEDIA_(IMAGES|VIDEO)|LOCATION|MANAGE/.test(name))).toEqual([...positions, ...media]);
}, 120_000);

test.concurrent("only the barcode formats of shipped code are drawn and scanned", async () => {
  const imports = 'import { Barcode } from "@ink/barcode";\nimport { CameraPreview, useCodeScanner } from "@ink/barcode/scan";';
  const shown = "<Code /><Scanner />";
  const [some, unknown] = await Promise.all([
    release({
      imports, element: shown,
      code: `function Code() { return <Barcode format="qr" value="a" size={200} />; }
export function OldCode() { return <Barcode format="pdf417" value="a" size={200} />; }
function Scanner() { const scanner = useCodeScanner({ formats: ["ean-13", "upc-a"] }); return <CameraPreview controller={scanner} />; }
export function OldScanner() { const scanner = useCodeScanner({ formats: ["itf"] }); return <CameraPreview controller={scanner} />; }`,
    }),
    // A list that is only sometimes given leaves the default, which is every format.
    release({
      imports, element: shown,
      code: `function Code() { return <Barcode format={JSON.parse(String(Date.now()))} value="a" size={200} />; }
function Scanner() { let options: { formats: ["qr"] } | undefined; if (Date.now() % 2) options = { formats: ["qr"] }; const scanner = useCodeScanner(options); return <CameraPreview controller={scanner} />; }`,
    }),
  ]);
  expect([some.drawnFormats, some.scannedFormats]).toEqual([["qr"], ["ean-13", "upc-a"]]);
  expect([unknown.drawnFormats?.length, unknown.scannedFormats?.length]).toEqual([13, 13]);
}, 120_000);
