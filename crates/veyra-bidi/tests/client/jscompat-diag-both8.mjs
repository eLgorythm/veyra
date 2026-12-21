// Timing variant of both7: sleep N ms after goto before the polling evaluate.
// Usage: BOTH7_SLEEP_MS=1000 node /tmp/both7-timing.mjs
import { spawn } from 'node:child_process';
import http from 'node:http';
import fs from 'node:fs';
import path from 'node:path';
import { chromium } from 'playwright-core';
const sleepMs = Number(process.env.BOTH7_SLEEP_MS ?? '0');
const veyraBin = new URL('../../../../target/debug/veyra', import.meta.url).pathname;
const FIXTURES = new URL('../../../../tests/jscompat-fixtures/', import.meta.url).pathname;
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
const server = spawn(veyraBin, ['both', '--cdp-port', '0', '--bidi-port', '0'], { stdio: ['ignore', 'pipe', 'pipe'] });
let serverErr = '';
server.stderr.on('data', (d) => { serverErr += d.toString(); });
try {
  const cdpPort = await new Promise((resolve, reject) => {
    const timer = setTimeout(() => reject(new Error(`no port in 10s: ${serverErr}`)), 10_000);
    const check = () => {
      const m = serverOut.match(/listening on 127\.0\.0\.1:(\d+)/);
      if (m) { clearTimeout(timer); resolve(Number(m[1])); }
    };
    let serverOut = '';
    server.stdout.on('data', (d) => { serverOut += d.toString(); check(); });
    server.on('exit', (c) => { clearTimeout(timer); reject(new Error(`server exited ${c}: ${serverErr}`)); });
  });
  const browser = await chromium.connectOverCDP(`http://127.0.0.1:${cdpPort}`, { timeout: 10_000 });
  const context = browser.contexts()[0] ?? (await browser.newContext());
  const page = await context.newPage();
  await page.goto(furl('async-execution.html'), { timeout: 30_000 });
  console.log(JSON.stringify({ sleepMs, after_goto: await page.evaluate(() => document.getElementById('order')?.textContent ?? '<missing>') }));
  await sleep(sleepMs);
  const order = await page.evaluate(() => {
    return new Promise((resolve) => {
      const deadline = Date.now() + 8000;
      const poll = () => {
        const t = document.getElementById('order')?.textContent;
        if (t && t !== 'unset') resolve(t);
        else if (Date.now() > deadline) resolve(t ?? '<timeout>');
        else setTimeout(poll, 100);
      };
      poll();
    });
  });
  console.log(JSON.stringify({ sleepMs, polling_order: order }));
  await browser.close();
} catch (error) {
  console.error(JSON.stringify({ sleepMs, error: error?.message ?? String(error) }));
  code = 1;
} finally {
  if (server.exitCode === null) server.kill('SIGTERM');
  fixture.close();
}
process.exit(code);
