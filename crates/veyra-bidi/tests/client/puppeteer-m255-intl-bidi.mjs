// Gate M255 (Puppeteer BiDi): Intl all locales intl_bundled.
// Twin: playwright-m255-intl.mjs
import http from 'node:http';
import { spawn } from 'node:child_process';
import puppeteer from 'puppeteer-core';
const veyraBin = process.env.VEYRA_BIN || new URL('../../../../target/debug/veyra', import.meta.url).pathname;
const srv = http.createServer((req, res) => {
  if (req.url === '/worker.js') {
    res.writeHead(200, { 'content-type': 'text/javascript', 'cache-control': 'no-store' });
    return res.end("self.onmessage=()=>self.postMessage(new Intl.NumberFormat('id-ID').format(1234567.89))");
  }
  res.writeHead(200, { 'content-type': 'text/html', 'cache-control': 'no-store' });
  res.end('<!doctype html><title>Gate</title><body>x</body>');
});
await new Promise(r => srv.listen(0, '127.0.0.1', r));
const origin = `http://127.0.0.1:${srv.address().port}`;
const proc = spawn(veyraBin, ['bidi', '--port', '0'], { stdio: ['ignore', 'pipe', 'pipe'] });
let out = '', err = ''; proc.stdout.on('data', d => out += d); proc.stderr.on('data', d => err += d);
const endpoint = await new Promise((resolve, reject) => { const t = setTimeout(() => reject(new Error(err)), 10000); const c = () => { const m = out.match(/(ws:\/\/127\.0\.0\.1:\d+\/\S*)/); if (m) { clearTimeout(t); resolve(m[1]); } else setTimeout(c, 50); }; c(); });
const results = []; const record = (n, ok, d = '') => { results.push(!!ok); console.error(`[m255] ${ok ? 'PASS' : 'FAIL'} ${n}${ok ? '' : ': ' + d}`); };
const runCheck = async (n, fn) => { try { const r = await fn(); record(n, r?.ok === true, JSON.stringify(r)); } catch (e) { record(n, false, String(e?.message ?? e)); } };
let browser;
try {
  browser = await puppeteer.connect({ browserWSEndpoint: endpoint, protocol: 'webDriverBiDi' }); const page = await browser.newPage(); page.setDefaultTimeout(30000);
  await page.goto(origin + '/');
  const ev = (fn, arg) => page.evaluate(fn, arg);

  await runCheck('1 constructors present, partials absent', async () => ev(() => {
    const present = ['Collator','DateTimeFormat','ListFormat','Locale','NumberFormat','PluralRules','Segmenter']
      .every(k => typeof Intl[k] === 'function');
    const absent = ['RelativeTimeFormat','DisplayNames','DurationFormat']
      .every(k => typeof Intl[k] === 'undefined');
    return { ok: typeof Intl === 'object' && present && absent };
  }));

  await runCheck('2 NumberFormat en/id grouping', async () => ev(() => {
    const en = new Intl.NumberFormat('en-US').format(1234567.89);
    const id = new Intl.NumberFormat('id-ID').format(1234567.89);
    return { ok: en === '1,234,567.89' && id === '1.234.567,89', en, id };
  }));

  await runCheck('3 DateTimeFormat en/id', async () => ev(() => {
    const d = new Date(Date.UTC(2026, 11, 27));
    const en = new Intl.DateTimeFormat('en-US', { dateStyle: 'full', timeZone: 'UTC' }).format(d);
    const id = new Intl.DateTimeFormat('id-ID', { dateStyle: 'full', timeZone: 'UTC' }).format(d);
    return { ok: en.includes('December 27, 2026') && id === 'Minggu, 27 Desember 2026', en, id };
  }));

  await runCheck('4 resolvedOptions honest + canonical locales', async () => ev(() => {
    // All locales (El 2026-12-27): fr/zh resolve and format
    // in their own locale, honestly.
    const frFmt = new Intl.NumberFormat('fr-FR');
    const fr = frFmt.resolvedOptions().locale;
    const frOut = frFmt.format(1234567.89);
    const zhFmt = new Intl.NumberFormat('zh-CN');
    const zh = zhFmt.resolvedOptions().locale;
    const zhOut = zhFmt.format(1234567.89);
    const supported = Intl.NumberFormat.supportedLocalesOf(['fr-FR', 'zh-CN', 'en-US', 'id-ID']).join(',');
    const canon = Intl.getCanonicalLocales(['en-us', 'ID-id', 'fr-fr']).join(',');
    const bad = (() => { try { Intl.getCanonicalLocales(['not_a_locale!']); return 'no-throw'; }
      catch (e) { return e.constructor.name; } })();
    return { ok: fr.startsWith('fr') && frOut !== '1,234,567.89' && zh.startsWith('zh')
      && zhOut === '1,234,567.89' && supported === 'fr-FR,zh-CN,en-US,id-ID'
      && canon === 'en-US,id-ID,fr-FR' && bad === 'RangeError', fr, frOut, zh, zhOut, supported, canon, bad };
  }));

  await runCheck('5 Collator + PluralRules + ListFormat', async () => ev(() => {
    const cmp = new Intl.Collator('id').compare('a', 'b');
    const pr = [new Intl.PluralRules('en').select(1), new Intl.PluralRules('en').select(2)].join('/');
    const lf = new Intl.ListFormat('en').format(['a', 'b', 'c']);
    return { ok: cmp < 0 && pr === 'one/other' && lf === 'a, b, and c', cmp, pr, lf };
  }));

  await runCheck('6 Segmenter + Locale', async () => ev(() => {
    const seg = [...new Intl.Segmenter('en', { granularity: 'word' }).segment('hi there')].length;
    const loc = new Intl.Locale('id-ID');
    return { ok: seg === 3 && loc.language === 'id' && loc.region === 'ID', seg };
  }));

  await runCheck('7 partials labelled: currency throws, percent, tz', async () => ev(() => {
    let currency; try { currency = new Intl.NumberFormat('en-US',
      { style: 'currency', currency: 'USD' }).format(1234.5); }
      catch (e) { currency = 'THROW:' + e.constructor.name; }
    const percent = new Intl.NumberFormat('en-US', { style: 'percent' }).format(0.256);
    const tz = new Intl.DateTimeFormat('en-US').resolvedOptions().timeZone;
    // Honest-partial pin: currency must not silently format wrong.
    return { ok: currency.startsWith('THROW'), currency, percent, tz };
  }));

  await runCheck('8 worker Intl + old surface', async () => ev(async () => {
    const w = new Worker('/worker.js');
    const got = await new Promise((res, rej) => { w.onmessage = e => res(e.data);
      w.onerror = e => rej(new Error(e.message)); w.postMessage(1); setTimeout(() => rej(new Error('timeout')), 8000); });
    w.terminate();
    const old = [typeof ReadableStream, typeof EventSource, document.title].join(',');
    return { ok: got === '1.234.567,89' && old === 'function,function,Gate', got, old };
  }));

} finally {
  try { await browser?.close(); } catch {}
  proc.kill(); srv.close();
}
const passed = results.filter(Boolean).length;
console.error(`[m255] ${passed}/${results.length} passed`);
process.exit(passed === results.length && results.length === 8 ? 0 : 1);
