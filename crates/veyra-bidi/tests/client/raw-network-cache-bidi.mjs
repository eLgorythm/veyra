// Gate 2 (M62): raw BiDi — cache control, no Puppeteer.
//
// Subscribes `network`, sets `network.setCacheBehavior` per
// context, navigates a fixture (document + CSS + script +
// PNG, hit-counted per URL), and asserts the observable:
// server hit counts + `fromCache` on each
// `network.responseCompleted`. The document has no freshness
// lifetime and is re-fetched on every navigation; the
// subresources carry `Cache-Control: max-age=60`.
//
// Steps: (A) `setCacheBehavior {contexts: [A], cacheBehavior:
// "bypass"}` → A navigated twice, fresh both times (hit
// counts rise, `fromCache: false`); B navigated twice,
// cached the second time (hit counts flat, `fromCache:
// true`); (B) `setCacheBehavior {cacheBehavior: "default"}`
// with NO `contexts` → A + B both cached now (absent
// contexts = all targets); (C) error cases: unknown context
// → `no such browsing context`; bad `cacheBehavior` →
// `invalid argument`; missing `cacheBehavior` → `invalid
// argument`; `network.setCacheDisabled` → `unknown method`
// (CDP-only name — §1, pinned).
//
// The server is spawned here (debug `veyra bidi --port 0`;
// the port is parsed from its stdout) and killed in `finally`.
//
// Usage: node raw-network-cache-bidi.mjs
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
  if (cond) console.log(`[raw-network-cache-bidi] ${name} OK`);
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

  try {
    const ws = new WebSocket(wsUrl);
    let nextId = 1;
    const pending = new Map();
    const events = [];
    ws.onmessage = (msg) => {
      let v;
      try {
        v = JSON.parse(msg.data);
      } catch {
        return;
      }
      if (v.type === 'event') {
        events.push(v);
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
    const send = (method, params) =>
      new Promise((resolve) => {
        const id = nextId++;
        pending.set(id, resolve);
        ws.send(JSON.stringify({ id, method, params }));
      });
    const sleep = (ms) => new Promise((r) => setTimeout(r, ms));

    const sn = await send('session.new', { capabilities: {} });
    eq(sn.type, 'success', 'session-new');
    const sub = await send('session.subscribe', { events: ['network'] });
    eq(sub.type, 'success', 'session-subscribe-network');
    const createdA = await send('browsingContext.create', { type: 'tab' });
    eq(createdA.type, 'success', 'context-create-A');
    const ctxA = createdA.result.context;
    const createdB = await send('browsingContext.create', { type: 'tab' });
    eq(createdB.type, 'success', 'context-create-B');
    const ctxB = createdB.result.context;
    ok(ctxA !== ctxB, 'contexts-differ', `${ctxA} vs ${ctxB}`);

    // responseCompleted events for one context since a mark.
    const completed = (from, ctx) =>
      events
        .slice(from)
        .filter((e) => e.method === 'network.responseCompleted' && e.params.context === ctx);
    const fromCacheMap = (list) => {
      const out = {};
      for (const e of list) {
        const u = new URL(e.params.request.url).pathname;
        out[u] = e.params.response.fromCache;
      }
      return out;
    };
    const expectHits = (expected, name) => {
      eq(JSON.stringify(hits), JSON.stringify(expected), name);
    };
    // Navigate, then let the network events drain (the
    // navigate reply can precede the subresource events —
    // same sleep shape as the M61 raw gate).
    const nav = async (ctx, url, name) => {
      const from = events.length;
      const r = await send('browsingContext.navigate', { context: ctx, url });
      eq(r.type, 'success', name);
      await sleep(800);
      return completed(from, ctx);
    };

    // --- Phase A: bypass on A only.
    const setA = await send('network.setCacheBehavior', {
      contexts: [ctxA],
      cacheBehavior: 'bypass',
    });
    eq(setA.type, 'success', 'set-cache-behavior-bypass-A');
    eq(JSON.stringify(setA.result), '{}', 'set-cache-behavior-result-empty');

    const a1 = await nav(ctxA, `${origin}/page`, 'navigate-A-1');
    eq(a1.length, 4, 'A1-four-response-completed', `got ${a1.length}`);
    expectHits({ '/page': 1, '/style.css': 1, '/app.js': 1, '/img.png': 1 }, 'A1-hits');
    eq(
      JSON.stringify(fromCacheMap(a1)),
      JSON.stringify({ '/page': false, '/style.css': false, '/app.js': false, '/img.png': false }),
      'A1-none-from-cache'
    );
    const a2 = await nav(ctxA, `${origin}/page`, 'navigate-A-2');
    eq(a2.length, 4, 'A2-four-response-completed', `got ${a2.length}`);
    expectHits({ '/page': 2, '/style.css': 2, '/app.js': 2, '/img.png': 2 }, 'A2-hits-rise');
    eq(
      JSON.stringify(fromCacheMap(a2)),
      JSON.stringify({ '/page': false, '/style.css': false, '/app.js': false, '/img.png': false }),
      'A2-none-from-cache'
    );

    // B is still cache-enabled: first load fetches, second
    // load serves the subresources from cache.
    const b1 = await nav(ctxB, `${origin}/page`, 'navigate-B-1');
    eq(b1.length, 4, 'B1-four-response-completed', `got ${b1.length}`);
    expectHits({ '/page': 3, '/style.css': 3, '/app.js': 3, '/img.png': 3 }, 'B1-hits');
    // First load on a cold cache: exactly ONE network hit
    // per subresource (preload warms, main fetch reads it —
    // the hit count is the proof). `fromCache` on the
    // subresources is NOT asserted here: preload warming
    // (M59 deviation (i)) makes it true when the preload
    // wins the race and false when it does not — the
    // document, which is never preloaded, is false either
    // way.
    eq(fromCacheMap(b1)['/page'], false, 'B1-doc-not-from-cache');
    const b2 = await nav(ctxB, `${origin}/page`, 'navigate-B-2');
    eq(b2.length, 4, 'B2-four-response-completed', `got ${b2.length}`);
    expectHits({ '/page': 4, '/style.css': 3, '/app.js': 3, '/img.png': 3 }, 'B2-hits-flat-subresources');
    eq(
      JSON.stringify(fromCacheMap(b2)),
      JSON.stringify({ '/page': false, '/style.css': true, '/app.js': true, '/img.png': true }),
      'B2-subresources-from-cache'
    );

    // --- Phase B: `default` with NO contexts = all targets.
    const setAll = await send('network.setCacheBehavior', { cacheBehavior: 'default' });
    eq(setAll.type, 'success', 'set-cache-behavior-default-all');
    const a3 = await nav(ctxA, `${origin}/page`, 'navigate-A-3');
    eq(a3.length, 4, 'A3-four-response-completed', `got ${a3.length}`);
    expectHits({ '/page': 5, '/style.css': 3, '/app.js': 3, '/img.png': 3 }, 'A3-hits-flat-subresources');
    eq(
      JSON.stringify(fromCacheMap(a3)),
      JSON.stringify({ '/page': false, '/style.css': true, '/app.js': true, '/img.png': true }),
      'A3-subresources-from-cache'
    );
    const b3 = await nav(ctxB, `${origin}/page`, 'navigate-B-3');
    eq(b3.length, 4, 'B3-four-response-completed', `got ${b3.length}`);
    expectHits({ '/page': 6, '/style.css': 3, '/app.js': 3, '/img.png': 3 }, 'B3-hits-flat-subresources');
    eq(
      JSON.stringify(fromCacheMap(b3)),
      JSON.stringify({ '/page': false, '/style.css': true, '/app.js': true, '/img.png': true }),
      'B3-subresources-from-cache'
    );

    // --- Phase C: error cases (no navigation).
    const badCtx = await send('network.setCacheBehavior', {
      contexts: ['99999'],
      cacheBehavior: 'bypass',
    });
    eq(badCtx.type, 'error', 'unknown-context-is-error');
    eq(badCtx.error, 'no such browsing context', 'unknown-context-code');
    const badVal = await send('network.setCacheBehavior', { cacheBehavior: 'off' });
    eq(badVal.type, 'error', 'bad-cache-behavior-is-error');
    eq(badVal.error, 'invalid argument', 'bad-cache-behavior-code');
    const missing = await send('network.setCacheBehavior', {});
    eq(missing.type, 'error', 'missing-cache-behavior-is-error');
    eq(missing.error, 'invalid argument', 'missing-cache-behavior-code');
    const nonString = await send('network.setCacheBehavior', { cacheBehavior: 1 });
    eq(nonString.type, 'error', 'non-string-cache-behavior-is-error');
    eq(nonString.error, 'invalid argument', 'non-string-cache-behavior-code');
    const nonArrayCtx = await send('network.setCacheBehavior', {
      contexts: ctxA,
      cacheBehavior: 'bypass',
    });
    eq(nonArrayCtx.type, 'error', 'non-array-contexts-is-error');
    eq(nonArrayCtx.error, 'invalid argument', 'non-array-contexts-code');
    // CDP-only name: stays `unknown method` (M62 §1).
    const disabled = await send('network.setCacheDisabled', { cacheDisabled: true });
    eq(disabled.type, 'error', 'set-cache-disabled-is-error');
    eq(disabled.error, 'unknown method', 'set-cache-disabled-code');
    eq(disabled.message, 'unknown method: network.setCacheDisabled', 'set-cache-disabled-message');

    ws.close();
    server.kill();
  } catch (err) {
    server.kill();
    fail(err.stack || String(err));
  } finally {
    fixture.close();
  }

  if (failures > 0) {
    console.error(`[raw-network-cache-bidi] ${failures} FAILURE(S)`);
    process.exit(1);
  }
  console.log('[raw-network-cache-bidi] ALL STEPS OK');
}

main().catch((err) => fail(err.stack || String(err)));
