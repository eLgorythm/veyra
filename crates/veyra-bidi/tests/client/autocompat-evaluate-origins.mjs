// Automation-compat audit, evaluate per navigation origin (testing #2, §1).
// Verifies the M122 hang finding in this audit's own runs against ONE
// `veyra both` process: Playwright page.evaluate on (A) a tab Playwright
// navigated itself, (B) the pre-existing blank tab, (C) a tab navigated
// via BiDi — each with a 20 s watchdog, so a hang is a MEASURED result.
// (D) raw CDP Runtime.evaluate on the same B/C tabs (expected to work);
// (E) raw BiDi script.evaluate on the Playwright-navigated tab.
// Exit 0 = the script itself completed all cases (a HANG case is a
// recorded result, not a script failure); exit 1 = infra failure.
// Summary JSON on stdout. Usage: node autocompat-evaluate-origins.mjs

import { spawn } from 'node:child_process';
import http from 'node:http';
import net from 'node:net';
import puppeteer from 'puppeteer-core';
import { chromium } from 'playwright-core';

const veyraBin = new URL(
  '../../../../target/debug/veyra',
  import.meta.url,
).pathname;
const sleep = (ms) => new Promise((r) => setTimeout(r, ms));
const WATCHDOG_MS = 20_000;

const fixtureHtml =
  '<!doctype html><html><head><title>Origin Fixture</title></head>' +
  '<body><div id="t">ORIGIN-FIXTURE</div></body></html>';
const fixture = http.createServer((req, res) => {
  res.writeHead(200, { 'content-type': 'text/html' });
  res.end(fixtureHtml);
});
await new Promise((resolve) => fixture.listen(0, '127.0.0.1', resolve));
const fixtureUrl = `http://127.0.0.1:${fixture.address().port}/`;

const results = [];
const check = (name, cond, detail = '') => {
  results.push({ name, ok: !!cond, detail: cond ? '' : String(detail) });
  console.error(`[autocompat-evaluate-origins] ${cond ? 'PASS' : 'FAIL'} ${name}${cond ? '' : ': ' + detail}`);
};

// Race a promise against a watchdog: { hung:true } if it never settles.
async function withWatchdog(promise, ms = WATCHDOG_MS) {
  let timer;
  const timeout = new Promise((resolve) => {
    timer = setTimeout(() => resolve({ hung: true }), ms);
  });
  const outcome = await Promise.race([
    promise.then((value) => ({ hung: false, value })).catch((e) => ({ hung: false, error: String(e?.message ?? e) })),
    timeout,
  ]);
  clearTimeout(timer);
  return outcome;
}

function rawClient(wsUrl, label) {
  const ws = new WebSocket(wsUrl);
  let nextId = 1;
  const pending = new Map();
  ws.onmessage = (msg) => {
    let value;
    try { value = JSON.parse(msg.data); } catch { return; }
    if (value.type === 'event' || value.id === undefined) return;
    const entry = pending.get(value.id);
    if (entry) { pending.delete(value.id); entry(value); }
  };
  const open = new Promise((resolve, reject) => {
    ws.onopen = resolve;
    ws.onerror = () => reject(new Error(`${label} WebSocket connect failed`));
    setTimeout(() => reject(new Error(`${label} WebSocket open timeout 10s`)), 10_000);
  });
  const call = (method, params = {}) => {
    const id = nextId++;
    return new Promise((resolve, reject) => {
      const timer = setTimeout(() => reject(new Error(`${label} ${method} timed out after 10s`)), 10_000);
      pending.set(id, (reply) => { clearTimeout(timer); resolve(reply); });
      ws.send(JSON.stringify({ id, method, params }));
    });
  };
  return { ws, open, call };
}
const bidiOk = (reply, method) => {
  if (reply.type !== 'success') throw new Error(`${method} failed: ${JSON.stringify(reply)}`);
  return reply.result;
};

async function waitForExit(child, timeoutMs = 10_000) {
  if (child.exitCode !== null) return true;
  return new Promise((resolve) => {
    const timer = setTimeout(() => resolve(false), timeoutMs);
    child.once('exit', () => { clearTimeout(timer); resolve(true); });
  });
}
async function startBoth() {
  const server = spawn(veyraBin, ['both', '--cdp-port', '0', '--bidi-port', '0'], {
    stdio: ['ignore', 'pipe', 'pipe'],
  });
  let serverErr = '';
  server.stderr.on('data', (d) => { serverErr += d.toString(); });
  const urls = await new Promise((resolve, reject) => {
    const found = {};
    const timer = setTimeout(
      () => reject(new Error(`server did not print both ws URLs in 10s: ${serverErr}`)),
      10_000,
    );
    server.stdout.on('data', (chunk) => {
      for (const line of chunk.toString().split('\n')) {
        const m = line.match(/webSocketDebuggerUrl: (ws:\/\/127\.0\.0\.1:\d+\/\S*)/);
        if (!m) continue;
        const url = m[1];
        if (url.includes('/devtools/browser/')) found.cdp = url;
        else if (/\/session\//.test(url)) found.bidi = url;
        if (found.cdp && found.bidi) { clearTimeout(timer); resolve(found); }
      }
    });
    server.on('exit', (c) => {
      clearTimeout(timer);
      reject(new Error(`server exited early with code ${c}: ${serverErr}`));
    });
  });
  const cdpPort = Number(new URL(urls.cdp).port);
  const bidiPort = Number(new URL(urls.bidi).port);
  return { server, cdpWs: urls.cdp, bidiWs: urls.bidi, cdpPort, bidiPort };
}
async function jsonGet(port, path) {
  const res = await fetch(`http://127.0.0.1:${port}${path}`);
  return res.json();
}

let code = 0;
const summary = {};
const { server, cdpWs, bidiWs, cdpPort } = await startBoth();
try {
  const cdpBrowser = await chromium.connectOverCDP(`http://127.0.0.1:${cdpPort}`, { timeout: 10_000 });
  const cdpContext = cdpBrowser.contexts()[0] ?? (await cdpBrowser.newContext());
  const bidiBrowser = await puppeteer.connect({ browserWSEndpoint: bidiWs, protocol: 'webDriverBiDi' });

  // ALL navigations happen UP FRONT, back to back, before any
  // watchdog: a navigation AFTER a >5 s idle gap to the same host
  // fails deterministically with a stale keep-alive SendRequest
  // error (Finding 2 — see the audit doc), and the 20 s watchdogs
  // below create exactly that gap. Two BiDi tabs: tab 1 (case C1)
  // navigated while Playwright is already connected; tab 2 (case
  // C2) navigated to a DIFFERENT path of the same fixture, so its
  // URL disambiguates it later.
  // NOTE on ordering: Playwright is ALREADY connected (above) when
  // the tab-1 BiDi navigation happens — that matters for case C1.
  const bidiPage = await bidiBrowser.newPage();
  bidiPage.setDefaultTimeout(30_000);
  await bidiPage.goto(fixtureUrl, { timeout: 30_000 });
  await bidiPage.evaluate(() => { document.title = 'bidi-navigated'; });
  const bidiPage2 = await bidiBrowser.newPage();
  await bidiPage2.goto(`${fixtureUrl}two`, { timeout: 30_000 });
  await bidiPage2.evaluate(() => { document.title = 'bidi-navigated-late'; });
  // Capture the BiDi tab's context id (for disambiguation in D/E:
  // two tabs share the fixture URL).
  const rawBidiSetup = rawClient(bidiWs, 'BiDi-setup');
  await rawBidiSetup.open;
  bidiOk(await rawBidiSetup.call('session.new', { capabilities: {} }), 'session.new');
  const treeSetup = bidiOk(await rawBidiSetup.call('browsingContext.getTree', {}), 'getTree');
  const bidiCtxId = (treeSetup.contexts ?? []).find((c) => c.url === fixtureUrl)?.context;
  rawBidiSetup.ws.close();

  // Case A: Playwright navigates its own tab.
  const pageA = await cdpContext.newPage();
  await pageA.goto(fixtureUrl, { timeout: 30_000 });
  const tA = Date.now();
  const resA = await withWatchdog(pageA.evaluate(() => 1 + 1));
  const msA = Date.now() - tA;
  summary.caseA_playwrightOwnTab = resA.hung ? 'HANG' : (resA.error ? `ERROR: ${resA.error}` : `ok in ${msA}ms value=${resA.value}`);
  check('(A) Playwright evaluate on its OWN navigated tab resolves',
    !resA.hung && resA.value === 2, summary.caseA_playwrightOwnTab);

  // Case B: the pre-existing blank tab (startup tab, never navigated).
  const blankPage = cdpContext.pages().find((p) => p.url() === 'about:blank');
  check('(B) pre-existing blank tab is visible to Playwright', !!blankPage,
    `pages: ${JSON.stringify(cdpContext.pages().map((p) => p.url()))}`);
  if (blankPage) {
    const tB = Date.now();
    const resB = await withWatchdog(blankPage.evaluate(() => 1 + 1));
    const msB = Date.now() - tB;
    summary.caseB_preExistingBlank = resB.hung ? `HANG (watchdog ${msB}ms)` : (resB.error ? `ERROR: ${resB.error}` : `ok in ${msB}ms value=${resB.value}`);
    // RE-RUN (2026-11-29): M130 closed the hang — evaluate now resolves.
    // The run-2 expectation (hang reproduces) is inverted here; a hang
    // is now a failure, not the expected finding.
    check('(B) Playwright evaluate on pre-existing blank tab resolves (M130 closed the M122 hang)',
      !resB.hung && resB.value === 2, summary.caseB_preExistingBlank);
  }

  // Case C1: Playwright evaluate on the BiDi-navigated tab (navigated
  // up front, so no navigation follows the 20 s watchdog gap).
  // Playwright was ALREADY connected when this navigation happened —
  // it saw the frame events. Expectation: resolves (this REFINES the
  // M122 finding: the hang is about MISSED frame events, not about
  // which protocol navigated).
  const cdpPageC = cdpContext.pages().find((p) => p.url() === fixtureUrl && p !== pageA);
  check('(C1) BiDi-navigated tab is visible to Playwright', !!cdpPageC,
    `pages: ${JSON.stringify(cdpContext.pages().map((p) => p.url()))}`);
  if (cdpPageC) {
    const tC = Date.now();
    const resC = await withWatchdog(cdpPageC.evaluate(() => 1 + 1));
    const msC = Date.now() - tC;
    summary.caseC1_bidiNavigated_connectedBefore = resC.hung ? `HANG (watchdog ${msC}ms)` : (resC.error ? `ERROR: ${resC.error}` : `ok in ${msC}ms value=${resC.value}`);
    check('(C1) Playwright evaluate on BiDi-navigated tab (connected BEFORE nav) resolves',
      !resC.hung && resC.value === 2, summary.caseC1_bidiNavigated_connectedBefore);
  }

  // Case C2: the M122 Probe 2 shape — a tab navigated via BiDi BEFORE
  // Playwright connects. A SECOND connectOverCDP attaches after the
  // navigation (no navigation happens here — tab 2 was navigated up
  // front). RE-RUN (2026-11-29): M130 closed the hang, so its evaluate
  // must now RESOLVE (run-2 expectation inverted; a hang is a failure).
  // Tab 2 has its own URL (fixtureUrl + 'two'), so it is unambiguous.
  const cdpBrowser2 = await chromium.connectOverCDP(`http://127.0.0.1:${cdpPort}`, { timeout: 10_000 });
  const cdpContext2 = cdpBrowser2.contexts()[0];
  const latePage = cdpContext2.pages().find((p) => p.url() === `${fixtureUrl}two`);
  check('(C2) late BiDi-navigated tab is visible to a LATER Playwright connection', !!latePage,
    `pages: ${JSON.stringify(cdpContext2.pages().map((p) => p.url()))}`);
  if (latePage) {
    const tC2 = Date.now();
    const resC2 = await withWatchdog(latePage.evaluate(() => 1 + 1));
    const msC2 = Date.now() - tC2;
    summary.caseC2_bidiNavigated_connectedAfter = resC2.hung ? `HANG (watchdog ${msC2}ms)` : (resC2.error ? `ERROR: ${resC2.error}` : `ok in ${msC2}ms value=${resC2.value}`);
    check('(C2) Playwright evaluate on BiDi-navigated tab (connected AFTER nav) resolves (M130 closed the M122 Probe 2 hang)',
      !resC2.hung && resC2.value === 2, summary.caseC2_bidiNavigated_connectedAfter);
  }

  // Case D: raw CDP Runtime.evaluate on the SAME B/C tabs (protocol works).
  // Disambiguation by tab id: /json/list entry id === BiDi context id
  // (M122 gate pattern); titles/URLs alone collide across tabs.
  const list = await jsonGet(cdpPort, '/json/list');
  const entries = (Array.isArray(list) ? list : []).filter((e) => e.type === 'page');
  for (const [label, targetId] of [['B-blank', null], ['C-bidi-nav', bidiCtxId]]) {
    const target = label === 'B-blank'
      ? entries.find((e) => e.url === 'about:blank')
      : (targetId ? entries.find((e) => e.id === targetId) : undefined);
    if (!target?.webSocketDebuggerUrl) {
      summary[`caseD_rawCdp_${label}`] = 'NO-TARGET';
      check(`(D) raw CDP Runtime.evaluate on ${label} tab`, false, 'no ws URL in /json/list');
      continue;
    }
    const raw = rawClient(target.webSocketDebuggerUrl, `CDP-${label}`);
    await raw.open;
    const reply = await raw.call('Runtime.evaluate', { expression: '1 + 1', returnByValue: true });
    const value = reply.result?.result?.value;
    raw.ws.close();
    summary[`caseD_rawCdp_${label}`] = value === 2 ? 'ok value=2' : `unexpected: ${JSON.stringify(reply).slice(0, 160)}`;
    check(`(D) raw CDP Runtime.evaluate on ${label} tab works`, value === 2, summary[`caseD_rawCdp_${label}`]);
  }

  // Case E: raw BiDi script.evaluate on the Playwright-navigated tab (case A).
  // Exclude the BiDi tabs by context id (two tabs share the fixture URL).
  const rawBidi = rawClient(bidiWs, 'BiDi');
  await rawBidi.open;
  bidiOk(await rawBidi.call('session.new', { capabilities: {} }), 'session.new');
  const tree = bidiOk(await rawBidi.call('browsingContext.getTree', {}), 'getTree');
  const ctxA = (tree.contexts ?? []).find((c) => c.url === fixtureUrl && c.context !== bidiCtxId);
  let titleViaBidi = null;
  if (ctxA) {
    const r = bidiOk(await rawBidi.call('script.evaluate', {
      expression: 'document.title', target: { context: ctxA.context }, awaitPromise: true,
    }), 'script.evaluate');
    titleViaBidi = r.result?.type === 'string' ? r.result.value : undefined;
  }
  rawBidi.ws.close();
  summary.caseE_rawBidi_onCdpTab = titleViaBidi === 'Origin Fixture' ? 'ok title read' : `unexpected: ${JSON.stringify(titleViaBidi)}`;
  check('(E) raw BiDi script.evaluate reads the Playwright-navigated tab title',
    titleViaBidi === 'Origin Fixture', summary.caseE_rawBidi_onCdpTab);

  // Cleanup: close the BiDi side; kill the server directly (a hung
  // Playwright promise must never block exit).
  try { await Promise.race([bidiBrowser.close(), sleep(3000)]); } catch { /* socket dies with server */ }
} catch (error) {
  console.error(`[autocompat-evaluate-origins] ERROR ${error?.message ?? error}`);
  code = 1;
} finally {
  if (server.exitCode === null) server.kill('SIGTERM');
  await waitForExit(server, 5000);
  fixture.close();
}

const failed = results.filter((r) => !r.ok);
console.log(JSON.stringify({ ok: failed.length === 0 && code === 0, summary, passed: results.filter((r) => r.ok).length, failed: failed.map((r) => r.name) }));
if (failed.length > 0) code = 1;
process.exit(code);
