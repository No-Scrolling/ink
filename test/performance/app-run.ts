import { parseArgs } from "node:util";
import { collectProcess, cpuIntervals, energyIntervals, type ProcessSample } from "./device-observations";

const { values } = parseArgs({ options: {
  serial: { type: "string" }, package: { type: "string" }, launch: { type: "boolean" },
  seconds: { type: "string", default: "30" }, interval: { type: "string", default: "5" }, help: { type: "boolean" },
} });
if (values.help) {
  console.log("bun run bench:app --serial SERIAL --package APP [--launch] [--seconds 30] [--interval 5] > report.json");
  console.log("Observe a running Ink app during a real interaction or idle period. --launch opens its main activity without stopping it. Android's launch time does not measure when content becomes usable. Energy counters cover the whole device.");
  process.exit(0);
}
const app = values.package, serial = values.serial;
if (!serial || !/^[\w.:-]+$/.test(serial) || !app || !/^[a-zA-Z]\w*(?:\.[a-zA-Z]\w*)+$/.test(app)) {
  throw Error("Specify --serial and --package for one installed app");
}
const duration = Number(values.seconds), interval = Number(values.interval);
if (!Number.isInteger(interval) || interval < 2 || !Number.isInteger(duration) || duration < interval) {
  throw Error("Use whole seconds with at least two seconds between observations and at least one interval");
}
const shell = async (script: string) => (await Bun.$`adb -s ${serial} shell ${script}`.quiet().text()).trim();
const [model, qemu, bootQemu, hz] = (await shell("getprop ro.product.model; getprop ro.kernel.qemu; getprop ro.boot.qemu; getconf CLK_TCK")).split(/\r?\n/);
const emulator = serial.startsWith("emulator-") || qemu === "1" || bootQemu === "1";
const ticks = Number(hz);
if (!Number.isInteger(ticks) || ticks <= 0) throw Error("Missing device clock tick rate");

async function launch() {
  const result = await shell(`am start -W -n ${app}/com.vandam.ink.MainActivity`);
  if (!/^Status: ok$/m.test(result)) throw Error(result);
  const time = result.match(/^TotalTime: (\d+)$/m);
  return { state: result.match(/^LaunchState: (\w+)$/m)?.[1] ?? null, androidTotalMs: time ? Number(time[1]) : null };
}

const startedAt = new Date().toISOString();
const activity = values.launch ? await launch() : undefined;
const samples: ProcessSample[] = [];
const start = performance.now();
for (let elapsed = 0; ; elapsed = Math.min(elapsed + interval, duration)) {
  await Bun.sleep(Math.max(0, start + elapsed * 1000 - performance.now()));
  samples.push(await collectProcess(shell, app, `sample-${samples.length}`, ticks, emulator));
  if (elapsed === duration) break;
}
console.log(JSON.stringify({
  app, model, emulator, startedAt, activity, duration, interval,
  samples: samples.map(({ raw: _raw, energy, ...process }) => ({ ...process, energyGate: energy.measurementGate })),
  cpu: cpuIntervals(samples), energy: energyIntervals(samples),
}, null, 2));
