import { afterEach, beforeEach, expect, test } from "bun:test";
import { mkdirSync, mkdtempSync, rmSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";

// Selected fields from optimisations-final and optimisations-fe28057. The runner caps
// typing at eight jobs per round even when twenty samples were requested.
const typing = "typing-during-refresh-5000";
const edit = "ordinary-edit-1000";
const machine = { platform: "darwin", arch: "arm64", os: "27.2.0", cpu: "Apple M6" };
const selection = { suites: ["core", "automatic", "journeys", "renderer"], coverageOnly: false };
const bundle = {
  version: 2, machine, selection,
  toolchain: { bun: "1.4.5", rustc: "rustc 1.96.0 (ac68faa20 2026-05-25)" },
  hashes: { "ink-automatic-performance": "caf4ce13ebc5f2c06e22107d282e932023ec33ad4cba80243ac2eb17dad28198" },
  sources: {
    "test/performance/coverage-run.ts": "3b77274a1b4c71614745cb4c156e2d19ef0b864b9d70499ccbdf95246b3ee8ee",
    "test/performance/suites.ts": "15bc48cf7163dd8d4de61d1f4a28a068f800cfbd0ce00e2ed45253f164869f5f",
    "test/performance/automatic.rs": "58ed7929d7585b4eb9d4fd8698c0b23b360a0bedba5b903b89278e20e0e0f2c0",
    "test/fixtures/performance/automatic/app/index.tsx": "07c3a343f5d23d590ca64edd5bdb4d121c13d0a2330c29e420a2e8e383d08aeb",
  },
};
const baseline = {
  revision: "4796c60140ac3cf2ecdacd2690049d52dfe4caa5", dirty: true,
  typingMedian: 23281959, editMedian: 203667,
  jobs: [
    [26468417,22895458,24996666,25713292,23066250,26971750,23177792,22994584],
    [26535041,22843958,25212750,25931084,22866000,26672209,23088208,23281959],
  ],
  samples: [
    [398791,391416,418500,406875,391834,401083,399417,574292,454458,421458,402625,403000,389458,353208,342083,351750,350666,339667,341417,344167],
    [203667,201458,200125,198541,199584,199833,197958,198375,198792,199833,199458,197875,196083,200250,196792,198833,200125,197000,198625,200417],
  ],
};
const candidate = {
  revision: "fe28057c4c9101f071354d09eaf06b610bb243fd", dirty: false,
  typingMedian: 24489500, editMedian: 212417,
  jobs: [
    [26214583,22265625,24632417,25207417,22419833,24489500,25099250,22328542],
    [25967458,22663417,24549334,25350875,22319834,24411875,25097375,22383542],
  ],
  samples: [
    [309542,301875,279500,281083,280667,280542,276459,273292,274542,281000,282250,279500,278042,272125,295542,284875,286666,275458,288750,281250],
    [205500,212417,200500,205250,196291,204958,202667,192250,198208,198916,204167,212333,199750,198125,195083,196417,197042,199917,196708,197333],
  ],
};

function evidence(data: typeof candidate) {
  const { revision, dirty } = data;
  return {
    bundle: structuredClone({ ...bundle, revision, dirty }),
    result: {
      version: 2, status: "passed", selection, machine: { ...machine }, rounds: 2, samples: 20, warmup: 4,
      summary: [
        { group: "automatic", name: edit, primaryMetric: "elapsed_ns", metrics: { elapsed_ns: { n: 40, median: data.editMedian } } },
        { group: "automatic", name: typing, primaryMetric: "list_ready_ns", metrics: { list_ready_ns: { n: 16, median: data.typingMedian } } },
      ],
    },
    rounds: data.jobs.map((jobs, i) => ({ workloads: [
      { name: edit, samples: data.samples[i].map(elapsed_ns => ({ elapsed_ns })) },
      { name: typing, jobs: jobs.map(list_ready_ns => ({ list_ready_ns })) },
    ] })),
  };
}

let root: string;
beforeEach(() => { root = mkdtempSync(join(tmpdir(), "ink-check-")); });
afterEach(() => rmSync(root, { recursive: true }));

function save(name: string, run: ReturnType<typeof evidence>) {
  const path = join(root, name);
  mkdirSync(path);
  writeFileSync(join(path, "bundle.json"), JSON.stringify(run.bundle));
  writeFileSync(join(path, "result.json"), JSON.stringify(run.result));
  run.rounds.forEach((round, i) => writeFileSync(join(path, `automatic-${i}.json`), JSON.stringify(round)));
  return path;
}

function check(run: ReturnType<typeof evidence>, ...options: string[]) {
  const result = Bun.spawnSync([process.execPath, join(import.meta.dir, "check.ts"),
    "--baseline", save("before", evidence(baseline)), "--candidate", save("after", run),
    "--target", `automatic/${typing}`, ...options]);
  return { code: result.exitCode, output: result.stdout.toString() + result.stderr.toString() };
}

test("reports every selected target and fails only the consistent slowdown", () => {
  const run = evidence(candidate);
  run.result.summary.reverse();
  const { code, output } = check(run, "--target", `automatic/${edit}`, "--max-percent", "4", "--min-ms", "0");
  expect(code).toBe(1);
  expect(output).toContain("FAIL automatic/typing-during-refresh-5000 list_ready_ns n=16 median 23281959 → 24489500 ns (5.19%)");
  expect(output).toContain("PASS automatic/ordinary-edit-1000 elapsed_ns n=40 median 203667 → 212417 ns (4.30%) — not consistent across rounds");
});

test("the default percentage limit allows a 5.19% change", () => {
  const { code, output } = check(evidence(candidate));
  expect(code).toBe(0);
  expect(output).toContain("PASS automatic/typing-during-refresh-5000");
});

test("a change above the percentage limit can still be below the absolute floor", () => {
  expect(check(evidence(candidate), "--max-percent", "4", "--min-ms", "2").code).toBe(0);
});

test("invalid limits cannot silently disable the check", () => {
  expect(check(evidence(candidate), "--max-percent", "NaN").code).toBe(2);
});

test("rejects a failed run even if the summary was retained", () => {
  const run = evidence(candidate);
  run.result.status = "failed";
  expect(check(run).code).toBe(2);
});

test("rejects a different fixture even when names and counts still match", () => {
  const run = evidence(candidate);
  run.bundle.sources["test/fixtures/performance/automatic/app/index.tsx"] = bundle.sources["test/performance/automatic.rs"];
  expect(check(run).code).toBe(2);
});

test("rejects a different host even when its build and result agree", () => {
  const run = evidence(candidate);
  run.result.machine.os = run.bundle.machine.os = "different";
  expect(check(run).code).toBe(2);
});

test("rejects differing sample plans even when typing jobs were capped", () => {
  const run = evidence(candidate);
  run.result.samples = 12;
  expect(check(run).code).toBe(2);
});

test("rejects a truncated round even when the summary is unchanged", () => {
  const run = evidence(candidate);
  run.rounds[1].workloads[1].jobs!.pop();
  expect(check(run).code).toBe(2);
});

test("rejects a stale summary after the raw rounds have been replaced", () => {
  const run = evidence(candidate);
  run.result.summary[1].metrics.list_ready_ns!.median = baseline.typingMedian;
  expect(check(run).code).toBe(2);
});

test("rejects a changed timing endpoint", () => {
  const run = evidence(candidate);
  run.result.summary[1].primaryMetric = "elapsed_ns";
  expect(check(run).code).toBe(2);
});

test("rejects a misspelled target even alongside a passing one", () => {
  expect(check(evidence(candidate), "--target", "automatic/typo").code).toBe(2);
});
