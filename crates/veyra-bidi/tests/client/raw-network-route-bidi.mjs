// Gate 2 (M63): raw BiDi — interception follows new tabs.
//
// Subscribes `network`, adds a global intercept (NO
// `contexts`), and proves the auto-arm on the raw wire:
// a tab created AFTER the add has its requests paused
// (blocked `beforeRequestSent` with `isBlocked: true` +
// `intercepts`, answered with `continueRequest`). Steps:
// (A) create A → `addIntercept` no-`contexts` → create B →
// navigate B (4 blocked, field-for-field); (B) create C in
// a NEW user context → navigate C (blocked too — global
// means all user contexts); (C) a SECOND session (no
// intercepts) creates D → navigate D (NOT blocked — arming
// is per-session); (D) `removeIntercept` → create E →
// navigate E (not blocked); (E) explicit-`contexts: [A]`
// intercept → create F → navigate F (not blocked — the
// permanent regression for §2.2); (F) error cases:
// unknown-context add → `no such browsing context` (M60),
// non-numeric context id → `invalid argument` (§1: a
// non-top-level-traversable id, e.g. a user-context id,
// is not a tab id).
//
// Blocked events are answered by a `decideRequest` callback
// invoked from `onmessage` (the M61 raw-gate shape — the
// navigate reply waits for the decision, so answering after
// the await would deadlock).
//
// The server is spawned here (debug `veyra bidi --port 0`;
// the port is parsed from its stdout) and killed in `finally`.
//
// Usage: node raw-network-route-bidi.mjs
// Exit 0 = all assertions passed; exit 1 = failure (message on stderr).

import { spawn } from 'node:child_process';
import http from 'node:http';

const BIN = '/home/hatch/workspace/veyra/target/debug/veyra';
const PNG_A_B64 =
  'iVBORw0KGgoAAAANSUhEUgAAAAEAAAABCAYAAAAfFcSJAAAADUlEQVR42mP8z8BQDwAEhQGAhKmMIQAAAABJRU5ErkJggg==';
const pngA = Buffer.from(PNG_A_B64, 'base64');

const pageHtml =
  '<!doctype html><title>Net</title><link rel="stylesheet" href="/style.css">' +
  '<img src="/img.png"><script src="/app.js"></script><body><p>hi</p></body>';
const cssBody = '#t{color:red}';
const jsBody = 'window.__app = 1;';

let failures = 0;
function ok(cond, name, extra = '') {
  if (cond) console.log(`[raw-network-route-bidi] ${name} OK`);
  else {
    failures++;
    console.error(`FAIL ${name}: ${extra}`);
  }
}
function eq(actual, expected, name, extra = '') {
  ok(actual === expected, name, `expected ${JSON.stringify(expected)}, got ${JSON.stringify(actual)}${extra ? ` (${extra})` : ''}`);
}
function fail(message) {
  console.error(`Error: ${message}`);
  process.exit(1);
}

async function main() {
  const hits = { '/page': 0, '/style.css': 0, '/app.js': 0, '/img.png': 0 };
  const fixture = http.createServer((req, res) => {
    const p = new URL(req.url, 'http://127.0.0.1').pathname;
    if (p in hits) hits[p]++;
    if (p === '/page') {
      res.writeHead(200, { 'content-type': 'text/html' });
      res.end(pageHtml);
      return;
    }
    if (p === '/style.css') {
      res.writeHead(200, { 'content-type': 'text/css', 'cache-control': 'max-age=60' });
      res.end(cssBody);
      return;
    }
    if (p === '/app.js') {
      res.writeHead(200, { 'content-type': 'text/javascript', 'cache-control': 'max-age=60' });
      res.end(jsBody);
      return;
    }
    if (p === '/img.png') {
      res.writeHead(200, { 'content-type': 'image/png', 'cache-control': 'max-age=60' });
      res.end(pngA);
      return;
    }
    res.writeHead(404);
    res.end();
  });
  await new Promise((r) => fixture.listen(0, '127.0.0.1', r));
  const origin = `http://127.0.0.1:${fixture.address().port}`;

  const server = spawn(BIN, ['bidi', '--port', '0'], { stdio: ['ignore', 'pipe', 'pipe'] });
  let serverErr = '';
  server.stderr.on('data', (c) => {
    serverErr += c.toString();
  });
  const wsUrl = await new Promise((resolve, reject) => {
    const t = setTimeout(() => reject(new Error('no ws url in 10s')), 10000);
    server.stdout.on('data', (chunk) => {
      const m = chunk.toString().match(/webSocketDebuggerUrl: (ws:\/\/127\.0\.0\.1:\d+\/\S*)/);
      if (m) {
        clearTimeout(t);
        resolve(m[1]);
      }
    });
    server.on('exit', (code) => {
      clearTimeout(t);
      reject(new Error(`server exited ${code}: ${serverErr}`));
    });
  });

  // One connection = one session. `decideRequest` answers
  // blocked `beforeRequestSent` events as they arrive (null
  // = nothing is blocked; the navigate would hang if a
  // blocked event went unanswered).
  const connect = async () => {
    const ws = new WebSocket(wsUrl);
    let nextId = 1;
    const pending = new Map();
    const events = [];
    let decideRequest = null;
    let answered = 0;
    const decideErrors = [];
    ws.onmessage = (msg) => {
      let v;
      try {
        v = JSON.parse(msg.data);
      } catch {
        return;
      }
      if (v.type === 'event') {
        events.push(v);
        if (v.method === 'network.beforeRequestSent' && v.params.isBlocked === true && decideRequest) {
          decideRequest(v.params).catch((e) => decideErrors.push(String(e.stack || e)));
        }
        return;
      }
      const e = pending.get(v.id);
      if (e) {
        pending.delete(v.id);
        e(v);
      }
    };
    await new Promise((resolve, reject) => {
      ws.onopen = resolve;
      ws.onerror = () => reject(new Error('ws connect failed'));
      setTimeout(() => reject(new Error('ws open timeout')), 10000);
    });
    const send = (method, params = {}) =>
      new Promise((resolve) => {
        const id = nextId++;
        pending.set(id, resolve);
        ws.send(JSON.stringify({ id, method, params }));
      });
    const sleep = (ms) => new Promise((r) => setTimeout(r, ms));
    const api = {
      ws, send, sleep, events,
      get decideErrors() { return decideErrors; },
      get answered() { return answered; },
      setDecide(fn) {
        decideRequest = fn
          ? async (p) => {
              const r = await send('network.continueRequest', { request: p.request.request });
              if (r.type !== 'success') throw new Error(`continueRequest failed: ${JSON.stringify(r)}`);
              answered++;
              if (fn) fn(p);
            }
          : null;
      },
    };
    return api;
  };

  try {
    const s1 = await connect();
    const sn1 = await s1.send('session.new', { capabilities: {} });
    eq(sn1.type, 'success', 's1-session-new');
    const sub1 = await s1.send('session.subscribe', { events: ['network'] });
    eq(sub1.type, 'success', 's1-subscribe-network');
    const createdA = await s1.send('browsingContext.create', { type: 'tab' });
    eq(createdA.type, 'success', 's1-create-A');
    const ctxA = createdA.result.context;

    const blockedBrs = (from, ctx) =>
      s1.events
        .slice(from)
        .filter((e) => e.method === 'network.beforeRequestSent' && e.params.context === ctx && e.params.redirectCount === 0);
    const allBrs = (from, ctx) =>
      s1.events
        .slice(from)
        .filter((e) => e.method === 'network.beforeRequestSent' && e.params.context === ctx && e.params.redirectCount === 0);
    const completed = (from, ctx) =>
      s1.events
        .slice(from)
        .filter((e) => e.method === 'network.responseCompleted' && e.params.context === ctx);
    const nav = async (api, ctx, url, name) => {
      const from = api.events.length;
      const r = await api.send('browsingContext.navigate', { context: ctx, url });
      eq(r.type, 'success', name);
      await api.sleep(800);
      return from;
    };
    const expectHits = (expected, name) => {
      eq(JSON.stringify(hits), JSON.stringify(expected), name);
    };
    const assertBlockedFour = (from, ctx, interceptId, name) => {
      const brs = blockedBrs(from, ctx);
      eq(brs.length, 4, `${name}-four-blocked-brs`, `got ${brs.length}`);
      for (const e of brs) {
        eq(e.params.isBlocked, true, `${name}-is-blocked`, e.params.request.url);
        eq(JSON.stringify(e.params.intercepts), JSON.stringify([interceptId]), `${name}-intercepts`, e.params.request.url);
        eq(e.params.context, ctx, `${name}-context`, e.params.request.url);
        eq(e.params.redirectCount, 0, `${name}-redirect-count`, e.params.request.url);
        eq(e.params.request.method, 'GET', `${name}-method-get`, e.params.request.url);
        ok(Number.isInteger(e.params.timestamp) && e.params.timestamp > 0, `${name}-timestamp-int`, e.params.request.url);
      }
      eq(allBrs(from, ctx).length, 4, `${name}-exactly-four-brs-total`, `got ${allBrs(from, ctx).length}`);
      eq(completed(from, ctx).length, 4, `${name}-four-response-completed`, `got ${completed(from, ctx).length}`);
    };
    const assertNotBlocked = (api, from, ctx, name) => {
      const brs = api.events
        .slice(from)
        .filter((e) => e.method === 'network.beforeRequestSent' && e.params.context === ctx && e.params.redirectCount === 0);
      eq(brs.length, 4, `${name}-four-brs`, `got ${brs.length}`);
      eq(
        brs.filter((e) => e.params.isBlocked === true).length,
        0,
        `${name}-zero-blocked`
      );
      ok(brs.every((e) => e.params.isBlocked !== true), `${name}-none-blocked`);
      eq(
        api.events.slice(from).filter((e) => e.method === 'network.responseCompleted' && e.params.context === ctx).length,
        4,
        `${name}-four-response-completed`
      );
    };

    // --- Phase A: global intercept, then a NEW tab B.
    const add1 = await s1.send('network.addIntercept', { phases: ['beforeRequestSent'] });
    eq(add1.type, 'success', 'A-add-intercept-global');
    const intercept1 = add1.result.intercept;
    ok(typeof intercept1 === 'string' && intercept1.length > 0, 'A-intercept-id-string');
    s1.setDecide(null);
    let answeredA = 0;
    s1.setDecide(() => { answeredA++; });
    const createdB = await s1.send('browsingContext.create', { type: 'tab' });
    eq(createdB.type, 'success', 'A-create-B');
    const ctxB = createdB.result.context;
    const fromB = await nav(s1, ctxB, `${origin}/page`, 'A-navigate-B');
    assertBlockedFour(fromB, ctxB, intercept1, 'A-B');
    eq(answeredA, 4, 'A-B-four-answered');
    eq(JSON.stringify(s1.decideErrors), '[]', 'A-B-no-decide-errors');
    // First navigation in the default context: cold cache,
    // preload skipped (hook installed) — all four fetched.
    expectHits({ '/page': 1, '/style.css': 1, '/app.js': 1, '/img.png': 1 }, 'A-B-hits');

    // --- Phase B: a tab in a NEW user context is blocked too.
    const mkCtx = await s1.send('browser.createUserContext', {});
    eq(mkCtx.type, 'success', 'B-create-user-context');
    const userCtx = mkCtx.result.userContext;
    ok(typeof userCtx === 'string' && userCtx !== 'default', 'B-user-context-id', userCtx);
    const createdC = await s1.send('browsingContext.create', { type: 'tab', userContext: userCtx });
    eq(createdC.type, 'success', 'B-create-C');
    const ctxC = createdC.result.context;
    answeredA = 0;
    const fromC = await nav(s1, ctxC, `${origin}/page`, 'B-navigate-C');
    assertBlockedFour(fromC, ctxC, intercept1, 'B-C');
    eq(answeredA, 4, 'B-C-four-answered');
    eq(JSON.stringify(s1.decideErrors), '[]', 'B-C-no-decide-errors');
    // The new user context has its own cold cache partition.
    expectHits({ '/page': 2, '/style.css': 2, '/app.js': 2, '/img.png': 2 }, 'B-C-hits');

    // --- Phase C: a SECOND session (no intercepts) — its new
    // tab D is NOT blocked (arming is per-session).
    const s2 = await connect();
    const sn2 = await s2.send('session.new', { capabilities: {} });
    eq(sn2.type, 'success', 'C-s2-session-new');
    const sub2 = await s2.send('session.subscribe', { events: ['network'] });
    eq(sub2.type, 'success', 'C-s2-subscribe-network');
    const createdD = await s2.send('browsingContext.create', { type: 'tab' });
    eq(createdD.type, 'success', 'C-create-D');
    const ctxD = createdD.result.context;
    const fromD = await nav(s2, ctxD, `${origin}/page`, 'C-navigate-D');
    assertNotBlocked(s2, fromD, ctxD, 'C-D');
    // D lives in the default user context: doc re-fetched,
    // subresources from the shared cache (warmed by B).
    expectHits({ '/page': 3, '/style.css': 2, '/app.js': 2, '/img.png': 2 }, 'C-D-hits');
    s2.ws.close();

    // --- Phase D: removeIntercept → new tab E is NOT blocked.
    const rm1 = await s1.send('network.removeIntercept', { intercept: intercept1 });
    eq(rm1.type, 'success', 'D-remove-intercept');
    eq(JSON.stringify(rm1.result), '{}', 'D-remove-result-empty');
    s1.setDecide(null);
    const createdE = await s1.send('browsingContext.create', { type: 'tab' });
    eq(createdE.type, 'success', 'D-create-E');
    const ctxE = createdE.result.context;
    const fromE = await nav(s1, ctxE, `${origin}/page`, 'D-navigate-E');
    assertNotBlocked(s1, fromE, ctxE, 'D-E');
    expectHits({ '/page': 4, '/style.css': 2, '/app.js': 2, '/img.png': 2 }, 'D-E-hits');

    // --- Phase E: explicit-contexts intercept → new tab F is
    // NOT blocked (the permanent regression for §2.2).
    const add2 = await s1.send('network.addIntercept', {
      phases: ['beforeRequestSent'],
      contexts: [ctxA],
    });
    eq(add2.type, 'success', 'E-add-intercept-scoped-A');
    const intercept2 = add2.result.intercept;
    const createdF = await s1.send('browsingContext.create', { type: 'tab' });
    eq(createdF.type, 'success', 'E-create-F');
    const ctxF = createdF.result.context;
    const fromF = await nav(s1, ctxF, `${origin}/page`, 'E-navigate-F');
    assertNotBlocked(s1, fromF, ctxF, 'E-F');
    expectHits({ '/page': 5, '/style.css': 2, '/app.js': 2, '/img.png': 2 }, 'E-F-hits');

    // --- Phase F: error cases (no navigation).
    const badCtx = await s1.send('network.addIntercept', {
      phases: ['beforeRequestSent'],
      contexts: ['99999'],
    });
    eq(badCtx.type, 'error', 'F-unknown-context-is-error');
    eq(badCtx.error, 'no such browsing context', 'F-unknown-context-code');
    const nonNumeric = await s1.send('network.addIntercept', {
      phases: ['beforeRequestSent'],
      contexts: ['ctx-1'],
    });
    eq(nonNumeric.type, 'error', 'F-non-numeric-context-is-error');
    eq(nonNumeric.error, 'invalid argument', 'F-non-numeric-context-code');
    const rmUnknown = await s1.send('network.removeIntercept', { intercept: 'intercept-999' });
    eq(rmUnknown.type, 'error', 'F-remove-unknown-is-error');
    eq(rmUnknown.error, 'no such intercept', 'F-remove-unknown-code');

    s1.ws.close();
    server.kill();
  } catch (err) {
    server.kill();
    fail(err.stack || String(err));
  } finally {
    fixture.close();
  }

  if (failures > 0) {
    console.error(`[raw-network-route-bidi] ${failures} FAILURE(S)`);
    process.exit(1);
  }
  console.log('[raw-network-route-bidi] ALL STEPS OK');
}

main().catch((err) => fail(err.stack || String(err)));
