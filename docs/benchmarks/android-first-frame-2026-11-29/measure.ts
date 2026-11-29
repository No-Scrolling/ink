// Usage: bun measure.ts SERIAL OUTPUT_DIR PAIRS LABEL=APK [LABEL=APK ...]
// Alternates cold launches of Ink Counter builds (same package) and reports process start -> first content.
import { mkdir, writeFile } from 'node:fs/promises';
const [serial, output, pairs, ...variants] = process.argv.slice(2);
const builds = variants.map(v => { const [label, apk] = v.split('='); return { label, apk }; });
const id = 'com.vandam.ink.vulkanprobe.counter';
const activity = `${id}/com.vandam.ink.MainActivity`;
await mkdir(output, { recursive: true });
async function adb(...args: string[]) {
  const p = Bun.spawn(['adb', '-s', serial, ...args], { stdout: 'pipe', stderr: 'pipe' });
  const [code, out, err] = await Promise.all([p.exited, new Response(p.stdout).text(), new Response(p.stderr).text()]);
  if (code) throw Error(`${args.join(' ')}: ${out}${err}`);
  return out;
}
const foreground = async () => (await adb('shell', 'dumpsys', 'activity', 'activities')).split('\n').some(l => /mResumedActivity|topResumedActivity/.test(l) && l.includes(id + '/'));
const samples: any[] = [];
const t = (l: string) => Number(l.trim().split(/\s+/)[0]);
for (let pair = 0; pair < Number(pairs); pair++) {
  const order = pair % 2 ? [...builds].reverse() : builds;
  for (const b of order) {
    await adb('install', '-r', b.apk);
    for (let attempt = 0; ; attempt++) {
      if (attempt >= 10) throw Error('foreground contention');
      await adb('shell', 'am', 'start', '-W', '-n', activity);
      await Bun.sleep(500);
      const token = `ink-ab-${Date.now()}-${pair}-${b.label}`;
      const launch = await adb('shell', `log -t InkAb ${token}; am start -W -S -n ${activity}`);
      const pid = (await adb('shell', 'pidof', id)).trim();
      await Bun.sleep(1200);
      if (!await foreground()) { console.error('discard', pair, b.label); continue; }
      const logs = (await adb('logcat', '-d', '-v', 'epoch', '-t', '10000')).split('\n');
      const begin = logs.findLast(l => l.includes(token))!;
      const start = t(begin);
      const lines = logs.filter(l => { const f = l.trim().split(/\s+/); return f[1] === pid && Number(f[0]) >= start; });
      const fc = lines.findIndex(l => l.includes('Startup first_commit_applied'));
      const presented = lines.find((l, i) => fc >= 0 && i > fc && /Presented id=\d+ scene=[1-9]\d*/.test(l));
      if (!presented) throw Error('missing Presented\n' + lines.join('\n'));
      const sample = { pair, label: b.label, totalTimeMs: Number(launch.match(/^TotalTime: (\d+)/m)?.[1]), processToContentMs: Math.round((t(presented) - t(lines[0])) * 1e4) / 10, firstLine: lines[0].slice(0, 120) };
      samples.push(sample); console.log(JSON.stringify(sample));
      await writeFile(`${output}/${pair}-${b.label}.txt`, launch + '\n' + begin + '\n' + lines.join('\n'));
      await writeFile(`${output}/samples.json`, JSON.stringify({ serial, samples }, null, 2));
      await adb('shell', 'am', 'force-stop', id);
      break;
    }
  }
}
const q = (a: number[], p: number) => { a = a.toSorted((x, y) => x - y); const i = (a.length - 1) * p, l = Math.floor(i); return a[l] + (a[Math.ceil(i)] - a[l]) * (i - l); };
for (const b of builds) for (const f of ['processToContentMs', 'totalTimeMs']) {
  const a = samples.filter(s => s.label === b.label).map(s => s[f]);
  console.log(`${b.label.padEnd(10)} ${f.padEnd(20)} n=${a.length} p50 ${q(a, .5).toFixed(1)} p95 ${q(a, .95).toFixed(1)} min ${Math.min(...a)} max ${Math.max(...a)}`);
}
