// Gate (M181, BiDi): bfcache Tier 1. Twin of
// playwright-bfcache.mjs (same fixture, same checks).
// Continue-on-failure recorder. Nondiscriminating: nd1
// title + nd2 history.back typeof.
//
// Usage: node puppeteer-bfcache-bidi.mjs
// Exit 0 = all assertions passed; exit 1 = failure.

import puppeteer from 'puppeteer-core';
import http from 'node:http';
import { spawn } from 'node:child_process';

const veyraBin = process.env.VEYRA_BIN || new URL(
  '../../../../target/debug/veyra',
  import.meta.url,
).pathname;

const pageFor = (name) =>
  '<!doctype html><html><head><title>Page ' + name + '</title></head><body>' +
  '<input id="f" value="">' +
  '<script>' +
  'window.__runs = (window.__runs || 0) + 1;' +
  'window.__log = [];' +
  'window.__ticks = 0;' +
  'addEventListener("pageshow", (e) => window.__log.push(' +
  '  "pageshow:" + e.persisted + ":" + (e instanceof PageTransitionEvent)));' +
  'addEventListener("pagehide", (e) => window.__log.push("pagehide:" + e.persisted));' +
  'addEventListener("popstate", () => window.__log.push("popstate"));' +
  '</script></body></html>';

const fixture = http.createServer((req, res) => {
  const name = req.url.replace('/', '') || 'a';
  res.writeHead(200, { 'content-type': 'text/html' });
  res.end(pageFor(name.toUpperCase()));
});
await new Promise((r) => fixture.listen(0, '127.0.0.1', r));
const base = `http://127.0.0.1:${fixture.address().port}`;
const sleep = (ms) => new Promise((r) => setTimeout(r, ms));

const server = spawn(veyraBin, ['bidi', '--port', '0'], {
  stdio: ['ignore', 'pipe', 'pipe'],
});
let serverOut = '';
let serverErr = '';
server.stdout.on('data', (d) => { serverOut += d; });
server.stderr.on('data', (d) => { serverErr += d; });
const wsUrl = await new Promise((resolve, reject) => {
  const timer = setTimeout(
    () => reject(new Error(`no ws url in 10s; stdout=${serverOut} stderr=${serverErr}`)),
    10_000,
  );
  const poll = () => {
    const m = serverOut.match(/webSocketDebuggerUrl: (ws:\/\/127\.0\.0\.1:\d+\/\S*)/);
    if (m) { clearTimeout(timer); resolve(m[1]); }
    else setTimeout(poll, 50);
  };
  poll();
});

let passed = 0;
const failures = [];
const check = async (step, fn, expected) => {
  try {
    const got = await fn();
    if (got !== expected) {
      failures.push(step);
      console.error(`FAIL ${step}: expected ${JSON.stringify(expected)}, got ${JSON.stringify(got)}`);
      return;
    }
    passed += 1;
    console.error(`${step} OK`);
  } catch (e) {
    failures.push(step);
    console.error(`FAIL ${step}: ${e.message}`);
  }
};

let code = 0;
try {
  const browser = await puppeteer.connect({
    browserWSEndpoint: wsUrl,
    protocol: 'webDriverBiDi',
  });
  const page = await browser.newPage();
  try {

    await page.goto(`${base}/a`, { timeout: 30_000 });
    await check('nd1 main title', async () => page.title(), 'Page A');
    await check('nd2 history.back typeof',
      () => page.evaluate(() => typeof history.back), 'function');

    await check('1 initial pageshow persisted=false + ctor',
      () => page.evaluate(() => {
        const e = new PageTransitionEvent('pageshow', { persisted: true });
        const d = new PageTransitionEvent('pagehide');
        return [window.__log.join(','), e.persisted, d.persisted,
          e instanceof Event, e.type].join('|');
      }), 'pageshow:false:true|true|false|true|pageshow');

    // State on A: JS var, form value, DOM mutation, timer.
    await page.evaluate(() => {
      window.__state = 42;
      document.getElementById('f').value = 'typed';
      const m = document.createElement('div');
      m.id = 'mark';
      m.textContent = 'marked';
      document.body.appendChild(m);
      setInterval(() => { window.__ticks += 1; }, 50);
    });
    await page.goto(`${base}/b`, { timeout: 30_000 });
    await check('2 fresh B pageshow false, runs once',
      () => page.evaluate(() => [window.__log.join(','), window.__runs].join('|')),
      'pageshow:false:true|1');
    await page.evaluate(() => { window.__state = 'bee'; });
    await sleep(250);

    await page.goBack({ timeout: 30_000 });
    await check('3 back restores A state, scripts run once',
      () => page.evaluate(() => [
        window.__state, window.__runs,
        document.getElementById('f').value,
        document.getElementById('mark').textContent,
        document.title,
      ].join('|')), '42|1|typed|marked|Page A');
    await check('4 pagehide/pageshow persisted, popstate order',
      () => page.evaluate(() => window.__log.join(',')),
      'pageshow:false:true,pagehide:true,popstate,pageshow:true:true');
    const ticksAtRestore = await page.evaluate(() => window.__ticks);
    await check('5 timer frozen while parked',
      async () => ticksAtRestore <= 2, true);
    await sleep(220);
    await check('6 timer resumes after restore',
      async () => (await page.evaluate(() => window.__ticks)) > ticksAtRestore,
      true);

    await page.goForward({ timeout: 30_000 });
    await check('7 forward restores B state',
      () => page.evaluate(() => [
        window.__state, window.__runs, window.__log.join(','),
      ].join('|')),
      'bee|1|pageshow:false:true,pagehide:true,popstate,pageshow:true:true');

    await page.goBack({ timeout: 30_000 });
    await check('8 back to A again, still same realm',
      () => page.evaluate(() => [window.__state, window.__runs].join('|')),
      '42|1');

    await page.reload({ timeout: 30_000 });
    await check('9 reload always fresh',
      () => page.evaluate(() => [
        String(window.__state), window.__runs, window.__log.join(','),
        document.getElementById('f').value,
      ].join('|')), 'undefined|1|pageshow:false:true|');

    // Cap: E,F,G,H sequential — parking H's predecessor evicts
    // E (cap 2); walking back to E reloads honestly.
    await page.goto(`${base}/e`, { timeout: 30_000 });
    await page.evaluate(() => { window.__state = 'ee'; });
    await page.goto(`${base}/f`, { timeout: 30_000 });
    await page.goto(`${base}/g`, { timeout: 30_000 });
    await page.goto(`${base}/h`, { timeout: 30_000 });
    await page.goBack({ timeout: 30_000 });
    await page.goBack({ timeout: 30_000 });
    await check('10 within cap: F restored',
      () => page.evaluate(() => [document.title, window.__runs].join('|')),
      'Page F|1');
    await page.goBack({ timeout: 30_000 });
    await check('11 cap evict: E reloads fresh',
      () => page.evaluate(() => [
        document.title, String(window.__state), window.__runs,
        window.__log.join(','),
      ].join('|')), 'Page E|undefined|1|popstate,pageshow:false:true');

    console.log(JSON.stringify({ ok: failures.length === 0, passed, failures }));
    if (failures.length > 0) code = 1;
  } finally {
    await browser.close();
  }
} catch (e) {
  console.error(`FAIL: ${e.message}`);
  code = 1;
} finally {
  server.kill();
  fixture.close();
}
process.exit(code);
