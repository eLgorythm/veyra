// Gate M259 (Puppeteer BiDi): PerformanceObserver.
// Twin: playwright-m259-perfobserver.mjs
import http from 'node:http';
import { spawn } from 'node:child_process';
import puppeteer from 'puppeteer-core';
const veyraBin = process.env.VEYRA_BIN || new URL('../../../../target/debug/veyra', import.meta.url).pathname;
const srv = http.createServer((req, res) => {
  res.writeHead(200, { 'content-type': 'text/html', 'cache-control': 'no-store' });
  res.end('<!doctype html><title>Gate</title><body>x</body>');
});
await new Promise(r => srv.listen(0, '127.0.0.1', r));
const origin = `http://127.0.0.1:${srv.address().port}`;
const proc = spawn(veyraBin, ['bidi', '--port', '0'], { stdio: ['ignore', 'pipe', 'pipe'] });
let out = '', err = ''; proc.stdout.on('data', d => out += d); proc.stderr.on('data', d => err += d);
const endpoint = await new Promise((resolve, reject) => { const t = setTimeout(() => reject(new Error(err)), 10000); const c = () => { const m = out.match(/(ws:\/\/127\.0\.0\.1:\d+\/\S*)/); if (m) { clearTimeout(t); resolve(m[1]); } else setTimeout(c, 50); }; c(); });
const results = []; const record = (n, ok, d = '') => { results.push(!!ok); console.error(`[m259] ${ok ? 'PASS' : 'FAIL'} ${n}${ok ? '' : ': ' + d}`); };
const runCheck = async (n, fn) => { try { const r = await fn(); record(n, r?.ok === true, JSON.stringify(r)); } catch (e) { record(n, false, String(e?.message ?? e)); } };
let browser;
try {
  browser = await puppeteer.connect({ browserWSEndpoint: endpoint, protocol: 'webDriverBiDi' }); const page = await browser.newPage(); page.setDefaultTimeout(30000);
  await page.goto(origin + '/');
  const ev = (fn, arg) => page.evaluate(fn, arg);

  await runCheck('1 surface + supportedEntryTypes + illegal ctors', async () => ev(() => {
    let illegal = 0;
    for (const C of [PerformanceEntry, PerformanceMark, PerformanceMeasure,
                     PerformanceNavigationTiming, PerformanceObserverEntryList]) {
      try { new C(); } catch (e) { if (e.name === 'TypeError') illegal++; }
    }
    const sup = PerformanceObserver.supportedEntryTypes;
    return { ok: typeof PerformanceObserver === 'function'
      && JSON.stringify(sup) === '["mark","measure","navigation"]'
      && Object.isFrozen(sup) && illegal === 5, sup, illegal };
  }));

  await runCheck('2 buffered mark + async delivery + entry list', async () => ev(async () => {
    performance.mark('m259-old', { detail: { n: 7 } });
    const got = [];
    let syncFired = false;
    const po = new PerformanceObserver((list, obs) => {
      got.push([list.getEntries().map(e => e.name),
        list.getEntriesByType('mark').length,
        list.getEntriesByName('m259-old').length,
        list instanceof PerformanceObserverEntryList, obs === po,
        list.getEntries()[0]?.detail?.n]);
    });
    po.observe({ type: 'mark', buffered: true });
    syncFired = got.length > 0;
    await new Promise(r => setTimeout(r, 50));
    po.disconnect();
    return { ok: !syncFired && got.length === 1
      && got[0][0].includes('m259-old') && got[0][1] >= 1 && got[0][2] === 1
      && got[0][3] && got[0][4] && got[0][5] === 7, got, syncFired };
  }));

  await runCheck('3 live mark/measure via entryTypes filter', async () => ev(async () => {
    const got = [];
    const po = new PerformanceObserver(list => {
      for (const e of list.getEntries()) got.push([e.name, e.entryType]);
    });
    po.observe({ entryTypes: ['measure'] });
    performance.mark('m259-a');
    performance.measure('m259-m', 'm259-a');
    const syncCount = got.length;
    await new Promise(r => setTimeout(r, 50));
    po.disconnect();
    return { ok: syncCount === 0 && got.length === 1
      && got[0][0] === 'm259-m' && got[0][1] === 'measure', got, syncCount };
  }));

  await runCheck('4 instanceof chain + mark/measure/getEntries objects', async () => ev(() => {
    const m = performance.mark('m259-inst');
    const ms = performance.measure('m259-inst-m', { start: 0, duration: 5 });
    const nav = performance.getEntriesByType('navigation')[0];
    return { ok: m instanceof PerformanceMark && m instanceof PerformanceEntry
      && ms instanceof PerformanceMeasure && ms instanceof PerformanceEntry
      && nav instanceof PerformanceNavigationTiming && nav instanceof PerformanceEntry
      && Object.prototype.toString.call(m) === '[object PerformanceMark]'
      && performance.getEntriesByName('m259-inst')[0] instanceof PerformanceMark,
      tag: Object.prototype.toString.call(m) };
  }));

  await runCheck('5 takeRecords drains + disconnect stops', async () => ev(async () => {
    let calls = 0;
    const po = new PerformanceObserver(() => { calls++; });
    po.observe({ type: 'mark' });
    performance.mark('m259-t1');
    const taken = po.takeRecords().map(e => e.name);
    await new Promise(r => setTimeout(r, 30));
    const callsAfterTake = calls;
    performance.mark('m259-t2');
    po.disconnect();
    await new Promise(r => setTimeout(r, 30));
    return { ok: taken.includes('m259-t1') && callsAfterTake === 0 && calls === 0,
      taken, calls };
  }));

  await runCheck('6 observe validation errors', async () => ev(() => {
    const po = new PerformanceObserver(() => {});
    let errors = 0;
    const bad = [
      () => po.observe({ type: 'resource' }),
      () => po.observe({ type: 'longtask', buffered: true }),
      () => po.observe({ entryTypes: ['mark'], buffered: true }),
      () => po.observe({ entryTypes: ['mark'], type: 'mark' }),
      () => po.observe({ entryTypes: [] }),
      () => po.observe({}),
      () => po.observe(),
      () => new PerformanceObserver(),
      () => PerformanceObserver(() => {}),
    ];
    for (const fn of bad) { try { fn(); } catch (e) { if (e.name === 'TypeError') errors++; } }
    po.disconnect();
    return { ok: errors === bad.length, errors };
  }));

  await runCheck('7 buffered navigation + duration frozen', async () => ev(async () => {
    const got = [];
    const po = new PerformanceObserver(list => {
      for (const e of list.getEntries()) got.push([e.entryType, e.startTime, e.duration, e.type]);
    });
    po.observe({ type: 'navigation', buffered: true });
    await new Promise(r => setTimeout(r, 50));
    po.disconnect();
    const d1 = performance.getEntriesByType('navigation')[0].duration;
    await new Promise(r => setTimeout(r, 60));
    const d2 = performance.getEntriesByType('navigation')[0].duration;
    return { ok: got.length === 1 && got[0][0] === 'navigation' && got[0][1] === 0
      && got[0][3] === 'navigate' && d1 === d2 && d1 >= 0, got, d1, d2 };
  }));

  await runCheck('8 non-buffered misses old + re-observe after disconnect', async () => ev(async () => {
    performance.mark('m259-before');
    const got = [];
    const po = new PerformanceObserver(list => {
      for (const e of list.getEntries()) got.push(e.name);
    });
    po.observe({ type: 'mark' });
    await new Promise(r => setTimeout(r, 30));
    const missedOld = !got.includes('m259-before');
    po.disconnect();
    po.observe({ type: 'mark', buffered: true });
    await new Promise(r => setTimeout(r, 30));
    po.disconnect();
    return { ok: missedOld && got.includes('m259-before'), got, missedOld };
  }));


} finally {
  try { await browser?.close(); } catch {}
  proc.kill(); srv.close();
}
const passed = results.filter(Boolean).length;
console.error(`[m259] ${passed}/${results.length} passed`);
process.exit(passed === results.length && results.length === 8 ? 0 : 1);
