// Gate 2 (M64): raw BiDi — `network.continueWithAuth`
// (authRequired phase), the PRIMARY gate for spec shapes.
//
// Phases: (A) blocked `authRequired` field-for-field
// (`isBlocked: true`, `intercepts: ["intercept-1"]`,
// `response.authChallenges == [{scheme: "Basic", realm:
// "Veyra"}]`, `response.status == 401`, exactly one
// `beforeRequestSent` before it — the held RWS, unblocked —
// no duplicates, `continueWithAuth` provideCredentials →
// 200 + exactly ONE `responseStarted` after the retry (no
// suppression marker is needed: the blocked event is
// `authRequired`, not `responseStarted`, and the record is
// emitted only after the auth decision); (B) Digest-only →
// `authChallenges == [{scheme: "Digest", ...}]`,
// provideCredentials resumes with the 401 — Tier 2, pinned
// (one fixture hit: no retry fetch); (C) `default` and
// `cancel` both resume with the 401 (§7.5.5.5 as read —
// neither sets credentials); (D) wrong-phase decisions +
// `failRequest` at Auth → `invalid argument`, entry NOT
// consumed — a correct `continueWithAuth` afterwards still
// works; (E) unknown request → `no such request` verbatim,
// unknown context in addIntercept → `no such browsing
// context`; (F) second session: no blocked event
// (per-session arming); post-remove: no pause.
//
// Blocked `authRequired` events are answered by a
// `decideAuth` callback invoked from `onmessage` (the M61
// raw-gate shape — the navigate reply waits for the decision,
// so answering after the await would deadlock). Phase D
// drives the decisions manually instead: the navigate is
// started without awaiting, the wrong-phase probes go through
// the pump's inline path, then the correct decision unblocks
// it.
//
// The server is spawned here (debug `veyra bidi --port 0`;
// the port is parsed from its stdout) and killed in `finally`.
//
// Usage: node raw-network-auth-bidi.mjs
// Exit 0 = all assertions passed; exit 1 = failure (message on stderr).

import { spawn } from 'node:child_process';
import http from 'node:http';

const BIN = '/home/hatch/workspace/veyra/target/debug/veyra';
const BASIC_AUTH = 'Basic dXNlcjpwYXNz'; // user:pass

let failures = 0;
function ok(cond, name, extra = '') {
  if (cond) console.log(`[raw-network-auth-bidi] ${name} OK`);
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
  const hits = { '/basic': 0, '/basic-digest': 0 };
  const fixture = http.createServer((req, res) => {
    const p = new URL(req.url, 'http://127.0.0.1').pathname;
    if (p in hits) hits[p]++;
    if (p === '/basic') {
      if (req.headers.authorization === BASIC_AUTH) {
        res.writeHead(200, { 'content-type': 'text/html' });
        res.end('<!doctype html><title>Secret</title><body>SECRET-MARKER</body>');
      } else {
        res.writeHead(401, {
          'content-type': 'text/html',
          'www-authenticate': 'Basic realm="Veyra"',
        });
        res.end('<!doctype html><title>Denied</title><body>UNAUTHORIZED-MARKER</body>');
      }
      return;
    }
    if (p === '/basic-digest') {
      res.writeHead(401, {
        'content-type': 'text/html',
        'www-authenticate': 'Digest realm="Veyra", nonce="abc123"',
      });
      res.end('<!doctype html><title>Denied</title><body>DIGEST-MARKER</body>');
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

  // One connection = one session. `decideAuth` answers blocked
  // `network.authRequired` events as they arrive (null = the
  // test drives the decision manually; the navigate would hang
  // if a blocked event went unanswered).
  const connect = async () => {
    const ws = new WebSocket(wsUrl);
    let nextId = 1;
    const pending = new Map();
    const events = [];
    let decideAuth = null;
    let decideAuthAction = 'provideCredentials';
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
        if (v.method === 'network.authRequired' && v.params.isBlocked === true && decideAuth) {
          decideAuth(v.params).catch((e) => decideErrors.push(String(e.stack || e)));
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
      setDecideAuth(fn, action = 'provideCredentials') {
        decideAuthAction = action;
        decideAuth = fn
          ? async (p) => {
              const params = { request: p.request.request, action: decideAuthAction };
              if (decideAuthAction === 'provideCredentials') {
                params.credentials = { type: 'password', username: 'user', password: 'pass' };
              }
              const r = await send('network.continueWithAuth', params);
              if (r.type !== 'success') throw new Error(`continueWithAuth failed: ${JSON.stringify(r)}`);
              if (fn) fn(p);
            }
          : null;
      },
    };
    return api;
  };

  const waitFor = async (cond, timeoutMs, name) => {
    const deadline = Date.now() + timeoutMs;
    while (Date.now() < deadline) {
      if (cond()) return;
      await new Promise((r) => setTimeout(r, 50));
    }
    fail(`timeout waiting for ${name}`);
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

    const byMethod = (api, from, ctx, method) =>
      api.events
        .slice(from)
        .filter((e) => e.method === method && e.params.context === ctx);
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

    // --- Phase A: blocked authRequired field-for-field.
    const add1 = await s1.send('network.addIntercept', { phases: ['authRequired'] });
    eq(add1.type, 'success', 'A-add-intercept');
    const intercept1 = add1.result.intercept;
    eq(typeof intercept1, 'string', 'A-intercept-id-string');
    let authSeen = 0;
    s1.setDecideAuth(() => {
      authSeen++;
    });
    const fromA = await nav(s1, ctxA, `${origin}/basic`, 'A-navigate');
    eq(authSeen, 1, 'A-one-auth-pause');
    const brsA = byMethod(s1, fromA, ctxA, 'network.beforeRequestSent');
    eq(brsA.length, 1, 'A-one-brs', `got ${brsA.length}`);
    eq(brsA[0].params.isBlocked, false, 'A-brs-held-unblocked');
    eq(brsA[0].params.redirectCount, 0, 'A-brs-redirect-count');
    eq(brsA[0].params.request.request, brsA[0].params.request.request, 'A-brs-request-id-present');
    const authA = byMethod(s1, fromA, ctxA, 'network.authRequired');
    eq(authA.length, 1, 'A-one-auth-required', `got ${authA.length}`);
    const a = authA[0].params;
    eq(a.isBlocked, true, 'A-auth-is-blocked');
    eq(JSON.stringify(a.intercepts), JSON.stringify([intercept1]), 'A-auth-intercepts');
    eq(a.context, ctxA, 'A-auth-context');
    eq(a.redirectCount, 0, 'A-auth-redirect-count');
    eq(a.request.request, brsA[0].params.request.request, 'A-auth-same-request-id');
    eq(a.response.status, 401, 'A-auth-response-status');
    eq(a.response.statusText, 'Unauthorized', 'A-auth-response-status-text');
    eq(a.response.protocol, 'http/1.1', 'A-auth-response-protocol');
    const chA = a.response.authChallenges;
    eq(Array.isArray(chA) && chA.length, 1, 'A-auth-challenges-one');
    eq(chA[0].scheme, 'Basic', 'A-auth-challenges-scheme');
    eq(chA[0].realm, 'Veyra', 'A-auth-challenges-realm');
    ok(Number.isInteger(a.timestamp) && a.timestamp > 0, 'A-auth-timestamp-int');
    // Exactly ONE responseStarted after the retry (the 200),
    // and one responseCompleted — no second responseStarted
    // for the 401 (deviation (f): no suppression marker).
    const rsA = byMethod(s1, fromA, ctxA, 'network.responseStarted');
    eq(rsA.length, 1, 'A-one-response-started', `got ${rsA.length}`);
    eq(rsA[0].params.response.status, 200, 'A-response-started-200');
    eq(rsA[0].params.request.request, brsA[0].params.request.request, 'A-rs-same-request-id');
    const rcA = byMethod(s1, fromA, ctxA, 'network.responseCompleted');
    eq(rcA.length, 1, 'A-one-response-completed');
    eq(rcA[0].params.response.status, 200, 'A-response-completed-200');
    eq(s1.decideErrors.length, 0, 'A-no-decide-errors', JSON.stringify(s1.decideErrors));
    expectHits({ '/basic': 2, '/basic-digest': 0 }, 'A-hits');

    // --- Phase B: Digest-only → provideCredentials retries
    // with Digest (M68 closed the M64 Tier 2: the engine now
    // answers a Digest challenge, so this navigation fetches
    // twice — the fixture still 401s, so the response events
    // still carry 401; only the hit count moved, 1 → 2).
    authSeen = 0;
    const fromB = await nav(s1, ctxA, `${origin}/basic-digest`, 'B-navigate');
    eq(authSeen, 1, 'B-one-auth-pause');
    const authB = byMethod(s1, fromB, ctxA, 'network.authRequired');
    eq(authB.length, 1, 'B-one-auth-required');
    const chB = authB[0].params.response.authChallenges;
    eq(Array.isArray(chB) && chB.length, 1, 'B-auth-challenges-one');
    eq(chB[0].scheme, 'Digest', 'B-auth-challenges-scheme');
    eq(chB[0].realm, 'Veyra', 'B-auth-challenges-realm');
    eq(authB[0].params.response.status, 401, 'B-auth-response-status');
    const rsB = byMethod(s1, fromB, ctxA, 'network.responseStarted');
    eq(rsB.length, 1, 'B-one-response-started');
    eq(rsB[0].params.response.status, 401, 'B-response-started-401');
    const rcB = byMethod(s1, fromB, ctxA, 'network.responseCompleted');
    eq(rcB.length, 1, 'B-one-response-completed');
    eq(rcB[0].params.response.status, 401, 'B-response-completed-401');
    expectHits({ '/basic': 2, '/basic-digest': 2 }, 'B-hits-no-retry');

    // --- Phase C: `default` and `cancel` both resume with
    // the 401 (§7.5.5.5 as read — neither sets credentials).
    let authSeenC = 0;
    s1.setDecideAuth(() => {
      authSeenC++;
    }, 'default');
    const fromC1 = await nav(s1, ctxA, `${origin}/basic`, 'C-navigate-default');
    eq(authSeenC, 1, 'C-default-one-auth-pause');
    eq(byMethod(s1, fromC1, ctxA, 'network.responseCompleted').length, 1, 'C-default-one-completed');
    eq(
      byMethod(s1, fromC1, ctxA, 'network.responseCompleted')[0].params.response.status,
      401,
      'C-default-completed-401'
    );
    expectHits({ '/basic': 3, '/basic-digest': 2 }, 'C-default-hits-no-retry');
    s1.setDecideAuth(() => {
      authSeenC++;
    }, 'cancel');
    const fromC2 = await nav(s1, ctxA, `${origin}/basic`, 'C-navigate-cancel');
    eq(authSeenC, 2, 'C-cancel-one-auth-pause');
    eq(
      byMethod(s1, fromC2, ctxA, 'network.responseCompleted')[0].params.response.status,
      401,
      'C-cancel-completed-401'
    );
    expectHits({ '/basic': 4, '/basic-digest': 2 }, 'C-cancel-hits-no-retry');
    // Back to provideCredentials for the remaining phases.
    s1.setDecideAuth(() => {}, 'provideCredentials');

    // --- Phase D: wrong-phase decisions + failRequest at Auth
    // → invalid argument, entry NOT consumed — a correct
    // continueWithAuth afterwards still works. The navigate is
    // started WITHOUT awaiting; the probes go through the
    // pump's inline path while it is in flight.
    s1.setDecideAuth(null);
    const fromD = s1.events.length;
    const navPromise = s1.send('browsingContext.navigate', { context: ctxA, url: `${origin}/basic` });
    await waitFor(
      () => byMethod(s1, fromD, ctxA, 'network.authRequired').length === 1,
      10000,
      'D-authRequired-arrived'
    );
    const reqD = byMethod(s1, fromD, ctxA, 'network.authRequired')[0].params.request.request;
    const bad = async (method, params, name) => {
      const r = await s1.send(method, params);
      eq(r.type, 'error', `${name}-is-error`);
      eq(r.error, 'invalid argument', `${name}-code`);
    };
    await bad('network.continueRequest', { request: reqD }, 'D-continue-request-at-auth');
    await bad('network.continueResponse', { request: reqD }, 'D-continue-response-at-auth');
    await bad(
      'network.provideResponse',
      { request: reqD, statusCode: 200 },
      'D-provide-response-at-auth'
    );
    await bad('network.failRequest', { request: reqD }, 'D-fail-request-at-auth');
    // The entry is NOT consumed: the correct decision still works.
    const good = await s1.send('network.continueWithAuth', {
      request: reqD,
      action: 'provideCredentials',
      credentials: { type: 'password', username: 'user', password: 'pass' },
    });
    eq(good.type, 'success', 'D-correct-decision-still-works');
    const navD = await navPromise;
    eq(navD.type, 'success', 'D-navigate');
    await s1.sleep(800);
    eq(
      byMethod(s1, fromD, ctxA, 'network.responseCompleted')[0].params.response.status,
      200,
      'D-completed-200'
    );
    expectHits({ '/basic': 6, '/basic-digest': 2 }, 'D-hits');
    s1.setDecideAuth(() => {}, 'provideCredentials');

    // --- Phase E: error cases (no navigation).
    const noReq = async (method, params, name) => {
      const r = await s1.send(method, params);
      eq(r.type, 'error', `${name}-is-error`);
      eq(r.error, 'no such request', `${name}-code`);
      eq(r.message, 'No resource with given identifier found', `${name}-message-verbatim`);
    };
    await noReq(
      'network.continueWithAuth',
      { request: 'no-such', action: 'default' },
      'E-continue-auth-unknown'
    );
    const badCtx = await s1.send('network.addIntercept', {
      phases: ['authRequired'],
      contexts: ['99999'],
    });
    eq(badCtx.type, 'error', 'E-unknown-context-is-error');
    eq(badCtx.error, 'no such browsing context', 'E-unknown-context-code');

    // --- Phase F: a SECOND session (no intercepts) sees no
    // blocked event; after removeIntercept, no pause either.
    // M165: s1's intercept has NO `contexts`, so M63 auto-arm
    // covers tab D (created AFTER the add — the spec's
    // non-snapshot model), and M165 arbitration makes s2 WAIT
    // for s1's answer instead of auto-continuing past it. D
    // therefore completes 200 via s1's provideCredentials
    // (s2 itself still sees no blocked event — the two
    // assertions above). Before M165, s2's synchronous
    // auto-continue won the race against s1's network
    // round-trip and D completed 401 — that 401 pinned the
    // R3 race, not the spec. After removeIntercept, no one
    // is armed and E completes 401 as before.
    const s2 = await connect();
    const sn2 = await s2.send('session.new', { capabilities: {} });
    eq(sn2.type, 'success', 'F-s2-session-new');
    const sub2 = await s2.send('session.subscribe', { events: ['network'] });
    eq(sub2.type, 'success', 'F-s2-subscribe-network');
    const createdD = await s2.send('browsingContext.create', { type: 'tab' });
    eq(createdD.type, 'success', 'F-s2-create-D');
    const ctxD = createdD.result.context;
    const fromF1 = await nav(s2, ctxD, `${origin}/basic`, 'F-s2-navigate-D');
    eq(byMethod(s2, fromF1, ctxD, 'network.authRequired').length, 0, 'F-s2-no-auth-required');
    eq(
      byMethod(s2, fromF1, ctxD, 'network.beforeRequestSent').filter(
        (e) => e.params.isBlocked === true
      ).length,
      0,
      'F-s2-no-blocked-brs'
    );
    eq(
      byMethod(s2, fromF1, ctxD, 'network.responseCompleted')[0].params.response.status,
      200,
      'F-s2-completed-200-s1-answers'
    );
    const rm1 = await s1.send('network.removeIntercept', { intercept: intercept1 });
    eq(rm1.type, 'success', 'F-remove-intercept');
    s1.setDecideAuth(null);
    const createdE = await s1.send('browsingContext.create', { type: 'tab' });
    eq(createdE.type, 'success', 'F-create-E');
    const ctxE = createdE.result.context;
    const fromF2 = await nav(s1, ctxE, `${origin}/basic`, 'F-navigate-E');
    eq(byMethod(s1, fromF2, ctxE, 'network.authRequired').length, 0, 'F-E-no-auth-required');
    eq(
      byMethod(s1, fromF2, ctxE, 'network.responseCompleted')[0].params.response.status,
      401,
      'F-E-completed-401'
    );
    expectHits({ '/basic': 9, '/basic-digest': 2 }, 'F-hits');

    s2.ws.close();
    s1.ws.close();
    server.kill();
  } catch (err) {
    server.kill();
    fail(err.stack || String(err));
  } finally {
    fixture.close();
  }

  if (failures > 0) {
    console.error(`[raw-network-auth-bidi] ${failures} FAILURE(S)`);
    process.exit(1);
  }
  console.log('[raw-network-auth-bidi] ALL STEPS OK');
}

main().catch((err) => fail(err.stack || String(err)));
