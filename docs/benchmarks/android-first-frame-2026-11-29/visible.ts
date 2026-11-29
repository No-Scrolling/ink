// Usage: bun visible.ts SERIAL OUTPUT_DIR PAIRS LABEL=APK [LABEL=APK ...]
// Screen-records cold launches of Counter builds. Splash start: the launcher's home circle disappears.
// Content: Counter's "Increase" label appears. Reports content - splash start from video timestamps.
import { mkdir } from 'node:fs/promises';
const [serial, output, pairs, ...variants] = process.argv.slice(2);
const builds = variants.map(v => { const [label, apk] = v.split('='); return { label, apk }; });
const id = 'com.vandam.ink.vulkanprobe.counter';
const activity = `${id}/com.vandam.ink.MainActivity`;
await mkdir(output, { recursive: true });
async function run(argv: string[]) {
  const p = Bun.spawn(argv, { stdout: 'pipe', stderr: 'pipe' });
  const [code, out, err] = await Promise.all([p.exited, new Response(p.stdout).text(), new Response(p.stderr).text()]);
  if (code) throw Error(`${argv.join(' ')}: ${out}${err}`);
  return out + err;
}
const adb = (...args: string[]) => run(['adb', '-s', serial, ...args]);
async function regions(video: string) {
  const log = await run(['ffmpeg', '-hide_banner', '-i', video, '-filter_complex',
    '[0:v]split[a][b];[a]crop=100:90:490:1110,signalstats,metadata=print:key=lavfi.signalstats.YAVG:file=' + video + '.home[x];' +
    '[b]crop=320:100:380:700,signalstats,metadata=print:key=lavfi.signalstats.YAVG:file=' + video + '.label[y]',
    '-map', '[x]', '-f', 'null', '-', '-map', '[y]', '-f', 'null', '-']);
  void log;
  const parse = async (file: string) => {
    const text = await Bun.file(file).text();
    const out: [number, number][] = [];
    let t = 0;
    for (const line of text.split('\n')) {
      const pts = line.match(/pts_time:([\d.]+)/); if (pts) t = Number(pts[1]);
      const y = line.match(/YAVG=([\d.]+)/); if (y) out.push([t, Number(y[1])]);
    }
    return out;
  };
  return { home: await parse(video + '.home'), label: await parse(video + '.label') };
}
const results: any[] = [];
for (let pair = 0; pair < Number(pairs); pair++) {
  for (const b of pair % 2 ? [...builds].reverse() : builds) {
    await adb('install', '-r', b.apk);
    await adb('shell', 'am', 'start', '-W', '-n', activity);
    await Bun.sleep(500);
    await adb('shell', 'am', 'force-stop', id);
    await Bun.sleep(1200);
    const remote = `/data/local/tmp/ink-visible.mp4`;
    const rec = Bun.spawn(['adb', '-s', serial, 'shell', 'screenrecord', '--time-limit', '3', remote], { stdout: 'ignore', stderr: 'ignore' });
    await Bun.sleep(800);
    await adb('shell', 'am', 'start', '-n', activity);
    await rec.exited;
    const local = `${output}/${pair}-${b.label}.mp4`;
    await adb('pull', remote, local);
    await adb('shell', 'rm', remote);
    const { home, label } = await regions(local);
    const splash = home.find(([, y]) => y < 20)?.[0];
    const content = label.find(([t, y]) => splash !== undefined && t >= splash && y > 30)?.[0];
    const sample = { pair, label: b.label, splashToContentMs: splash !== undefined && content !== undefined ? Math.round((content - splash) * 1000) : null };
    results.push(sample); console.log(JSON.stringify(sample));
  }
}
await Bun.write(`${output}/visible.json`, JSON.stringify(results, null, 2));
const q = (a: number[], p: number) => { a = a.toSorted((x, y) => x - y); const i = (a.length - 1) * p, l = Math.floor(i); return a[l] + (a[Math.ceil(i)] - a[l]) * (i - l); };
for (const b of builds) {
  const a = results.filter(r => r.label === b.label && r.splashToContentMs !== null).map(r => r.splashToContentMs);
  console.log(`${b.label.padEnd(10)} splash->content n=${a.length} p50 ${q(a, .5).toFixed(0)} p95 ${q(a, .95).toFixed(0)} min ${Math.min(...a)} max ${Math.max(...a)}`);
}
