// JS-compat diagnostics round 3 (testing #3): is location.pathname
// stale only when read in the SAME evaluate as pushState, or also in
// a later command? And does back() wipe evaluate-registered page state
// (fresh realm) while fixture-registered listeners still see popstate?
// Exit 0 = probe completed.
// Usage: node jscompat-diag3.mjs

import { spawn } from 'node:child_process';
import http from 'node:http';
import puppeteer from 'puppeteer-core';

const veyraBin = new URL(
  '../../../../target/debug/veyra',
  import.meta.url,
).pathname;
const sleep = (ms) => new Promise((r) => setTimeout(r, ms));

const fixtureHtml =
  '<!doctype html><html><head><title>Diag3</title></head><body>' +
  '<div id="pop">unset</div>' +
  '<script>' +
  'window.addEventListener(\'popstate\', () => {' +
  '  document.getElementById(\'pop\').textContent = \'popstate:\' + location.pathname;' +
  '});' +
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
  await page.goto(fixtureUrl, { timeout: 30_000 });
  // Same-evaluate read vs later-command read.
  const sameEval = await page.evaluate(() => {
    history.pushState({}, '', '/pushed3');
    return location.pathname;
  });
  const laterEval = await page.evaluate(() => location.pathname);
  console.log(JSON.stringify({ same_evaluate_pathname: sameEval, later_command_pathname: laterEval, tab_url: page.url() }));
  // Evaluate-registered state vs fixture-registered popstate listener.
  await page.evaluate(() => { window.__evalMarker = 'eval-state'; });
  await page.evaluate(() => { history.back(); });
  await sleep(1200);
  const afterBack = await page.evaluate(() => ({
    evalMarker: typeof window.__evalMarker === 'undefined' ? '<wiped>' : window.__evalMarker,
    popMarker: document.getElementById('pop').textContent,
    pathname: location.pathname,
  }));
  console.log(JSON.stringify({ after_back: afterBack, tab_url: page.url() }));
  await browser.close();
} catch (error) {
  console.error(`[jscompat-diag3] ERROR ${error?.message ?? error}`);
  code = 1;
} finally {
  if (server.exitCode === null) server.kill('SIGTERM');
  fixture.close();
}
process.exit(code);
