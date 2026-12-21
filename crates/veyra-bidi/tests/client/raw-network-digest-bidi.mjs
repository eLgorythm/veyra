// Gate 2 (M68): raw BiDi — `network.continueWithAuth`
// against Digest challenges, the PRIMARY gate for the
// spec shapes the Puppeteer gate cannot see.
//
// Phases: (A) blocked `authRequired` field-for-field for a
// Digest qop=auth challenge (`isBlocked: true`, `intercepts:
// ["intercept-1"]`, `response.authChallenges == [{scheme:
// "Digest", realm: "Veyra"}]`, `response.status == 401`,
// exactly one `beforeRequestSent` before it — the held RWS,
// unblocked — no duplicates, raw `continueWithAuth`
// provideCredentials → 200 + exactly ONE `responseStarted`
// after the retry); (B) SHA-256 + qop=auth → 200;
// (C) `stale=true` → 200 after the engine-internal second
// fetch: exactly ONE `authRequired` (one driver decision)
// and exactly 3 fixture hits (N1 401, stale N2 401, N2 200);
// (D) mixed Basic+Digest → both challenges surfaced in
// order, provideCredentials → 200 (Digest preferred);
// (E) wrong credentials → 401 loads (one retry, no hang);
// (F) `default` resumes with the 401 (no retry fetch).
//
// The fixture verifies every Digest `Authorization` with
// `node:crypto` (md5/sha256), independent of the Rust
// crates — a 200 proves the engine's Digest header was
// correct. Blocked `authRequired` events are answered by a
// `decideAuth` callback invoked from `onmessage` (the M61
// raw-gate shape — the navigate reply waits for the
// decision, so answering after the await would deadlock).
//
// The server is spawned here (debug `veyra bidi --port 0`;
// the port is parsed from its stdout) and killed in `finally`.
//
// Usage: node raw-network-digest-bidi.mjs
// Exit 0 = all assertions passed; exit 1 = failure (message on stderr).

import { spawn } from 'node:child_process';
import http from 'node:http';
import crypto from 'node:crypto';

const BIN = '/home/hatch/workspace/veyra/target/debug/veyra';

// --- M68: independent Digest verification (RFC 7616) ---
const hashHex = (alg, s) => crypto.createHash(alg).update(s).digest('hex');
const nodeAlg = (challengeAlg) => (challengeAlg === 'SHA-256' ? 'sha256' : 'md5');

function parseDigestAuth(header) {
  if (!header || !header.startsWith('Digest ')) return null;
  const rest = header.slice('Digest '.length);
  const parts = [];
  let cur = '';
  let inQ = false;
  let esc = false;
  for (const ch of rest) {
    if (esc) {
      cur += ch;
      esc = false;
      continue;
    }
    if (ch === '\\' && inQ) {
      cur += ch;
      esc = true;
      continue;
    }
    if (ch === '"') inQ = !inQ;
    if (ch === ',' && !inQ) {
      parts.push(cur);
      cur = '';
      continue;
    }
    cur += ch;
  }
  parts.push(cur);
  const params = {};
  for (const part of parts) {
    const eq = part.indexOf('=');
    if (eq === -1) continue;
    const name = part.slice(0, eq).trim().toLowerCase();
    let raw = part.slice(eq + 1).trim();
    if (raw.startsWith('"')) {
      raw = raw.slice(1);
      let val = '';
      for (let i = 0; i < raw.length; i++) {
        if (raw[i] === '\\' && i + 1 < raw.length) {
          val += raw[i + 1];
          i++;
          continue;
        }
        if (raw[i] === '"') break;
        val += raw[i];
      }
      params[name] = val;
    } else {
      params[name] = raw.split(/[\s,]/)[0];
    }
  }
  return params;
}

function digestOk(req, expectedNonce, challengeAlg) {
  const params = parseDigestAuth(req.headers.authorization);
  if (!params) return false;
  if (params.username !== 'user' || params.nonce !== expectedNonce) return false;
  if (params.realm !== 'Veyra') return false;
  const url = new URL(req.url, 'http://127.0.0.1');
  const uri = url.pathname + url.search;
  const alg = nodeAlg(challengeAlg);
  const ha1 = hashHex(alg, `user:${params.realm}:pass`);
  const ha2 = hashHex(alg, `${req.method}:${uri}`);
  let expected;
  if (params.qop === 'auth') {
    expected = hashHex(
      alg,
      `${ha1}:${expectedNonce}:${params.nc}:${params.cnonce}:auth:${ha2}`
    );
  } else {
    expected = hashHex(alg, `${ha1}:${expectedNonce}:${ha2}`);
  }
  return params.response === expected;
}

let failures = 0;
function ok(cond, name, extra = '') {
  if (cond) console.log(`[raw-network-digest-bidi] ${name} OK`);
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
  const hits = {
    '/digest': 0,
    '/digest-sha256': 0,
    '/digest-stale': 0,
    '/digest-mixed': 0,
  };
  const fixture = http.createServer((req, res) => {
    const p = new URL(req.url, 'http://127.0.0.1').pathname;
    if (p in hits) hits[p]++;
    const digest401 = (challenge) => {
      res.writeHead(401, {
        'content-type': 'text/html',
        'www-authenticate': challenge,
      });
      res.end('<!doctype html><title>Denied</title><body>DIGEST-MARKER</body>');
    };
    if (p === '/digest') {
      if (digestOk(req, 'd1nonce', 'MD5')) {
        res.writeHead(200, { 'content-type': 'text/html' });
        res.end('<!doctype html><title>DigestSecret</title><body>DIGEST-SECRET-MARKER</body>');
      } else {
        digest401(
          'Digest realm="Veyra", nonce="d1nonce", algorithm=MD5, qop="auth", opaque="d1opaque"'
        );
      }
      return;
    }
    if (p === '/digest-sha256') {
      if (digestOk(req, 'd2nonce', 'SHA-256')) {
        res.writeHead(200, { 'content-type': 'text/html' });
        res.end('<!doctype html><title>DigestSha256</title><body>DIGEST-SHA256-MARKER</body>');
      } else {
        digest401(
          'Digest realm="Veyra", nonce="d2nonce", algorithm=SHA-256, qop="auth", opaque="d2opaque"'
        );
      }
      return;
    }
    if (p === '/digest-stale') {
      if (digestOk(req, 'stale-nonce-2', 'MD5')) {
        res.writeHead(200, { 'content-type': 'text/html' });
        res.end('<!doctype html><title>DigestStale</title><body>DIGEST-STALE-MARKER</body>');
      } else if (digestOk(req, 'stale-nonce-1', 'MD5')) {
        digest401('Digest realm="Veyra", nonce="stale-nonce-2", stale=true');
      } else {
        digest401('Digest realm="Veyra", nonce="stale-nonce-1"');
      }
      return;
    }
    if (p === '/digest-mixed') {
      if (digestOk(req, 'mixednonce', 'MD5')) {
        res.writeHead(200, { 'content-type': 'text/html' });
        res.end('<!doctype html><title>DigestMixed</title><body>DIGEST-MIXED-MARKER</body>');
      } else {
        res.writeHead(401, {
          'content-type': 'text/html',
          'www-authenticate': [
            'Basic realm="Veyra"',
            'Digest realm="Veyra", nonce="mixednonce"',
          ],
        });
        res.end('<!doctype html><title>Denied</title><body>DIGEST-MARKER</body>');
      }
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
    let decideAuthCreds = { type: 'password', username: 'user', password: 'pass' };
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
      setDecideAuth(fn, action = 'provideCredentials', creds = null) {
        decideAuthAction = action;
        if (creds) decideAuthCreds = creds;
        decideAuth = fn
          ? async (p) => {
              const params = { request: p.request.request, action: decideAuthAction };
              if (decideAuthAction === 'provideCredentials') {
                params.credentials = decideAuthCreds;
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

    // --- Phase A: blocked Digest authRequired field-for-field.
    const add1 = await s1.send('network.addIntercept', { phases: ['authRequired'] });
    eq(add1.type, 'success', 'A-add-intercept');
    const intercept1 = add1.result.intercept;
    eq(typeof intercept1, 'string', 'A-intercept-id-string');
    let authSeen = 0;
    s1.setDecideAuth(() => {
      authSeen++;
    });
    const fromA = await nav(s1, ctxA, `${origin}/digest`, 'A-navigate');
    eq(authSeen, 1, 'A-one-auth-pause');
    const brsA = byMethod(s1, fromA, ctxA, 'network.beforeRequestSent');
    eq(brsA.length, 1, 'A-one-brs', `got ${brsA.length}`);
    eq(brsA[0].params.isBlocked, false, 'A-brs-held-unblocked');
    eq(brsA[0].params.redirectCount, 0, 'A-brs-redirect-count');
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
    eq(chA[0].scheme, 'Digest', 'A-auth-challenges-scheme');
    eq(chA[0].realm, 'Veyra', 'A-auth-challenges-realm');
    ok(Number.isInteger(a.timestamp) && a.timestamp > 0, 'A-auth-timestamp-int');
    const rsA = byMethod(s1, fromA, ctxA, 'network.responseStarted');
    eq(rsA.length, 1, 'A-one-response-started', `got ${rsA.length}`);
    eq(rsA[0].params.response.status, 200, 'A-response-started-200');
    eq(rsA[0].params.request.request, brsA[0].params.request.request, 'A-rs-same-request-id');
    const rcA = byMethod(s1, fromA, ctxA, 'network.responseCompleted');
    eq(rcA.length, 1, 'A-one-response-completed');
    eq(rcA[0].params.response.status, 200, 'A-response-completed-200');
    eq(s1.decideErrors.length, 0, 'A-no-decide-errors', JSON.stringify(s1.decideErrors));
    expectHits(
      { '/digest': 2, '/digest-sha256': 0, '/digest-stale': 0, '/digest-mixed': 0 },
      'A-hits'
    );

    // --- Phase B: SHA-256 + qop=auth → 200.
    authSeen = 0;
    const fromB = await nav(s1, ctxA, `${origin}/digest-sha256`, 'B-navigate');
    eq(authSeen, 1, 'B-one-auth-pause');
    const authB = byMethod(s1, fromB, ctxA, 'network.authRequired');
    eq(authB.length, 1, 'B-one-auth-required');
    const chB = authB[0].params.response.authChallenges;
    eq(Array.isArray(chB) && chB.length, 1, 'B-auth-challenges-one');
    eq(chB[0].scheme, 'Digest', 'B-auth-challenges-scheme');
    eq(chB[0].realm, 'Veyra', 'B-auth-challenges-realm');
    const rsB = byMethod(s1, fromB, ctxA, 'network.responseStarted');
    eq(rsB.length, 1, 'B-one-response-started');
    eq(rsB[0].params.response.status, 200, 'B-response-started-200');
    expectHits(
      { '/digest': 2, '/digest-sha256': 2, '/digest-stale': 0, '/digest-mixed': 0 },
      'B-hits'
    );

    // --- Phase C: stale=true → 200 after the engine-internal
    // second fetch: exactly ONE driver decision, 3 hits.
    authSeen = 0;
    const fromC = await nav(s1, ctxA, `${origin}/digest-stale`, 'C-navigate');
    eq(authSeen, 1, 'C-one-auth-pause');
    const authC = byMethod(s1, fromC, ctxA, 'network.authRequired');
    eq(authC.length, 1, 'C-one-auth-required');
    const rsC = byMethod(s1, fromC, ctxA, 'network.responseStarted');
    eq(rsC.length, 1, 'C-one-response-started');
    eq(rsC[0].params.response.status, 200, 'C-response-started-200');
    expectHits(
      { '/digest': 2, '/digest-sha256': 2, '/digest-stale': 3, '/digest-mixed': 0 },
      'C-hits-three'
    );

    // --- Phase D: mixed Basic+Digest → both challenges
    // surfaced in order, provideCredentials → 200.
    authSeen = 0;
    const fromD = await nav(s1, ctxA, `${origin}/digest-mixed`, 'D-navigate');
    eq(authSeen, 1, 'D-one-auth-pause');
    const authD = byMethod(s1, fromD, ctxA, 'network.authRequired');
    eq(authD.length, 1, 'D-one-auth-required');
    const chD = authD[0].params.response.authChallenges;
    eq(Array.isArray(chD) && chD.length, 2, 'D-auth-challenges-two');
    eq(chD[0].scheme, 'Basic', 'D-first-challenge-basic');
    eq(chD[1].scheme, 'Digest', 'D-second-challenge-digest');
    eq(chD[1].realm, 'Veyra', 'D-digest-realm');
    const rsD = byMethod(s1, fromD, ctxA, 'network.responseStarted');
    eq(rsD.length, 1, 'D-one-response-started');
    eq(rsD[0].params.response.status, 200, 'D-response-started-200');
    expectHits(
      { '/digest': 2, '/digest-sha256': 2, '/digest-stale': 3, '/digest-mixed': 2 },
      'D-hits'
    );

    // --- Phase E: wrong credentials → 401 loads (one retry,
    // no hang).
    let authSeenE = 0;
    s1.setDecideAuth(
      () => {
        authSeenE++;
      },
      'provideCredentials',
      { type: 'password', username: 'wrong', password: 'creds' }
    );
    const fromE = await nav(s1, ctxA, `${origin}/digest`, 'E-navigate');
    eq(authSeenE, 1, 'E-one-auth-pause');
    const rsE = byMethod(s1, fromE, ctxA, 'network.responseStarted');
    eq(rsE.length, 1, 'E-one-response-started');
    eq(rsE[0].params.response.status, 401, 'E-response-started-401');
    const rcE = byMethod(s1, fromE, ctxA, 'network.responseCompleted');
    eq(rcE.length, 1, 'E-one-response-completed');
    eq(rcE[0].params.response.status, 401, 'E-response-completed-401');
    expectHits(
      { '/digest': 4, '/digest-sha256': 2, '/digest-stale': 3, '/digest-mixed': 2 },
      'E-hits'
    );

    // --- Phase F: `default` resumes with the 401 (no retry
    // fetch).
    let authSeenF = 0;
    s1.setDecideAuth(
      () => {
        authSeenF++;
      },
      'default'
    );
    const fromF = await nav(s1, ctxA, `${origin}/digest`, 'F-navigate');
    eq(authSeenF, 1, 'F-one-auth-pause');
    eq(
      byMethod(s1, fromF, ctxA, 'network.responseCompleted')[0].params.response.status,
      401,
      'F-completed-401'
    );
    expectHits(
      { '/digest': 5, '/digest-sha256': 2, '/digest-stale': 3, '/digest-mixed': 2 },
      'F-hits-no-retry'
    );

    s1.ws.close();
    server.kill();
  } catch (err) {
    server.kill();
    fail(err.stack || String(err));
  } finally {
    fixture.close();
  }

  if (failures > 0) {
    console.error(`[raw-network-digest-bidi] ${failures} FAILURE(S)`);
    process.exit(1);
  }
  console.log('[raw-network-digest-bidi] ALL STEPS OK');
}

main().catch((err) => fail(err.stack || String(err)));
