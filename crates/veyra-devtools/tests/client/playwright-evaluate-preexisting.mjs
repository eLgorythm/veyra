// M130 gate — evaluate on a pre-existing tab, permanent regression (CDP).
// Finding A1 (Testing #2): `page.evaluate` Playwright HANGs on a tab
// whose navigation/frame Playwright never saw — a blank pre-existing
// tab, or a BiDi-navigated tab connected to AFTER the navigation.
// Root cause: Playwright's `evaluate` waits on a promise for the
// main-world execution context, which only resolves when
// `Runtime.executionContextCreated` arrives — but Veyra sent that
// event exactly once, at attach time, before Playwright had a
// listener (registered only in the `.then()` of `Page.getFrameTree`)
// and before the frame existed in its frameManager, so the event
// died twice. `Runtime.enable` only set a flag and never replayed
// existing contexts, violating the CDP contract verbatim (V8
// `js_protocol.pdl`, Runtime `command enable`): "When the reporting
// gets enabled the event will be sent immediately for each existing
// execution context." The fix (`crates/veyra-devtools/src/server.rs`)
// replays `executionContextCreated` — created-only, main world
// first then each isolated world — on the `false -> true`
// transition of `Runtime.enable` only. A second `enable` while
// already enabled re-emits nothing; `disable` clears the flag so a
// later re-enable replays again.
//
// Negative control: on the unmodified tree checks 1–2 FAIL by
// timeout (10 s watchdog; the audit matrix measured 20,004 ms),
// check 4 FAILs (0 created events on first enable — no replay),
// check 5 FAILs by timeout. Check 3 may PASS there (goto heals)
// — that is not a regression signal, it is the mechanism.
//
// Fixture: loopback `http` server only (no live network).
// Exit 0 = all 5 checks pass; exit 1 = failure (summary JSON on stdout).
// Usage: node playwright-evaluate-preexisting.mjs

import { spawn } from 'node:child_process';
import http from 'node:http';
import { createRequire } from 'node:module';
import { chromium } from 'playwright-core';

const require = createRequire(
  new URL(
    '../../../../crates/veyra-bidi/tests/client/node_modules/ws/package.json',
    import.meta.url,
  ),
);
const WebSocket = require('ws');

const veyraBin = new URL(
  '../../../../target/debug/veyra',
  import.meta.url,
).pathname;

const WATCHDOG_MS = 10_000;

const pageHtml =
  '<!doctype html><html><head><title>Preexisting Page</title></head><body>' +
  '<div id="marker">preexisting-fixture</div>' +
  '</body></html>';

const fixture = http.createServer((req, res) => {
  res.writeHead(200, { 'content-type': 'text/html' });
  res.end(pageHtml);
});
await new Promise((r) => fixture.listen(0, '127.0.0.1', r));
const fixtureUrl = `http://127.0.0.1:${fixture.address().port}/`;

const results = [];
const check = (name, cond, detail = '') => {
  results.push({ name, ok: !!cond, detail: cond ? '' : String(detail) });
  console.error(
    `[evaluate-preexisting-cdp] ${cond ? 'PASS' : 'FAIL'} ${name}${cond ? '' : ': ' + detail}`,
  );
};

// A hang must be a recorded failure, not a stuck script: every
// evaluate races a 10 s watchdog.
const withWatchdog = (promise, label) =>
  Promise.race([
    promise,
    new Promise((_, reject) =>
      setTimeout(() => reject(new Error(`timeout after ${WATCHDOG_MS}ms: ${label}`)), WATCHDOG_MS),
    ),
  ]);

const server = spawn(veyraBin, ['both', '--cdp-port', '0', '--bidi-port', '0'], {
  stdio: ['ignore', 'pipe', 'pipe'],
});
let serverOut = '';
let serverErr = '';
server.stdout.on('data', (d) => { serverOut += d.toString(); });
server.stderr.on('data', (d) => { serverErr += d.toString(); });
const cdpPort = await new Promise((resolve, reject) => {
  const t = setTimeout(() => reject(new Error('no CDP ws URL in 10s: ' + serverErr)), 10_000);
  const poll = () => {
    const m = serverOut.match(/webSocketDebuggerUrl: (ws:\/\/127\.0\.0\.1:\d+\/devtools\/browser\/\S*)/);
    if (m) { clearTimeout(t); resolve(Number(new URL(m[1]).port)); }
  };
  server.stdout.on('data', poll);
  server.on('exit', (c) => { clearTimeout(t); reject(new Error('server exited ' + c + ': ' + serverErr)); });
  poll();
});

let code = 0;
let browser = null;
let browser2 = null;
try {
  browser = await chromium.connectOverCDP(`http://127.0.0.1:${cdpPort}`);
  const ctx = browser.contexts()[0] ?? (await browser.newContext());
  const pages = ctx.pages();
  check('0 pre-existing page present', pages.length >= 1, `pages=${pages.length}`);
  const page = pages[0];
  page.setDefaultTimeout(30_000);
  const startUrl = page.url();
  check('0b pre-existing page is blank', startUrl === 'about:blank', `url=${startUrl}`);

  // 1. Evaluate on the pre-existing blank tab — no navigation first.
  try {
    const v = await withWatchdog(page.evaluate(() => 1), 'evaluate () => 1');
    check('1 evaluate on pre-existing tab resolves', v === 1, `got ${JSON.stringify(v)}`);
  } catch (e) {
    check('1 evaluate on pre-existing tab resolves', false, String(e.message ?? e));
  }

  // 2. A DOM read through the same main context.
  try {
    const t = await withWatchdog(
      page.evaluate(() => document.title),
      'evaluate document.title',
    );
    check('2 document.title read resolves', t === '', `got ${JSON.stringify(t)}`);
  } catch (e) {
    check('2 document.title read resolves', false, String(e.message ?? e));
  }

  // 3. Navigation still works afterwards: goto the fixture, evaluate,
  // back to about:blank, evaluate again — the replay must not
  // double-fire or break the normal navigation path (ContextsRecreated
  // still emits destroyed + created on navigation).
  try {
    await page.goto(fixtureUrl, { timeout: 30_000 });
    const marker = await withWatchdog(
      page.evaluate(() => document.getElementById('marker')?.textContent),
      'evaluate after fixture goto',
    );
    const afterGoto = marker === 'preexisting-fixture';
    await page.goto('about:blank', { timeout: 30_000 });
    const back = await withWatchdog(page.evaluate(() => 1), 'evaluate after back to blank');
    check(
      '3 evaluate still resolves after goto + back to blank',
      afterGoto && back === 1,
      `marker=${JSON.stringify(marker)} back=${JSON.stringify(back)}`,
    );
  } catch (e) {
    check('3 evaluate still resolves after goto + back to blank', false, String(e.message ?? e));
  }

  // 4. Idempotency at the protocol level, on a RAW CDP session to the
  // same page target (its own default session, its own context id —
  // the assertion is event counts + id stability within that session):
  // first enable -> exactly 1 created (main world); second enable ->
  // 0 new; disable + enable -> exactly 1 new with the SAME context
  // id; then Playwright evaluate still resolves (no context churn).
  try {
    const list = await (await fetch(`http://127.0.0.1:${cdpPort}/json/list`)).json();
    const target = list.find((e) => e.type === 'page');
    if (!target) throw new Error('no page target in /json/list');
    const ws = new WebSocket(target.webSocketDebuggerUrl);
    await new Promise((resolve, reject) => {
      ws.on('open', resolve);
      ws.on('error', reject);
    });
    // NOTE (M130 finding): a page WS connection ALREADY receives
    // one `executionContextCreated` at connect time
    // (`run_connection`, server.rs) — before any `Runtime.enable`.
    // (Playwright never sees it: it connects to the browser
    // endpoint and attaches via `Target.attachToTarget`, whose
    // one event arrives too early and dies — that is the hang.)
    // So the baseline must be snapshotted AFTER a settle, or the
    // connect-time event is miscounted as part of the replay.
    const sleep = (ms) => new Promise((r) => setTimeout(r, ms));
    await sleep(500);
    let nextId = 0;
    const pending = new Map();
    const createdEvents = [];
    ws.on('message', (data) => {
      let value;
      try { value = JSON.parse(data.toString()); } catch { return; }
      if (value.id !== undefined && pending.has(value.id)) {
        pending.get(value.id)(value);
        pending.delete(value.id);
        return;
      }
      if (value.method === 'Runtime.executionContextCreated') createdEvents.push(value);
    });
    const send = (method, params) =>
      new Promise((resolve) => {
        const mid = ++nextId;
        pending.set(mid, resolve);
        const msg = { id: mid, method };
        if (params !== undefined) msg.params = params;
        ws.send(JSON.stringify(msg));
      });
    const newCreatedSince = (n) => createdEvents.slice(n);

    const before1 = createdEvents.length;
    await send('Runtime.enable');
    await sleep(1000);
    const first = newCreatedSince(before1);
    const firstId =
      first.length === 1 ? first[0]?.params?.context?.id : null;
    const firstMain =
      first.length === 1 &&
      first[0]?.params?.context?.auxData?.isDefault === true &&
      first[0]?.params?.context?.name === '';

    const before2 = createdEvents.length;
    await send('Runtime.enable');
    await sleep(1000);
    const second = newCreatedSince(before2);

    await send('Runtime.disable');
    const before3 = createdEvents.length;
    await send('Runtime.enable');
    await sleep(1000);
    const third = newCreatedSince(before3);
    const thirdId =
      third.length === 1 ? third[0]?.params?.context?.id : null;
    ws.close();

    const idStable = firstId !== null && thirdId === firstId;
    check(
      '4 enable replays once, second enable nothing, re-enable same id',
      firstMain && second.length === 0 && third.length === 1 && idStable,
      `first=${first.length} (main=${firstMain}, id=${firstId}) second=${second.length} third=${third.length} (id=${thirdId})`,
    );

    const still = await withWatchdog(page.evaluate(() => 1), 'evaluate after double enable');
    check('4b evaluate still resolves after double enable', still === 1, `got ${JSON.stringify(still)}`);
  } catch (e) {
    check('4 enable replays once, second enable nothing, re-enable same id', false, String(e.message ?? e));
    check('4b evaluate still resolves after double enable', false, 'skipped: ' + String(e.message ?? e));
  }

  // 5. A SECOND Playwright connection to the same server (fresh
  // attach, its own sessions) also evaluates on the pre-existing tab.
  try {
    browser2 = await chromium.connectOverCDP(`http://127.0.0.1:${cdpPort}`);
    const ctx2 = browser2.contexts()[0] ?? (await browser2.newContext());
    const pages2 = ctx2.pages();
    const page2 = pages2[0];
    if (!page2) throw new Error(`second connection has no pages (contexts=${browser2.contexts().length})`);
    page2.setDefaultTimeout(30_000);
    const v2 = await withWatchdog(page2.evaluate(() => 1), 'second connection evaluate');
    check('5 second connection evaluates on pre-existing tab', v2 === 1, `got ${JSON.stringify(v2)}`);
  } catch (e) {
    check('5 second connection evaluates on pre-existing tab', false, String(e.message ?? e));
  }
} catch (e) {
  console.error(`[evaluate-preexisting-cdp] FATAL ${e.stack ?? e}`);
  code = 1;
} finally {
  if (browser2) await browser2.close().catch(() => {});
  if (browser) await browser.close().catch(() => {});
  server.kill('SIGTERM');
  fixture.close();
}

const passed = results.filter((r) => r.ok).length;
console.log(JSON.stringify({ passed, total: results.length, results }));
if (passed !== results.length) code = 1;
process.exit(code);
