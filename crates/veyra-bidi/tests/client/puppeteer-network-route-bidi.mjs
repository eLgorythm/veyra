// Gate 1 (M63): Puppeteer over BiDi — interception follows new tabs.
//
// Puppeteer has no context-level `setRequestInterception` API
// (bidi/Page.js: per-page only), so the intercepts are driven
// through the low-level session API: `browser.connection.send`
// (`network.addIntercept` / `removeIntercept`), like M61's
// Gate 1. The request decisions use Puppeteer's own
// `page.on('request')` + `request.continue()` /
// `request.respond()` — the BrowsingContext handler emits
// 'request' for every blocked `beforeRequestSent` with
// redirectCount 0, with no interception-flag gate, so a
// raw-added intercept is answerable at this layer.
//
// Steps: (1) control load on page A (no interception);
// (2) raw `addIntercept {phases: ["beforeRequestSent"]}` with
// NO `contexts` → `browser.newPage()` (tab B, created AFTER
// the add) → navigate B: B's CSS request is BLOCKED (fulfill
// it with the alt stylesheet, assert it applies — proving the
// pause is real and answerable, not just an event); (3)
// control: REMOVE the global intercept first, then a second
// intercept with `contexts: [A]` only → new page C →
// navigate C → C's requests are NOT blocked
// (`canBeIntercepted() === false`, hit counts prove the real
// bytes arrived); (4) re-add a global intercept, then
// `removeIntercept` it → re-navigate B (auto-armed in step 2
// — now NOT blocked, proving disarm flows through auto-armed
// targets) and new page D → navigate D → NOT blocked;
// (5) re-add a global intercept → a tab created in a NEW user
// context (`browser.createBrowserContext()`) → its requests
// ARE blocked (global means all user contexts).
//
// Deviations from the plan's §5 step list (recorded in the
// eval): (a) step 3 removes the global intercept before
// adding the scoped one — as written, C would be blocked by
// the still-live global intercept and the control would prove
// nothing about explicit `contexts` (the plan's §0 probe
// control #4 isolates the same way, on a separate session);
// (b) step 4 re-adds the global intercept before removing it
// (step 3 removed it) and additionally re-navigates B, the
// tab auto-armed in step 2 — that re-navigation is the direct
// proof that disarm reaches auto-armed targets; the plan's
// D-only navigation cannot show it, since D was never armed;
// (c) the request decisions go through `conn.send`
// (`network.continueRequest` / `network.provideResponse` with
// `req.id` as the network request id — the M61 Gate 1 shape),
// NOT `request.continue()` / `request.respond()`: Puppeteer's
// high-level API throws "Request Interception is not
// enabled!" for a raw-added intercept (its
// `verifyInterception` checks the page's own flag, set only
// by `page.setRequestInterception(true)` — proven by the
// debug probe in `~/workspace/m63-logs/debug-hang.mjs`). The
// Puppeteer-visible proof of the pause is
// `canBeIntercepted() === true` on the Request plus the
// successful load after the raw decisions.
//
// (d) M98 §7: the `canBeIntercepted() === true` proof is read
// INSIDE the request handler, while the request is paused —
// NOT after `goto` returns. Puppeteer 25.18 overwrites
// `Request.#event.isBlocked` on EVERY network event
// (`bidi/core/Request.js`: authRequired/fetchError/
// responseStarted/responseCompleted), so after a request
// completes the flag reflects its last (unblocked) event and
// reads `false`. That is the spec-faithful wire value: a
// continued request's response events carry `isBlocked:
// false` (Firefox's own trace in
// https://bugzilla.mozilla.org/show_bug.cgi?id=2087477 —
// `beforeRequestSent isBlocked=true`, then
// `responseStarted`/`responseCompleted isBlocked=false`).
// Reading the flag after completion is a 25.16-era artifact
// (25.16 never overwrote it, so the paused value stuck).
//
// The server is spawned here (debug `veyra bidi --port 0`;
// the port is parsed from its stdout) and killed in `finally`
// — `browser.close()` sends BiDi `browser.close`, which shuts
// the server down, but the kill is belt-and-braces.
//
// Usage: node puppeteer-network-route-bidi.mjs
// Exit 0 = all assertions passed; exit 1 = failure (message on stderr).

import { spawn } from 'node:child_process';
import http from 'node:http';
import { fileURLToPath } from 'node:url';
import path from 'node:path';
import puppeteer from 'puppeteer-core';

const scriptDir = path.dirname(fileURLToPath(import.meta.url));
const veyraBin = path.resolve(scriptDir, '..', '..', '..', '..', 'target', 'debug', 'veyra');

const pngA = Buffer.from(
  'iVBORw0KGgoAAAANSUhEUgAAAAEAAAABCAYAAAAfFcSJAAAADUlEQVR42mP8z8BQDwAEhQGAhKmMIQAAAABJRU5ErkJggg==',
  'base64'
);

const pageHtml =
  `<html><head><title>Net</title><link rel="stylesheet" href="/style.css">` +
  `<script src="/app.js"></script></head><body><p id="t">hi</p>` +
  `<img src="/img.png"></body></html>`;
const cssBody = '#t{color:red}';
const altCssBody = '#t{color:blue}';
const jsBody = 'window.__app = 1;';

const fail = (step, message) => {
  throw new Error(`FAIL ${step}: ${message}`);
};
const eq = (got, expected, step) => {
  if (JSON.stringify(got) !== JSON.stringify(expected)) {
    fail(step, `expected ${JSON.stringify(expected)}, got ${JSON.stringify(got)}`);
  }
  console.error(`[puppeteer-network-route-bidi] ${step} OK`);
};
const ok = (cond, step, detail = '') => {
  if (!cond) fail(step, detail || 'condition false');
  console.error(`[puppeteer-network-route-bidi] ${step} OK`);
};

async function main() {
  const hits = { '/page': 0, '/style.css': 0, '/app.js': 0, '/img.png': 0 };
  const fixture = http.createServer((req, res) => {
    const url = new URL(req.url, 'http://127.0.0.1');
    const p = url.pathname;
    if (p in hits) hits[p]++;
    if (p === '/page') {
      res.writeHead(200, { 'content-type': 'text/html; charset=utf-8' });
      res.end(pageHtml);
    } else if (p === '/style.css') {
      res.writeHead(200, { 'content-type': 'text/css', 'cache-control': 'max-age=60' });
      res.end(cssBody);
    } else if (p === '/app.js') {
      res.writeHead(200, { 'content-type': 'text/javascript', 'cache-control': 'max-age=60' });
      res.end(jsBody);
    } else if (p === '/img.png') {
      res.writeHead(200, { 'content-type': 'image/png', 'cache-control': 'max-age=60' });
      res.end(pngA);
    } else {
      res.writeHead(404, { 'content-type': 'text/html' });
      res.end('unknown route');
    }
  });
  await new Promise((resolve) => fixture.listen(0, '127.0.0.1', resolve));
  const origin = `http://127.0.0.1:${fixture.address().port}`;

  const server = spawn(veyraBin, ['bidi', '--port', '0'], { stdio: ['ignore', 'pipe', 'pipe'] });
  let serverOut = '';
  server.stderr.on('data', (chunk) => {
    serverOut += chunk.toString();
  });
  const wsUrl = await new Promise((resolve, reject) => {
    const timeout = setTimeout(() => reject(new Error('server did not print its ws URL in 10s')), 10000);
    server.stdout.on('data', (chunk) => {
      const text = chunk.toString();
      const match = text.match(/webSocketDebuggerUrl: (ws:\/\/127\.0\.0\.1:\d+\/\S*)/);
      if (match) {
        clearTimeout(timeout);
        resolve(match[1]);
      }
    });
    server.on('exit', (code) => {
      clearTimeout(timeout);
      reject(new Error(`server exited early with code ${code}: ${serverOut}`));
    });
  });

  let browser;
  try {
    browser = await puppeteer.connect({
      browserWSEndpoint: wsUrl,
      protocol: 'webDriverBiDi',
    });
    const conn = browser.connection;
    ok(conn && typeof conn.send === 'function', 'conn-send-exists');

    // Page A's browsing context id: diff getTree before /
    // after newPage (the default context "1" is about:blank).
    const treeBefore = await conn.send('browsingContext.getTree', {});
    const beforeIds = new Set(treeBefore.result.contexts.map((c) => c.context));
    const pageA = await browser.newPage();
    const treeAfter = await conn.send('browsingContext.getTree', {});
    const newIds = treeAfter.result.contexts
      .map((c) => c.context)
      .filter((id) => !beforeIds.has(id));
    eq(newIds.length, 1, 'page-a-context-diff');
    const ctxA = newIds[0];

    const requestsA = [];
    pageA.on('request', (req) => requestsA.push(req));
    const tColor = async (pg) =>
      pg.evaluate(() => getComputedStyle(document.querySelector('#t')).getPropertyValue('color'));

    // A mode-aware request handler: in 'blocked' mode every
    // request is answered via the low-level session API
    // (deviation (c): `request.continue()` / `respond()`
    // refuse a raw-added intercept) — CSS fulfilled with the
    // alt sheet via `provideResponse`, the rest continued;
    // in 'control' mode it only records (a decision sent
    // with no pause behind it would error `no such request`).
    const makeHandler = (sink, state) => async (req) => {
      sink.push(req);
      if (state.mode !== 'blocked') return;
      // M98 §7 (d): read the flag WHILE paused — after the
      // request completes it reads false (25.18 overwrites
      // it on every network event; see the header note).
      state.blockedFlags.push(req.canBeIntercepted());
      try {
        if (req.url().endsWith('/style.css')) {
          const r = await conn.send('network.provideResponse', {
            request: req.id,
            statusCode: 200,
            headers: [{ name: 'content-type', value: { type: 'string', value: 'text/css' } }],
            body: { type: 'string', value: altCssBody },
          });
          if (r.type !== 'success') throw new Error(`provideResponse: ${JSON.stringify(r)}`);
        } else {
          const r = await conn.send('network.continueRequest', { request: req.id });
          if (r.type !== 'success') throw new Error(`continueRequest: ${JSON.stringify(r)}`);
        }
        state.answered++;
      } catch (err) {
        state.errors.push(`${req.url()}: ${err.message}`);
      }
    };

    // --- Step 1: control — no interception, 4 requests.
    await pageA.goto(`${origin}/page`);
    eq(
      requestsA.map((r) => r.url()).sort(),
      [`${origin}/app.js`, `${origin}/img.png`, `${origin}/page`, `${origin}/style.css`].sort(),
      'step1-request-urls'
    );
    ok(
      requestsA.every((r) => r.canBeIntercepted() === false),
      'step1-not-blocked'
    );
    eq(hits, { '/page': 1, '/style.css': 1, '/app.js': 1, '/img.png': 1 }, 'step1-hits');
    eq(await tColor(pageA), '#ff0000', 'step1-css-applied');
    eq(await pageA.evaluate(() => window.__app), 1, 'step1-script-ran');

    // --- Step 2: global intercept (NO contexts) → tab B
    // created AFTER the add → B's requests are BLOCKED.
    const addGlobal = await conn.send('network.addIntercept', {
      phases: ['beforeRequestSent'],
    });
    ok(typeof addGlobal.result.intercept === 'string', 'step2-addintercept-id');
    const globalId = addGlobal.result.intercept;

    const pageB = await browser.newPage();
    const requestsB = [];
    const stateB = { mode: 'blocked', answered: 0, errors: [], blockedFlags: [] };
    pageB.on('request', makeHandler(requestsB, stateB));
    await pageB.goto(`${origin}/page`);
    eq(requestsB.length, 4, 'step2-b-four-requests-seen');
    ok(
      stateB.blockedFlags.length === 4 && stateB.blockedFlags.every((f) => f === true),
      'step2-b-requests-blocked',
      stateB.blockedFlags.join(', ')
    );
    eq(stateB.answered, 4, 'step2-b-four-requests-answered');
    eq(stateB.errors, [], 'step2-b-no-handler-errors');
    // The CSS was fulfilled, never fetched: its hit count is
    // flat; the document was fetched, and js/img were served
    // from the shared default-context cache (M42 partition,
    // warmed by step 1) — no new hits.
    eq(hits, { '/page': 2, '/style.css': 1, '/app.js': 1, '/img.png': 1 }, 'step2-hits-css-fulfilled');
    eq(await tColor(pageB), '#0000ff', 'step2-alt-css-applied');
    eq(await pageB.evaluate(() => window.__app), 1, 'step2-script-ran');

    // --- Step 3: control — REMOVE the global intercept first
    // (deviation (a): otherwise C would be blocked by it and
    // the control would prove nothing), then an intercept
    // scoped to A only → new page C is NOT blocked.
    const rmGlobal = await conn.send('network.removeIntercept', { intercept: globalId });
    ok(rmGlobal && typeof rmGlobal === 'object', 'step3-remove-global-ok');
    const addScoped = await conn.send('network.addIntercept', {
      phases: ['beforeRequestSent'],
      contexts: [ctxA],
    });
    ok(typeof addScoped.result.intercept === 'string', 'step3-addintercept-id');
    const pageC = await browser.newPage();
    const requestsC = [];
    pageC.on('request', (req) => requestsC.push(req));
    await pageC.goto(`${origin}/page`);
    eq(requestsC.length, 4, 'step3-c-four-requests-seen');
    ok(
      requestsC.every((r) => r.canBeIntercepted() === false),
      'step3-c-requests-not-blocked'
    );
    // Only the document re-fetches (no freshness lifetime);
    // the subresources come from the shared context cache
    // (M62 step-1 shape) — the real-bytes proof for them is
    // the applied red CSS + the ran script, not new hits.
    eq(hits, { '/page': 3, '/style.css': 1, '/app.js': 1, '/img.png': 1 }, 'step3-hits-doc-only');
    eq(await tColor(pageC), '#ff0000', 'step3-css-applied');
    eq(await pageC.evaluate(() => window.__app), 1, 'step3-script-ran');

    // --- Step 4: re-add a global intercept (it covers the
    // live tabs A, B, C at add time), then removeIntercept it
    // (deviation (b): step 3 removed the first one). B — the
    // tab auto-armed in step 2 — is re-navigated: its requests
    // must NOT be blocked anymore, proving disarm reaches
    // auto-armed targets. New page D is not blocked either.
    const addGlobal2 = await conn.send('network.addIntercept', {
      phases: ['beforeRequestSent'],
    });
    ok(typeof addGlobal2.result.intercept === 'string', 'step4-addintercept-id');
    const rmGlobal2 = await conn.send('network.removeIntercept', {
      intercept: addGlobal2.result.intercept,
    });
    ok(rmGlobal2 && typeof rmGlobal2 === 'object', 'step4-removeintercept-ok');
    stateB.mode = 'control';
    const bMark = requestsB.length;
    await pageB.goto(`${origin}/page`);
    const bSecond = requestsB.slice(bMark);
    eq(bSecond.length, 4, 'step4-b-four-requests-seen');
    ok(
      bSecond.every((r) => r.canBeIntercepted() === false),
      'step4-b-requests-not-blocked-after-disarm'
    );
    // B's CSS is fetched for real now (red, not the alt blue).
    eq(hits, { '/page': 4, '/style.css': 1, '/app.js': 1, '/img.png': 1 }, 'step4-hits-doc-only');
    eq(await tColor(pageB), '#ff0000', 'step4-b-real-css-applied');
    const pageD = await browser.newPage();
    const requestsD = [];
    pageD.on('request', (req) => requestsD.push(req));
    await pageD.goto(`${origin}/page`);
    eq(requestsD.length, 4, 'step4-d-four-requests-seen');
    ok(
      requestsD.every((r) => r.canBeIntercepted() === false),
      'step4-d-requests-not-blocked'
    );
    eq(hits, { '/page': 5, '/style.css': 1, '/app.js': 1, '/img.png': 1 }, 'step4-d-hits-doc-only');
    eq(await tColor(pageD), '#ff0000', 'step4-css-applied');
    eq(await pageD.evaluate(() => window.__app), 1, 'step4-script-ran');

    // --- Step 5: a fresh global intercept → a tab created in
    // a NEW user context after the add IS blocked (global
    // means all user contexts).
    const addGlobal3 = await conn.send('network.addIntercept', {
      phases: ['beforeRequestSent'],
    });
    ok(typeof addGlobal3.result.intercept === 'string', 'step5-addintercept-id');
    const userCtx = await browser.createBrowserContext();
    const pageE = await userCtx.newPage();
    const requestsE = [];
    const stateE = { mode: 'blocked', answered: 0, errors: [], blockedFlags: [] };
    pageE.on('request', makeHandler(requestsE, stateE));
    await pageE.goto(`${origin}/page`);
    eq(requestsE.length, 4, 'step5-e-four-requests-seen');
    ok(
      stateE.blockedFlags.length === 4 && stateE.blockedFlags.every((f) => f === true),
      'step5-e-requests-blocked',
      stateE.blockedFlags.join(', ')
    );
    eq(stateE.answered, 4, 'step5-e-four-requests-answered');
    eq(stateE.errors, [], 'step5-e-no-handler-errors');
    // The new user context has its OWN cache partition (M42),
    // cold: js/img are fetched for real after the continue,
    // while the CSS is fulfilled and never fetched.
    eq(hits, { '/page': 6, '/style.css': 1, '/app.js': 2, '/img.png': 2 }, 'step5-hits-css-fulfilled');
    eq(await tColor(pageE), '#0000ff', 'step5-alt-css-applied');
    eq(await pageE.evaluate(() => window.__app), 1, 'step5-script-ran');

    console.error('[puppeteer-network-route-bidi] ALL STEPS OK');
  } finally {
    if (browser) {
      try {
        await browser.close();
      } catch {
        // Already gone.
      }
    }
    server.kill();
    fixture.close();
  }
}

main().catch((err) => {
  console.error(err);
  process.exit(1);
});
