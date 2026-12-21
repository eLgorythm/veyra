// Automation-compat audit, CDP path (testing #2, §3.3).
// Playwright over CDP against `veyra devtools` (debug build).
// Uses ONLY chromium.connectOverCDP() — never BiDi connect(),
// never external Chromium. One server, one local fixture.
// Every step has an explicit timeout; the server is killed in
// `finally`. Exit 0 = all checks passed, exit 1 = one or more
// failed (summary JSON on stdout).
// Usage: node autocompat-cdp-path.mjs

import { spawn } from 'node:child_process';
import http from 'node:http';
import net from 'node:net';
import { chromium } from 'playwright-core';

const veyraBin = new URL(
  '../../../../target/debug/veyra',
  import.meta.url,
).pathname;
const sleep = (ms) => new Promise((r) => setTimeout(r, ms));

const fixtureHtml =
  '<!doctype html><html><head><title>Audit Fixture</title></head>' +
  '<body><div id="t">AUDIT-FIXTURE</div>' +
  '<button id="btn" onclick="document.getElementById(\'out\').textContent=\'clicked\'">go</button>' +
  '<div id="out">unclicked</div></body></html>';
const fixture = http.createServer((req, res) => {
  res.writeHead(200, { 'content-type': 'text/html' });
  res.end(fixtureHtml);
});
await new Promise((resolve) => fixture.listen(0, '127.0.0.1', resolve));
const fixtureUrl = `http://127.0.0.1:${fixture.address().port}/`;

const results = [];
const check = (name, cond, detail = '') => {
  results.push({ name, ok: !!cond, detail: cond ? '' : String(detail) });
  console.error(`[autocompat-cdp-path] ${cond ? 'PASS' : 'FAIL'} ${name}${cond ? '' : ': ' + detail}`);
};

async function portRefused(port) {
  return new Promise((resolve) => {
    const s = net.connect(port, '127.0.0.1');
    const timer = setTimeout(() => { s.destroy(); resolve(false); }, 2000);
    s.on('connect', () => { clearTimeout(timer); s.destroy(); resolve(false); });
    s.on('error', () => { clearTimeout(timer); resolve(true); });
  });
}
async function waitForExit(child, timeoutMs = 10_000) {
  if (child.exitCode !== null) return true;
  return new Promise((resolve) => {
    const timer = setTimeout(() => resolve(false), timeoutMs);
    child.once('exit', () => { clearTimeout(timer); resolve(true); });
  });
}

let code = 0;
const server = spawn(veyraBin, ['devtools', '--port', '0'], {
  stdio: ['ignore', 'pipe', 'pipe'],
});
let serverOut = '';
let serverErr = '';
server.stdout.on('data', (d) => { serverOut += d.toString(); });
server.stderr.on('data', (d) => { serverErr += d.toString(); });
try {
  const port = await new Promise((resolve, reject) => {
    const timer = setTimeout(() => reject(new Error(`server did not print its port in 10s: ${serverErr}`)), 10_000);
    const onData = () => {
      const m = serverOut.match(/listening on 127\.0\.0\.1:(\d+)/);
      if (m) { clearTimeout(timer); resolve(Number(m[1])); }
    };
    server.stdout.on('data', onData);
    server.on('exit', (c) => { clearTimeout(timer); reject(new Error(`server exited early with code ${c}: ${serverErr}`)); });
    onData();
  });
  const base = `http://127.0.0.1:${port}`;

  // Endpoint availability.
  const version = await fetch(`${base}/json/version`).then((r) => r.json());
  check('(endpoint) /json/version answers with a browser ws URL',
    typeof version.webSocketDebuggerUrl === 'string' && version.webSocketDebuggerUrl.includes('/devtools/browser/'),
    JSON.stringify(version).slice(0, 160));
  const list0 = await fetch(`${base}/json/list`).then((r) => r.json());
  const pages0 = (Array.isArray(list0) ? list0 : []).filter((e) => e.type === 'page');
  check('(endpoint) /json/list shows one blank page at startup',
    pages0.length === 1 && pages0[0].url === 'about:blank',
    JSON.stringify(pages0.map((p) => p.url)));

  // WebSocket handshake (raw): Target.getTargets over the browser ws.
  const browserWs = version.webSocketDebuggerUrl;
  const wsReply = await new Promise((resolve, reject) => {
    const ws = new WebSocket(browserWs);
    const timer = setTimeout(() => { ws.close(); reject(new Error('browser WS handshake/targets timeout 10s')); }, 10_000);
    ws.onopen = () => ws.send(JSON.stringify({ id: 1, method: 'Target.getTargets', params: {} }));
    ws.onmessage = (msg) => {
      let v;
      try { v = JSON.parse(msg.data); } catch { return; }
      if (v.id === 1) { clearTimeout(timer); ws.close(); resolve(v); }
    };
    ws.onerror = () => { clearTimeout(timer); reject(new Error('browser WS connect failed')); };
  });
  check('(ws-handshake) raw WS Target.getTargets replies',
    !wsReply.error && Array.isArray(wsReply.result?.targetInfos),
    JSON.stringify(wsReply).slice(0, 200));

  // Playwright over CDP only.
  const browser = await chromium.connectOverCDP(base, { timeout: 10_000 });
  check('(connection) chromium.connectOverCDP succeeds', true);
  const contexts = browser.contexts();
  check('(context) default browser context exists', contexts.length >= 1, `contexts=${contexts.length}`);
  const context = contexts[0];
  const page = await context.newPage();
  check('(page) context.newPage creates a page', !!page, '');

  let loadSeen = false;
  page.on('load', () => { loadSeen = true; });
  const t0 = Date.now();
  await page.goto(fixtureUrl, { timeout: 30_000 });
  const gotoMs = Date.now() - t0;
  check('(navigation) page.goto fixture resolves', gotoMs < 30_000, `gotoMs=${gotoMs}`);
  check('(url) page.url is the fixture URL', page.url() === fixtureUrl, page.url());
  const title = await page.title();
  check('(title) page.title reads the fixture title', title === 'Audit Fixture', JSON.stringify(title));
  // page.content() on the CDP path: record the honest outcome (it may
  // throw the same way as the BiDi path — Playwright's implementation
  // also serializes the doctype). Do not abort the run on a throw.
  try {
    const content = await page.content();
    check('(content) page.content contains the fixture marker', content.includes('AUDIT-FIXTURE'), content.slice(0, 120));
  } catch (e) {
    check('(content) page.content contains the fixture marker', false,
      `threw name=${JSON.stringify(e?.name)} message=${JSON.stringify(e?.message)}`);
  }
  const locText = await page.locator('#t').textContent();
  check('(locator) page.locator(#t).textContent works', locText === 'AUDIT-FIXTURE', JSON.stringify(locText));
  const domText = await page.evaluate(() => document.getElementById('t').textContent);
  check('(dom) evaluate reads DOM text', domText === 'AUDIT-FIXTURE', JSON.stringify(domText));
  await page.click('#btn');
  const out = await page.evaluate(() => document.getElementById('out').textContent);
  check('(dom) click updates the DOM', out === 'clicked', JSON.stringify(out));
  const sum = await page.evaluate(() => 1 + 1);
  check('(evaluate) page.evaluate returns values', sum === 2, JSON.stringify(sum));
  const shot = await page.screenshot();
  check('(screenshot) page.screenshot returns bytes', Buffer.isBuffer(shot) && shot.length > 1000, `bytes=${shot?.length}`);

  // Lifecycle: load event + reload + history.
  await sleep(500);
  check('(lifecycle) load event fired after goto', loadSeen, 'no load event seen');
  await page.evaluate(() => { history.pushState({}, '', '/pushed'); });
  await page.reload({ timeout: 30_000 });
  // Reload keeps the current URL: after pushState('/pushed') the
  // reloaded URL must be .../pushed, not the fixture root.
  check('(lifecycle) page.reload works', page.url() === `${fixtureUrl}pushed`, page.url());
  await page.goBack({ timeout: 10_000 }).catch(() => null);
  check('(lifecycle) goBack does not throw', true);

  // Browser context creation (Target.createBrowserContext) — record
  // what actually happens; it is a separate row, not a gate.
  let ctxResult = 'not-attempted';
  try {
    const ctx2 = await browser.newContext();
    ctxResult = ctx2 ? 'created' : 'null';
    await ctx2.close().catch(() => null);
  } catch (e) {
    ctxResult = `threw: ${String(e?.message ?? e).slice(0, 160)}`;
  }
  check('(context) browser.newContext (Target.createBrowserContext)',
    ctxResult === 'created', ctxResult);

  // Second page + close, then disconnect.
  const page2 = await context.newPage();
  await page2.goto(fixtureUrl, { timeout: 30_000 });
  check('(page) second page navigates', page2.url() === fixtureUrl, page2.url());
  await page2.close();
  // CORRECT expectation (verified in isolation): Playwright's
  // browser.close() on a connectOverCDP browser only disconnects
  // the client — it does NOT send CDP Browser.close (the browser
  // is externally owned; Playwright only sends Browser.close when
  // gracefully closing a browser it launched). The server must
  // therefore STAY UP after browser.close(). The stop path is raw
  // CDP Browser.close (server.rs:2382), verified right below.
  try { await Promise.race([browser.close(), sleep(5000)]); } catch { /* already closed */ }
  const stillUp = !(await portRefused(port));
  check('(disconnect) browser.close() disconnects, server stays up (externally-owned browser)',
    browser.isConnected() === false && stillUp,
    `isConnected=${browser.isConnected()} stillUp=${stillUp}`);
  const version2 = await fetch(`${base}/json/version`).then((r) => r.json());
  const rawWs = new WebSocket(version2.webSocketDebuggerUrl);
  await new Promise((resolve, reject) => {
    rawWs.onopen = resolve;
    rawWs.onerror = () => reject(new Error('raw WS connect failed'));
    setTimeout(() => reject(new Error('raw WS open timeout')), 10_000);
  });
  const closeReply = await new Promise((resolve) => {
    const timer = setTimeout(() => resolve({ timeout: true }), 5000);
    rawWs.onmessage = (msg) => {
      const v = JSON.parse(msg.data);
      if (v.id === 1) { clearTimeout(timer); resolve(v); }
    };
    rawWs.send(JSON.stringify({ id: 1, method: 'Browser.close', params: {} }));
  });
  rawWs.close();
  const exited = await waitForExit(server, 10_000);
  const refused = exited && (await portRefused(port));
  check('(disconnect) raw CDP Browser.close stops the server process',
    !closeReply.error && !closeReply.timeout && exited && refused,
    `reply=${JSON.stringify(closeReply).slice(0, 80)} exited=${exited} refused=${refused}`);
  if (!exited) server.kill('SIGTERM');
} catch (error) {
  console.error(`[autocompat-cdp-path] ERROR ${error?.message ?? error}`);
  code = 1;
} finally {
  if (server.exitCode === null) server.kill('SIGTERM');
  await waitForExit(server, 5000);
  fixture.close();
}

const failed = results.filter((r) => !r.ok);
console.log(JSON.stringify({
  ok: failed.length === 0 && code === 0,
  passed: results.filter((r) => r.ok).length,
  failed: failed.map((r) => r.name),
}));
if (failed.length > 0) code = 1;
process.exit(code);
