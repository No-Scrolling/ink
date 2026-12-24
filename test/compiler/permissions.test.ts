import { beforeAll, expect, test } from "bun:test";
import { mkdir, mkdtemp, readdir, readFile, rm, symlink, writeFile } from "node:fs/promises";
import { availableParallelism } from "node:os";
import { dirname, resolve } from "node:path";

const repository = resolve(import.meta.dir, "../..");

// A release asks for nothing that its code cannot use, and for all that it can. The permissions expected here are those
// that Android's documentation names for what each app does, and not taken from Ink's own catalogue.
interface App { imports?: string; code?: string; action?: string; element?: string }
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
    imports: 'import { MapView } from "@ink/maps";', element: "<MapView initialCentre={{ latitude: 0, longitude: 0 }} />", permissions: ["ACCESS_NETWORK_STATE", "INTERNET"],
  },
};

beforeAll(() => {
  const { success, stderr } = Bun.spawnSync(["cargo", "build", "--profile", "ink-dev", "-p", "ink-compiler"], { cwd: repository, stderr: "pipe" });
  if (!success) throw new Error(stderr.toString());
}, 600_000);

interface Built { capabilities: string[]; drawnFormats: string[] | null; scannedFormats: string[] | null }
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
        "tsconfig.json": JSON.stringify({ compilerOptions: { jsx: "react-jsx", module: "ESNext", moduleResolution: "bundler", noEmit: true, skipLibCheck: true, noCheck: true, target: "ES2022" }, include: ["app/**/*.tsx", "*.ts", "*.tsx"] }),
        "ink.toml": `name = "Permissions"\npackage = "dev.ink.permissions"\n${config}`,
        "app/index.tsx": `import { Screen, Text } from "ink";\n${imports}\n${code}\nexport default function Page() { return <Screen><Text onPress={() => { ${action} }}>Press</Text>${element}</Screen>; }\n`,
        ...files,
      })) await Bun.write(resolve(root, name), text);
      const child = Bun.spawn([resolve(repository, "target/ink-dev/ink-compiler"), "native", resolve(root, "ink.toml")], {
        cwd: repository, stdout: "pipe", stderr: "pipe", env: { ...process.env, INK_PUBLIC_ZERO: "0" },
      });
      const [exitCode, stdout, stderr] = await Promise.all([child.exited, new Response(child.stdout).text(), new Response(child.stderr).text()]);
      if (exitCode) throw new Error(stdout + stderr);
      return JSON.parse(await readFile(resolve(root, ".ink/android/assets/ink-capabilities-v1.json"), "utf8")) as Built;
    } finally { await rm(root, { recursive: true, force: true }); }
  });
  turns[turn] = result.then(() => {}, () => {});
  return result;
}

for (const [name, { permissions, ...app }] of Object.entries(cases)) {
  test.concurrent(`permissions of ${name}`, async () => { expect(permissionsOf(await release(app))).toEqual([...permissions].sort()); }, 120_000);
}

test.concurrent("loading a package on demand brings what importing it does", async () => {
  const [onDemand, imported] = await Promise.all([
    release({ action: 'void import("@ink/notifications").then(({ notifications }) => notifications.cancel("a"));' }),
    release({ imports: 'import * as everything from "@ink/notifications";', action: "console.log(everything);" }),
  ]);
  // Neither opens a browser nor shares anything.
  expect(onDemand.capabilities).not.toContain("external");
  expect(onDemand.capabilities).toEqual(imported.capabilities);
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
