// M147 gate — `Emulation.setTimezoneOverride` (CDP-only).
//
// Steps (HYBRID, M150 option (a) — parent's call): 12 checks run
// over Playwright CDP sessions (`context.newCDPSession(page)`,
// M148); the 3 error checks (5–7) keep a raw-WebSocket session
// because Playwright's `CDPSession.send` DROPS the numeric
// protocol error code — it rejects with `Protocol error
// (<method>): <message>` only, so `-32602` is unobservable
// through it (verified in `coreBundle.js` and in the 12/15
// attempt). The raw client builds the rejection from the
// JSON-RPC error object itself — `Protocol error (<code>):
// <message>` — so only raw WS can assert the code. No
// assertion is relaxed: the code checks stay exactly as
// written in M147.
// (1) baseline: `getTimezoneOffset()` for a fixed
// January date on the untouched page; (2) override
// America/New_York: January offset 300 (EST), July offset 240
// (EDT — DST-aware), `toString()` contains "GMT-0500";
// (3) a second page in a DIFFERENT browser context with
// Asia/Jakarta: January offset -420, `toString()` contains
// "GMT+0700", while the first page still reports 300
// (isolation); (4) clear (`""`) restores the baseline offset;
// (5) unknown zone errors -32602; (6) path-traversal zone
// errors -32602; (7) missing `timezoneId` errors -32602.
//
// NOTE (plan wording, corrected — see eval §5): the plan says
// "`toString()` contains the zone abbreviation". Boa 0.22.0
// never emits an abbreviation — its `TimeZoneString` returns
// only the numeric offset (`GMT-0500`). This gate asserts the
// GMT offset in `toString()` instead, which is the observable
// Boa actually produces.
//
// The server is spawned here (debug `veyra devtools --port 0`;
// the port is parsed from its stdout) and killed in `finally`.
//
// Usage: node playwright-timezone-cdp.mjs
// Exit 0 = all checks pass; exit 1 = failure.

import { spawn } from 'node:child_process';
import http from 'node:http';
import { createRequire } from 'node:module';
import { chromium } from 'playwright-core';

// `ws` is needed ONLY by the raw-WS error-check path (5–7);
// the other 12 checks use Playwright sessions, no `ws`.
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

const results = [];
const check = (name, cond, detail = '') => {
  results.push({ name, ok: !!cond });
  console.error(`[timezone-cdp] ${cond ? 'PASS' : 'FAIL'} ${name}${cond ? '' : ': ' + detail}`);
};
const eq = (name, got, expected) =>
  check(name, JSON.stringify(got) === JSON.stringify(expected), `expected ${JSON.stringify(expected)}, got ${JSON.stringify(got)}`);

// CDP session to a page via Playwright (M148), shaped like the
// old raw-WS `connectRaw` so the checks below are untouched:
// `send` resolves with the command result or rejects with the
// protocol error; `close` detaches the session.
//
// If the session cannot be created at all (a server without
// M148's `Target.attachToBrowserTarget`), a stub is returned
// instead of throwing: every `send` rejects with the creation
// error, so each session-dependent check records its own FAIL
// with that error as the detail instead of the gate aborting
// with zero checks recorded. The stub never engages on a server
// that has M148; it exists only so a negative control produces
// a per-check failing set.
async function connectSession(ctx, page) {
  try {
    const session = await ctx.newCDPSession(page);
    return {
      send: (method, params = {}) => session.send(method, params),
      close: () => session.detach().catch(() => {}),
    };
  } catch (creationError) {
    return {
      send: () => Promise.reject(creationError),
      close: () => {},
    };
  }
}

// Raw CDP connection to a page target, found by URL in
// /json/list (M146 pattern) — used ONLY by the three error
// checks (5–7). Unlike Playwright's `CDPSession.send`, this
// builds the rejection from the JSON-RPC error object as
// `Protocol error (<code>): <message>`, so the `-32602` code
// assertions below can see the code at all. `send` resolves
// with the command result or rejects with the protocol error.
async function connectRaw(port, pageUrl) {
  let target = null;
  for (let i = 0; i < 50 && !target; i++) {
    const list = await (await fetch(`http://127.0.0.1:${port}/json/list`)).json();
    target = list.find((t) => t.type === 'page' && t.url === pageUrl);
    if (!target) await new Promise((r) => setTimeout(r, 100));
  }
  if (!target) throw new Error(`no page target with url ${pageUrl} in /json/list`);
  const ws = new WebSocket(target.webSocketDebuggerUrl);
  await new Promise((resolve, reject) => {
    ws.on('open', resolve);
    ws.on('error', reject);
  });
  let nextId = 1;
  const pending = new Map();
  ws.on('message', (data) => {
    let msg;
    try { msg = JSON.parse(data.toString()); } catch { return; }
    if (msg.id !== undefined && pending.has(msg.id)) {
      const { resolve, reject } = pending.get(msg.id);
      pending.delete(msg.id);
      if (msg.error) reject(new Error(`Protocol error (${msg.error.code}): ${msg.error.message}`));
      else resolve(msg.result);
    }
  });
  return {
    send: (method, params = {}) => new Promise((resolve, reject) => {
      const id = nextId++;
      pending.set(id, { resolve, reject });
      ws.send(JSON.stringify({ id, method, params }));
    }),
    close: () => ws.close(),
  };
}

// `send` with the rejection turned into a sentinel, so a
// missing method records FAIL per check instead of aborting
// the gate (the old tree answers -32601 here).
const sendSafe = async (raw, method, params) => {
  try { return await raw.send(method, params); }
  catch (e) { return `PROTOCOL-ERROR:${e.message}`; }
};

const JAN = "new Date('2026-01-15T12:00:00Z').getTimezoneOffset()";
const JUL = "new Date('2026-07-15T12:00:00Z').getTimezoneOffset()";
const JAN_STR = "new Date('2026-01-15T12:00:00Z').toString()";

async function main() {
  const fixture = http.createServer((req, res) => {
    const url = new URL(req.url, 'http://127.0.0.1');
    if (url.pathname === '/blank-a' || url.pathname === '/blank-b') {
      res.writeHead(200, { 'content-type': 'text/html; charset=utf-8' });
      res.end('<!doctype html><title>Blank</title><body>BLANK</body>');
    } else {
      res.writeHead(404, { 'content-type': 'text/html' });
      res.end('unknown route');
    }
  });
  await new Promise((resolve) => fixture.listen(0, '127.0.0.1', resolve));
  const origin = `http://127.0.0.1:${fixture.address().port}`;

  const server = spawn(veyraBin, ['devtools', '--port', '0'], { stdio: ['ignore', 'pipe', 'pipe'] });
  let serverErr = '';
  server.stderr.on('data', (d) => { serverErr += d.toString(); });
  let serverOut = '';
  server.stdout.on('data', (d) => { serverOut += d.toString(); });
  const port = await new Promise((resolve, reject) => {
    const t = setTimeout(() => reject(new Error('no port in 10s: ' + serverErr)), 10_000);
    const poll = () => {
      const m = serverOut.match(/listening on 127\.0\.0\.1:(\d+)/);
      if (m) { clearTimeout(t); resolve(Number(m[1])); }
    };
    server.stdout.on('data', poll);
    server.on('exit', (c) => { clearTimeout(t); reject(new Error(`server exited ${c}: ${serverErr}`)); });
    poll();
  });

  let browser;
  try {
    browser = await chromium.connectOverCDP(`http://127.0.0.1:${port}`);
    const ctxA = browser.contexts()[0] ?? (await browser.newContext());
    const pageA = await ctxA.newPage();
    await pageA.goto(`${origin}/blank-a`, { waitUntil: 'load', timeout: 15000 });
    const ctxB = await browser.newContext();
    const pageB = await ctxB.newPage();
    await pageB.goto(`${origin}/blank-b`, { waitUntil: 'load', timeout: 15000 });

    const sessionA = await connectSession(ctxA, pageA);
    const sessionB = await connectSession(ctxB, pageB);
    // Raw session for page A, used ONLY by the error checks
    // (5–7) — see the header: only raw WS can observe -32602.
    const rawA = await connectRaw(port, `${origin}/blank-a`);

    // (1) Baseline on the untouched page.
    const baselineJan = await pageA.evaluate(JAN);
    check('tz-baseline-is-number', typeof baselineJan === 'number', `got ${baselineJan}`);

    // (2) Override America/New_York on page A.
    eq('tz-set-ny-returns-empty', await sendSafe(sessionA, 'Emulation.setTimezoneOverride', { timezoneId: 'America/New_York' }), {});
    eq('tz-ny-jan-offset', await pageA.evaluate(JAN), 300);
    eq('tz-ny-jul-offset-dst', await pageA.evaluate(JUL), 240);
    check('tz-ny-tostring-gmt', (await pageA.evaluate(JAN_STR)).includes('GMT-0500'), await pageA.evaluate(JAN_STR));

    // (3) Asia/Jakarta on page B; page A must be untouched.
    eq('tz-set-jakarta-returns-empty', await sendSafe(sessionB, 'Emulation.setTimezoneOverride', { timezoneId: 'Asia/Jakarta' }), {});
    eq('tz-jakarta-jan-offset', await pageB.evaluate(JAN), -420);
    check('tz-jakarta-tostring-gmt', (await pageB.evaluate(JAN_STR)).includes('GMT+0700'), await pageB.evaluate(JAN_STR));
    eq('tz-isolation-a-still-ny', await pageA.evaluate(JAN), 300);

    // (4) Clear restores the baseline.
    eq('tz-clear-returns-empty', await sendSafe(sessionA, 'Emulation.setTimezoneOverride', { timezoneId: '' }), {});
    eq('tz-clear-restores-baseline', await pageA.evaluate(JAN), baselineJan);
    eq('tz-clear-b-untouched', await pageB.evaluate(JAN), -420);

    // (5-7) Errors — via the RAW session: only it can see
    // the -32602 code (see the header).
    let err = null;
    try { await rawA.send('Emulation.setTimezoneOverride', { timezoneId: 'Mars/Olympus' }); } catch (e) { err = String(e); }
    check('tz-unknown-zone-errors', err !== null && err.includes('-32602'), err ?? 'no error');
    err = null;
    try { await rawA.send('Emulation.setTimezoneOverride', { timezoneId: 'America/New_York/../../etc/passwd' }); } catch (e) { err = String(e); }
    check('tz-traversal-errors', err !== null && err.includes('-32602'), err ?? 'no error');
    err = null;
    try { await rawA.send('Emulation.setTimezoneOverride', {}); } catch (e) { err = String(e); }
    check('tz-missing-param-errors', err !== null && err.includes('-32602'), err ?? 'no error');

    sessionA.close();
    sessionB.close();
    rawA.close();
  } finally {
    if (browser) await browser.close().catch(() => {});
    server.kill();
    fixture.close();
  }

  const failed = results.filter((r) => !r.ok);
  console.log(JSON.stringify({ ok: failed.length === 0, passed: results.length - failed.length, failed: failed.map((f) => f.name), total: results.length }));
  if (failed.length > 0) process.exit(1);
}

main().catch((e) => {
  console.error(e);
  process.exit(1);
});
