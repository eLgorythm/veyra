// JS-compat diagnostics round 2 (testing #3): separate the two CDP
// keyboard symptoms — (a) click doesn't focus, (b) key events don't
// dispatch. Focus the input from JS first, then type via CDP.
// Exit 0 = probe completed.
// Usage: node jscompat-diag-cdp-kbd2.mjs

import { spawn } from 'node:child_process';
import http from 'node:http';
import fs from 'node:fs';
import path from 'node:path';
import { chromium } from 'playwright-core';

const veyraBin = new URL(
  '../../../../target/debug/veyra',
  import.meta.url,
).pathname;
const FIXTURES = new URL(
  '../../../../tests/jscompat-fixtures/',
  import.meta.url,
).pathname;
const sleep = (ms) => new Promise((r) => setTimeout(r, ms));

const MIME = { '.html': 'text/html', '.js': 'text/javascript', '.mjs': 'text/javascript', '.json': 'application/json' };
const fixture = http.createServer((req, res) => {
  const url = new URL(req.url, 'http://127.0.0.1');
  const file = path.join(FIXTURES, decodeURIComponent(url.pathname));
  if (!file.startsWith(FIXTURES) || !fs.existsSync(file)) { res.writeHead(404); res.end('nf'); return; }
  res.writeHead(200, { 'content-type': MIME[path.extname(file)] ?? 'application/octet-stream' });
  res.end(fs.readFileSync(file));
});
await new Promise((resolve) => fixture.listen(0, '127.0.0.1', resolve));
const furl = (n) => `http://127.0.0.1:${fixture.address().port}/${n}`;

let code = 0;
const server = spawn(veyraBin, ['devtools', '--port', '0'], {
  stdio: ['ignore', 'pipe', 'pipe'],
});
let serverOut = '';
let serverErr = '';
server.stdout.on('data', (d) => { serverOut += d.toString(); });
server.stderr.on('data', (d) => { serverErr += d.toString(); });
try {
  const cdpPort = await new Promise((resolve, reject) => {
    const timer = setTimeout(() => reject(new Error(`no port in 10s: ${serverErr}`)), 10_000);
    const check = () => {
      const m = serverOut.match(/listening on 127\.0\.0\.1:(\d+)/);
      if (m) { clearTimeout(timer); resolve(Number(m[1])); }
    };
    server.stdout.on('data', check);
    server.on('exit', (c) => { clearTimeout(timer); reject(new Error(`server exited ${c}: ${serverErr}`)); });
    check();
  });
  const browser = await chromium.connectOverCDP(`http://127.0.0.1:${cdpPort}`, { timeout: 10_000 });
  const context = browser.contexts()[0] ?? (await browser.newContext());
  const page = await context.newPage();
  page.setDefaultTimeout(30_000);
  await page.goto(furl('event-handling.html'), { timeout: 30_000 });
  const text = (id) => page.evaluate((i) => document.getElementById(i)?.textContent ?? '<missing>', id);
  // JS focus first, then CDP typing.
  await page.evaluate(() => { document.getElementById('inp').focus(); });
  console.log(JSON.stringify({
    activeElement_after_js_focus: await page.evaluate(() => document.activeElement?.id ?? '<none>'),
  }));
  await page.keyboard.type('q');
  await sleep(300);
  console.log(JSON.stringify({
    keylog_after_js_focus_plus_type: await text('keylog'),
    input_value: await page.evaluate(() => document.getElementById('inp').value),
    inputlog: await text('inputlog'),
  }));
  // Does a CDP click on the BUTTON fire its click handler? (mouse path sanity)
  await page.click('#btn');
  await sleep(200);
  console.log(JSON.stringify({ click_count_after_cdp_click: await text('click') }));
  await browser.close();
} catch (error) {
  console.error(`[jscompat-diag-cdp-kbd2] ERROR ${error?.message ?? error}`);
  code = 1;
} finally {
  if (server.exitCode === null) server.kill('SIGTERM');
  fixture.close();
}
process.exit(code);
