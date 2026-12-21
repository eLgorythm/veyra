// JS-compat diagnostics round 2 (testing #3): settle the remaining
// questions from round 1. (1) window.onerror: direct call + `error`
// event listener on a page whose parser script throws. (2) Does
// addEventListener accept an options object ({once:true})?
// (3) history.back() after pushState with a PLAIN popstate listener.
// Exit 0 = probe completed.
// Usage: node jscompat-diag2.mjs

import { spawn } from 'node:child_process';
import http from 'node:http';
import puppeteer from 'puppeteer-core';

const veyraBin = new URL(
  '../../../../target/debug/veyra',
  import.meta.url,
).pathname;
const sleep = (ms) => new Promise((r) => setTimeout(r, ms));

const fixtureHtml =
  '<!doctype html><html><head><title>Diag2</title></head><body>' +
  '<div id="err-ev">unset</div><div id="onerr">unset</div>' +
  '<script>' +
  'window.__errEv = [];' +
  'window.addEventListener(\'error\', (e) => { window.__errEv.push(String(e.message || e.type)); });' +
  'window.onerror = function (m) { window.__onerr = String(m); };' +
  '</script>' +
  '<script>throw new Error(\'boom-diag2\');</script>' +
  '<script>' +
  'document.getElementById(\'err-ev\').textContent = window.__errEv.join(\'|\') || \'<empty>\';' +
  'document.getElementById(\'onerr\').textContent = window.__onerr || \'<empty>\';' +
  '</script>' +
  '</body></html>';
const fixture = http.createServer((req, res) => {
  res.writeHead(200, { 'content-type': 'text/html' });
  res.end(fixtureHtml);
});
await new Promise((resolve) => fixture.listen(0, '127.0.0.1', resolve));
const fixtureUrl = `http://127.0.0.1:${fixture.address().port}/`;

let code = 0;
const server = spawn(veyraBin, ['bidi', '--port', '0'], {
  stdio: ['ignore', 'pipe', 'pipe'],
});
let serverOut = '';
let serverErr = '';
server.stdout.on('data', (d) => { serverOut += d.toString(); });
server.stderr.on('data', (d) => { serverErr += d.toString(); });
const pageErrors = [];
try {
  const bidiWs = await new Promise((resolve, reject) => {
    const timer = setTimeout(() => reject(new Error(`no ws URL in 10s: ${serverErr}`)), 10_000);
    const onData = () => {
      const m = serverOut.match(/webSocketDebuggerUrl: (ws:\/\/127\.0\.0\.1:\d+\/\S*)/)
        || serverOut.match(/(ws:\/\/127\.0\.0\.1:\d+\/\S*)/);
      if (m) { clearTimeout(timer); resolve(m[1]); }
    };
    server.stdout.on('data', onData);
    server.on('exit', (c) => { clearTimeout(timer); reject(new Error(`server exited ${c}: ${serverErr}`)); });
    onData();
  });
  const browser = await puppeteer.connect({ browserWSEndpoint: bidiWs, protocol: 'webDriverBiDi' });
  const page = await browser.newPage();
  page.setDefaultTimeout(30_000);
  page.on('pageerror', (e) => pageErrors.push(String(e?.message ?? e)));
  await page.goto(fixtureUrl, { timeout: 30_000 });
  await sleep(500);
  const text = (id) => page.evaluate((i) => document.getElementById(i)?.textContent ?? '<missing>', id);
  console.log(JSON.stringify({
    error_event_listener: await text('err-ev'),
    window_onerror: await text('onerr'),
    pageErrors,
  }));
  // (1b) Is the onerror slot itself functional when called directly?
  const direct = await page.evaluate(() => {
    window.__direct = '<empty>';
    window.onerror = function (m) { window.__direct = 'called:' + String(m); };
    try { window.onerror('direct-msg'); return window.__direct; }
    catch (e) { return 'THROWS:' + e.name; }
  });
  console.log(JSON.stringify({ onerror_direct_call: direct }));
  // (2) addEventListener with an options object.
  const opts = await page.evaluate(() => {
    try {
      const h = () => {};
      document.body.addEventListener('click', h, { once: true });
      document.body.removeEventListener('click', h, { once: true });
      return 'options-ok';
    } catch (e) { return 'THROWS:' + e.name + ':' + (e.message ?? ''); }
  });
  console.log(JSON.stringify({ addEventListener_options_object: opts }));
  // (3) history.back() after pushState, PLAIN popstate listener.
  await page.evaluate(() => {
    window.__pop = '<none>';
    window.addEventListener('popstate', () => { window.__pop = 'popstate:' + location.pathname; });
    history.pushState({}, '', '/pushed2');
  });
  await sleep(200);
  console.log(JSON.stringify({ after_pushState_url: page.url() }));
  await page.evaluate(() => { history.back(); });
  await sleep(1500);
  const pop = await page.evaluate(() => window.__pop);
  console.log(JSON.stringify({ popstate_after_back: pop, url_after_back: page.url() }));
  // (3b) history.forward() back to the pushed entry?
  await page.evaluate(() => { history.forward(); });
  await sleep(1500);
  console.log(JSON.stringify({ url_after_forward: page.url() }));
  await browser.close();
} catch (error) {
  console.error(`[jscompat-diag2] ERROR ${error?.message ?? error}`);
  code = 1;
} finally {
  if (server.exitCode === null) server.kill('SIGTERM');
  fixture.close();
}
process.exit(code);
