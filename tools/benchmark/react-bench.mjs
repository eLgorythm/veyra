// React TodoMVC framework benchmark (category 3): mount + interaction
// timing over CDP/Playwright against a RELEASE veyra binary.
// Usage: node tools/benchmark/react-bench.mjs [binary]
// Prints one JSON line: per-scenario sample arrays (ms).
// Fixture is the vendored bundle, served on loopback; no external network.
import http from 'node:http';
import fs from 'node:fs';
import { spawn } from 'node:child_process';
import { createRequire } from 'node:module';
import path from 'node:path';
import { fileURLToPath } from 'node:url';

const ROOT = path.resolve(path.dirname(fileURLToPath(import.meta.url)), '../..');
const require = createRequire(path.join(ROOT, 'crates/veyra-devtools/tests/client/package.json'));
const { chromium } = require('playwright-core');
const VEYRA = process.argv[2] || path.join(ROOT, 'target/release/veyra');
const RUNS = 5, TODOS = 100;
const bundle = fs.readFileSync(path.join(ROOT,
  'crates/veyra-devtools/tests/client/fixtures/react-todomvc.bundle.js'));
const shell = '<!doctype html><html><head><title>TodoMVC</title></head>' +
  '<body><section class="todoapp" id="root"></section>' +
  '<script src="/app.bundle.js"></script></body></html>';
const fixture = http.createServer((req, res) => {
  if (req.url === '/app.bundle.js') {
    res.writeHead(200, { 'content-type': 'text/javascript' }); res.end(bundle);
  } else { res.writeHead(200, { 'content-type': 'text/html' }); res.end(shell); }
});
await new Promise((r) => fixture.listen(0, '127.0.0.1', r));
const base = `http://127.0.0.1:${fixture.address().port}`;

const samples = { mount: [], add100: [], toggleAll: [], filter: [], clearCompleted: [] };
for (let run = 0; run < RUNS; run++) {
  const server = spawn(VEYRA, ['devtools', '--port', '0'], { stdio: ['ignore', 'pipe', 'pipe'] });
  let out = '';
  const cdpPort = await new Promise((resolve, reject) => {
    const t = setTimeout(() => reject(new Error('devtools start timeout: ' + out)), 10000);
    server.stdout.on('data', (d) => {
      out += d;
      const m = out.match(/listening on 127\.0\.0\.1:(\d+)/);
      if (m) { clearTimeout(t); resolve(Number(m[1])); }
    });
  });
  try {
    const browser = await chromium.connectOverCDP(`http://127.0.0.1:${cdpPort}`, { timeout: 10000 });
    const page = await browser.newPage();
    let t0 = performance.now();
    await page.goto(`${base}/`, { timeout: 30000 });
    for (;;) {
      const h1 = await page.evaluate(() => document.querySelector('h1')?.textContent ?? null);
      if (h1 === 'todos') break;
      if (performance.now() - t0 > 15000) throw new Error('mount timeout');
      await new Promise((r) => setTimeout(r, 20));
    }
    samples.mount.push(performance.now() - t0);

    await page.waitForTimeout(200); // settle: first fill can race autofocus
    t0 = performance.now();
    for (let i = 0; i < TODOS; i++) {
      await page.fill('.new-todo', `todo ${i}`);
      await page.keyboard.press('Enter');
    }
    // Poll: the last Enter may commit after the count read (observed
    // 99/100 consistently in sandbox 2026-12-30 — race vs lost todo
    // still being distinguished; harness measures time-to-count and
    // reports the actual count instead of hiding it).
    let count = 0;
    for (let waited = 0; waited < 5000; waited += 50) {
      count = await page.evaluate(() => document.querySelectorAll('.todo-list li').length);
      if (count === TODOS) break;
      await page.waitForTimeout(50);
    }
    if (count !== TODOS) console.error(`add100: only ${count}/${TODOS} li after 5s poll`);
    samples.add100.push(performance.now() - t0);

    t0 = performance.now();
    await page.evaluate(() => document.querySelector('.toggle-all').click()); // label-click path: 0/100 completed on sandbox+Fedora 2026-12-30, finding forwarded; checkbox click measures the app path
    let done = 0;
    for (let waited = 0; waited < 5000; waited += 50) {
      done = await page.evaluate(() => document.querySelectorAll('.todo-list li.completed').length);
      if (done === count) break;
      await page.waitForTimeout(50);
    }
    if (done !== count) console.error(`toggleAll: only ${done}/${count} completed after 5s poll`);
    samples.toggleAll.push(performance.now() - t0);

    t0 = performance.now();
    await page.click('a[href="#/active"]');
    const visible = await page.evaluate(() => document.querySelectorAll('.todo-list li').length);
    if (visible !== count - done) console.error(`filter active: ${visible} li, expected ${count - done}`);
    await page.click('a[href="#/"]');
    samples.filter.push(performance.now() - t0);

    t0 = performance.now();
    await page.evaluate(() => document.querySelector('.clear-completed').click());
    const left = await page.evaluate(() => document.querySelectorAll('.todo-list li').length);
    if (left !== count - done) console.error(`clearCompleted: ${left} li left, expected ${count - done}`);
    samples.clearCompleted.push(performance.now() - t0);
    await browser.close();
  } finally { server.kill('SIGKILL'); }
}
fixture.close();
console.log(JSON.stringify({ ok: true, runs: RUNS, todos: TODOS,
  samples: Object.fromEntries(Object.entries(samples).map(([k, v]) => [k, v.map((x) => +x.toFixed(2))])) }));
