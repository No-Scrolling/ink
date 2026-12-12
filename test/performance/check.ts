import { resolve } from "node:path";
import { isDeepStrictEqual, parseArgs } from "node:util";
import { primaryMetric, suites, workloadSamples, type Run, type Selection, type Suite } from "./suites";

const usage = `Usage: bun run bench:check --baseline DIR --candidate DIR --target core/react-small [--target SUITE/WORKLOAD ...] [--max-percent 10] [--min-ms 0.05]
Use saved v2 runs with matching settings, at least two rounds and eight observations per round.
A slowdown must exceed both limits on the pooled median and between the fastest candidate
and slowest baseline round medians. Core targets also require the recorded idle contract.
Exit 0 passed, 1 regression, 2 invalid or incomparable evidence.`;

type Report = {
  version: number;
  status: string;
  machine: { platform: string; arch: string; os: string; cpu: string };
  selection: Selection;
  rounds: number;
  samples: number;
  warmup: number;
  summary: {
    group: Suite;
    name: string;
    primaryMetric: string;
    metrics: Record<string, { n: number; median: number }>;
  }[];
};
type Bundle = Pick<Report, "version" | "machine" | "selection"> & {
  revision: string;
  dirty: boolean;
  toolchain: { bun: string; rustc: string };
  hashes: Record<string, string>;
  sources: Record<string, string>;
  rendererLibrary?: { sha256: string };
};
type Round = Run & {
  device?: string;
  idle?: { observation_ns: number; probes: number; commits: number; nodes_measured: number; scene_changes: number };
};

const drivers: Record<Suite, string[]> = {
  core: ["main.rs", "patterns.rs"],
  automatic: ["automatic.rs"],
  journeys: ["journeys.rs"],
  renderer: ["render.rs", "render-coverage.rs", "artwork.rs"],
};
const digest = /^[a-f0-9]{64}$/;

async function readRun(directory: string) {
  const report: Report = await Bun.file(resolve(directory, "result.json")).json();
  if (report.version !== 2 || report.status !== "passed") throw Error(`${directory} requires a passed v2 result`);
  const bundle: Bundle = await Bun.file(resolve(directory, "bundle.json")).json();
  const { machine, selection, rounds, samples, warmup } = report;
  if (bundle.version !== 2 || !isDeepStrictEqual(machine, bundle.machine) || !isDeepStrictEqual(selection, bundle.selection)
    || !machine?.cpu || !machine.platform || !machine.arch || !machine.os || !bundle.toolchain?.bun || !bundle.toolchain.rustc
    || !/^[a-f0-9]{40}$/.test(bundle.revision) || ![true, false].includes(bundle.dirty)) {
    throw Error(`${directory} has inconsistent or incomplete build provenance`);
  }
  if (![rounds, samples, warmup].every(Number.isSafeInteger) || rounds < 1 || rounds > 20
    || samples < 2 || samples > 1000 || warmup < 0 || warmup > 1000) {
    throw Error(`${directory} has invalid sample settings`);
  }
  return { directory, report, bundle, settings: { rounds, samples, warmup, selection } };
}

type Saved = Awaited<ReturnType<typeof readRun>>;

function provenance({ directory, bundle }: Saved, group: Suite) {
  const { sources, hashes } = bundle;
  const paths = ["coverage-run.ts", "suites.ts", ...drivers[group]].map(file => `test/performance/${file}`);
  for (const asset of suites[group].assets) {
    const files = Object.keys(sources).filter(path => path.startsWith(`test/fixtures/performance/${asset}/`));
    if (!files.length) throw Error(`${directory} missing fixture sources for ${asset}`);
    paths.push(...files);
  }
  const library = group === "renderer" ? bundle.rendererLibrary?.sha256 : undefined;
  if (!digest.test(hashes[suites[group].binary]) || paths.some(path => !digest.test(sources[path]))
    || (group === "renderer" && !digest.test(library ?? ""))) throw Error(`${directory} missing ${group} build hashes`);
  // Compiler and runtime changes may legitimately produce different binaries and compiled assets.
  return { library, sources: Object.fromEntries(paths.map(path => [path, sources[path]])) };
}

function median(times: number[]) {
  return times.toSorted((a, b) => a - b)[Math.ceil(times.length / 2) - 1];
}

async function measure(run: Saved, target: string) {
  const { directory, report } = run;
  const rows = report.summary.filter(row => `${row.group}/${row.name}` === target);
  if (rows.length !== 1) throw Error(`${directory} expected exactly one result for ${target}`);
  const { group, name, primaryMetric: field, metrics } = rows[0];
  if (!Object.hasOwn(suites, group) || !report.selection.suites.includes(group)) throw Error(`Invalid suite for ${target}`);
  const source = provenance(run, group);
  const rounds: number[][] = [];
  let device: string | undefined;
  for (let i = 0; i < report.rounds; i++) {
    const raw: Round = await Bun.file(resolve(directory, `${group}-${i}.json`)).json();
    if (group === "renderer") {
      if (!raw.device || (i && device !== raw.device)) throw Error(`${directory} missing or inconsistent renderer device`);
      device = raw.device;
    }
    if (group === "core") {
      const idle = raw.idle;
      if (!idle || !Number.isSafeInteger(idle.observation_ns) || idle.observation_ns < 250_000_000
        || !Number.isSafeInteger(idle.probes) || idle.probes <= 0
        || idle.commits !== 0 || idle.nodes_measured !== 0 || idle.scene_changes !== 0) {
        throw Error(`${directory} missing or failed core idle observation in round ${i}`);
      }
    }
    const matches = raw.workloads.filter(work => work.name === name);
    if (matches.length !== 1 || primaryMetric(group, matches[0]) !== field) throw Error(`${directory} workload or primary metric mismatch for ${target}`);
    const times = workloadSamples(matches[0]).map(row => row[field]);
    if (times.length < 8 || (i && times.length !== rounds[0].length)
      || !times.every((time): time is number => Number.isSafeInteger(time) && Number(time) > 0)) {
      throw Error(`${directory} invalid or insufficient samples for ${target} in round ${i}`);
    }
    rounds.push(times);
  }
  const pooled = rounds.flat();
  const metric = metrics[field];
  if (metric?.n !== pooled.length || metric.median !== median(pooled)) throw Error(`${directory} sample count or median disagrees with raw data for ${target}`);
  return { source, device, field, n: metric.n, median: metric.median, medians: rounds.map(median) };
}

function limit(value: string) {
  const number = Number(value);
  if (!value.trim() || !Number.isFinite(number) || number < 0) throw Error("Limits must be finite nonnegative numbers");
  return number;
}

async function check() {
  const { values } = parseArgs({ options: {
    baseline: { type: "string" }, candidate: { type: "string" }, target: { type: "string", multiple: true },
    "max-percent": { type: "string", default: "10" }, "min-ms": { type: "string", default: "0.05" }, help: { type: "boolean" },
  } });
  if (values.help) return console.log(usage);
  if (!values.baseline || !values.candidate || !values.target?.length) throw Error(usage);
  const percent = limit(values["max-percent"]!), floor = limit(values["min-ms"]!);
  const baseline = await readRun(values.baseline), candidate = await readRun(values.candidate);
  if (!isDeepStrictEqual(baseline.report.machine, candidate.report.machine)
    || !isDeepStrictEqual(baseline.bundle.toolchain, candidate.bundle.toolchain)) throw Error("Host or toolchain mismatch");
  if (!isDeepStrictEqual(baseline.settings, candidate.settings)) {
    const plan = ({ settings }: Saved) => `${settings.rounds} × ${settings.samples} samples, ${settings.warmup} warm-ups`;
    throw Error(`Round, sample, warm-up or suite selection mismatch (${plan(baseline)} vs ${plan(candidate)})`);
  }
  if (baseline.report.rounds < 2) throw Error("At least two rounds required per run");
  const exceeds = (before: number, after: number) => after - before > Math.max(before * percent / 100, floor * 1e6);
  const label = ({ bundle }: Saved) => bundle.revision.slice(0, 10) + (bundle.dirty ? " (dirty)" : "");
  console.log(`${label(baseline)} → ${label(candidate)} | ${baseline.report.rounds} rounds | limits ${percent}% and ${floor} ms`);
  for (const target of new Set(values.target)) {
    const a = await measure(baseline, target), b = await measure(candidate, target);
    if (!isDeepStrictEqual(a.source, b.source) || a.device !== b.device) throw Error(`${target} workload sources or renderer mismatch`);
    if (a.field !== b.field || a.n !== b.n) throw Error(`${target} metric or sample count mismatch`);
    const over = exceeds(a.median, b.median);
    const failed = over && exceeds(Math.max(...a.medians), Math.min(...b.medians));
    const delta = ((b.median - a.median) * 100 / a.median).toFixed(2);
    const note = over && !failed ? " — not consistent across rounds" : "";
    console.log(`${failed ? "FAIL" : "PASS"} ${target} ${a.field} n=${a.n} median ${a.median} → ${b.median} ns (${delta}%)${note}`);
    if (failed) process.exitCode = 1;
  }
  if (values.target.some(target => target.startsWith("core/"))) {
    console.log("PASS core/idle — no commits, measured nodes or scene changes in either run");
  }
}

check().catch(error => {
  console.error("INVALID", error.message);
  process.exitCode = 2;
});
