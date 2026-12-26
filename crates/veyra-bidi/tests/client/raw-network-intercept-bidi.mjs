// Gate 2 (M60): raw BiDi — network interception, no Puppeteer.
//
// Subscribes `network`, adds an intercept, navigates a fixture
// (document + CSS + script + PNG), and answers each blocked
// `beforeRequestSent` from the event handler while the
// navigate is still pending (the navigate only resolves once
// every pause is decided — that is the pump's whole point).
// Asserts: exactly ONE blocked `beforeRequestSent` per request
// (redirectCount 0) with `isBlocked: true` and `intercepts:
// [intercept]`; `continueRequest` with a url override fetches
// the overridden URL; `provideResponse` serves the given body
// (read back via `network.getData`); `failRequest` produces a
// `fetchError` with `ERR_ABORTED`; the three decision commands
// and `removeIntercept` reject unknown ids with the verbatim
// errors; `addIntercept` rejects Tier 2 phases, non-empty
// `urlPatterns`, and unknown contexts; removing the real
// intercept leaves the next navigation unblocked.
//
// The server is spawned here (debug `veyra bidi --port 0`; the
// port is parsed from its stdout) and killed in `finally`.
//
// Usage: node raw-network-intercept-bidi.mjs
// Exit 0 = all assertions passed; exit 1 = failure (message on stderr).

import { spawn } from 'node:child_process';
import http from 'node:http';

const BIN = '/home/hatch/workspace/veyra/target/debug/veyra';
const PNG_A_B64 =
  'iVBORw0KGgoAAAANSUhEUgAAAAEAAAABCAYAAAAfFcSJAAAADUlEQVR42mP8z8BQDwAEhQGAhKmMIQAAAABJRU5ErkJggg==';
const PNG_B_B64 =
  'iVBORw0KGgoAAAANSUhEUgAAAAEAAAABCAYAAAAfFcSJAAAADUlEQVR42mNk+M9QDwADhgGAWjR9awAAAABJRU5ErkJggg==';
const pngA = Buffer.from(PNG_A_B64, 'base64');
const pngB = Buffer.from(PNG_B_B64, 'base64');

let failures = 0;
function ok(cond, name, extra = '') {
  if (cond) console.log(`[raw-network-intercept-bidi] ${name} OK`);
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
  const fixture = http.createServer((req, res) => {
    if (req.url === '/page') {
      res.writeHead(200, { 'content-type': 'text/html' });
      res.end(
        '<!doctype html><title>Net</title><link rel="stylesheet" href="/style.css">' +
          '<img src="/img.png"><script src="/app.js"></script><body><p>hi</p></body>'
      );
      return;
    }
    if (req.url === '/style.css') {
      res.writeHead(200, { 'content-type': 'text/css', 'cache-control': 'max-age=60' });
      res.end('p { color: red; }');
      return;
    }
    if (req.url === '/app.js') {
      res.writeHead(200, { 'content-type': 'text/javascript' });
      res.end('window.__app = 1;');
      return;
    }
    if (req.url === '/img.png') {
      res.writeHead(200, { 'content-type': 'image/png' });
      res.end(pngA);
      return;
    }
    if (req.url === '/img-b.png') {
      res.writeHead(200, { 'content-type': 'image/png' });
      res.end(pngB);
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
    // The per-phase decision function: called with a blocked
    // `beforeRequestSent`'s params while a navigate is pending.
    // Null = no decisions (nothing is blocked).
    let decide = null;
    ws.onmessage = (msg) => {
      let v;
      try {
        v = JSON.parse(msg.data);
      } catch {
        return;
      }
      if (v.type === 'event') {
        events.push(v);
        if (
          v.method === 'network.beforeRequestSent' &&
          v.params.isBlocked === true &&
          decide
        ) {
          decide(v.params).catch((e) => fail(`decide failed: ${e.stack || e}`));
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
    // M245: getData needs a data collector (spec model).
    await send('network.addDataCollector', { dataTypes: ['request', 'response'], maxEncodedDataSize: 20000000 });
    const created = await send('browsingContext.create', { type: 'tab' });
    eq(created.type, 'success', 'context-create');
    const ctx = created.result.context;

    // --- Phase 0: addIntercept.
    const added = await send('network.addIntercept', {
      phases: ['beforeRequestSent'],
      contexts: [ctx],
    });
    eq(added.type, 'success', 'add-intercept-success');
    const intercept = added.result.intercept;
    ok(
      typeof intercept === 'string' && intercept.length > 0,
      'add-intercept-id-string',
      JSON.stringify(added.result)
    );

    // --- Phase A: navigate with interception armed; decide
    // each pause by URL (doc continue, css fulfill, img url
    // override, js abort).
    const fulfilledCss = 'body{background:#123456}';
    decide = async (p) => {
      const url = p.request.url;
      const req = p.request.request;
      if (url.endsWith('/style.css')) {
        const r = await send('network.provideResponse', {
          request: req,
          statusCode: 200,
          headers: [
            { name: 'content-type', value: { type: 'string', value: 'text/css' } },
          ],
          body: { type: 'string', value: fulfilledCss },
        });
        eq(r.type, 'success', 'decide-provide-response');
      } else if (url.endsWith('/img.png')) {
        const r = await send('network.continueRequest', {
          request: req,
          url: `${origin}/img-b.png`,
        });
        eq(r.type, 'success', 'decide-continue-url-override');
      } else if (url.endsWith('/app.js')) {
        const r = await send('network.failRequest', { request: req });
        eq(r.type, 'success', 'decide-fail-request');
      } else {
        const r = await send('network.continueRequest', { request: req });
        eq(r.type, 'success', 'decide-continue');
      }
    };
    const beforeA = events.length;
    const nav = await send('browsingContext.navigate', { context: ctx, url: `${origin}/page` });
    eq(nav.type, 'success', 'navigate-page');
    await sleep(800);
    const netA = events.slice(beforeA).filter((e) => e.method.startsWith('network.'));
    const brsA = netA.filter((e) => e.method === 'network.beforeRequestSent');
    // Exactly one blocked beforeRequestSent per request
    // (redirectCount 0 only — no duplicate).
    const brs0 = brsA.filter((e) => e.params.redirectCount === 0);
    eq(brs0.length, 4, 'intercept-four-blocked-before-request-sent', `got ${brs0.length}`);
    for (const e of brs0) {
      eq(e.params.isBlocked, true, 'blocked-is-blocked', e.params.request.url);
      eq(
        JSON.stringify(e.params.intercepts),
        JSON.stringify([intercept]),
        'blocked-intercepts',
        e.params.request.url
      );
    }
    // One event per request id (no double emission).
    const ids = brs0.map((e) => e.params.request.request);
    eq(new Set(ids).size, ids.length, 'blocked-one-per-request-id');
    ok(
      JSON.stringify(brs0.map((e) => e.params.request.url).sort()) ===
        JSON.stringify(
          [`${origin}/app.js`, `${origin}/img.png`, `${origin}/page`, `${origin}/style.css`].sort()
        ),
      'blocked-request-urls',
      JSON.stringify(brs0.map((e) => e.params.request.url))
    );
    // The img override fetched B's URL; the css was fulfilled;
    // the js failed with ERR_ABORTED.
    const rcA = netA.filter((e) => e.method === 'network.responseCompleted');
    eq(rcA.length, 3, 'intercept-three-response-completed', `got ${rcA.length}`);
    const imgRc = rcA.find((e) => e.params.request.destination === 'image');
    ok(!!imgRc, 'intercept-img-completed-present');
    eq(imgRc.params.response.url, `${origin}/img-b.png`, 'intercept-img-url-overridden');
    const cssBrs = brs0.find((e) => e.params.request.destination === 'style');
    const cssData = await send('network.getData', {
      dataType: 'response',
      request: cssBrs.params.request.request,
    });
    eq(cssData.type, 'success', 'intercept-fulfilled-getdata-success');
    eq(cssData.result.bytes.type, 'string', 'intercept-fulfilled-getdata-string');
    ok(
      cssData.result.bytes.value === fulfilledCss,
      'intercept-fulfilled-body',
      cssData.result.bytes.value
    );
    const imgData = await send('network.getData', {
      dataType: 'response',
      request: imgRc.params.request.request,
    });
    eq(imgData.type, 'success', 'intercept-img-getdata-success');
    const imgBuf = Buffer.from(imgData.result.bytes.value, 'base64');
    ok(imgBuf.equals(pngB), 'intercept-img-bytes-are-B', `length ${imgBuf.length}`);
    const feA = netA.filter((e) => e.method === 'network.fetchError');
    eq(feA.length, 1, 'intercept-one-fetch-error', `got ${feA.length}`);
    ok(
      feA[0].params.errorText.includes('ERR_ABORTED'),
      'intercept-fetch-error-aborted',
      feA[0].params.errorText
    );
    eq(
      feA[0].params.request.url,
      `${origin}/app.js`,
      'intercept-fetch-error-is-script'
    );

    // --- Phase B: error cases (no navigation).
    const noReq = async (method, params, name) => {
      const r = await send(method, params);
      eq(r.type, 'error', `${name}-is-error`);
      eq(r.error, 'no such request', `${name}-code`);
      eq(r.message, 'No resource with given identifier found', `${name}-message-verbatim`);
    };
    await noReq('network.continueRequest', { request: 'no-such' }, 'continue-unknown');
    await noReq(
      'network.provideResponse',
      { request: 'no-such', statusCode: 200 },
      'provide-unknown'
    );
    await noReq('network.failRequest', { request: 'no-such' }, 'fail-unknown');
    const rmUnknown = await send('network.removeIntercept', { intercept: 'intercept-999' });
    eq(rmUnknown.type, 'error', 'remove-unknown-is-error');
    eq(rmUnknown.error, 'no such intercept', 'remove-unknown-code');
    // M64: `authRequired` is Tier 1 now — accepted, not a Tier
    // 2 phase anymore (contract update, same precedent as the
    // M61 `responseStarted` promotion below: the milestone
    // promotes the phase, so the old rejection assertion becomes
    // a positive add+remove).
    const authPhase = await send('network.addIntercept', { phases: ['authRequired'] });
    eq(authPhase.type, 'success', 'add-intercept-auth-required-success');
    const rmAuth = await send('network.removeIntercept', {
      intercept: authPhase.result.intercept,
    });
    eq(rmAuth.type, 'success', 'remove-auth-required-intercept-success');
    // M61: `responseStarted` is Tier 1 now — accepted, not
    // a Tier 2 phase anymore (contract update, same as the
    // M57 `unimplemented_web_apis_are_reference_errors`
    // shape change: the milestone promotes the phase, so the
    // old rejection assertion becomes a positive add+remove —
    // same treatment `authRequired` got in M64 above).
    const respPhase = await send('network.addIntercept', {
      phases: ['responseStarted'],
      contexts: [ctx],
    });
    eq(respPhase.type, 'success', 'add-intercept-response-started-success');
    const rmResp = await send('network.removeIntercept', {
      intercept: respPhase.result.intercept,
    });
    eq(rmResp.type, 'success', 'remove-response-started-intercept-success');
    const patterns = await send('network.addIntercept', {
      phases: ['beforeRequestSent'],
      urlPatterns: [{ type: 'string', pattern: '**' }],
    });
    eq(patterns.type, 'error', 'add-intercept-urlpatterns-is-error');
    eq(patterns.error, 'invalid argument', 'add-intercept-urlpatterns-code');
    const badCtx = await send('network.addIntercept', {
      phases: ['beforeRequestSent'],
      contexts: ['99999'],
    });
    eq(badCtx.type, 'error', 'add-intercept-unknown-context-is-error');
    eq(badCtx.error, 'no such browsing context', 'add-intercept-unknown-context-code');

    // --- Phase C: remove the real intercept — the next
    // navigation has zero blocked events.
    decide = null;
    const removed = await send('network.removeIntercept', { intercept });
    eq(removed.type, 'success', 'remove-real-intercept-success');
    const beforeC = events.length;
    const navC = await send('browsingContext.navigate', { context: ctx, url: `${origin}/page` });
    eq(navC.type, 'success', 'navigate-after-remove');
    await sleep(800);
    const netC = events.slice(beforeC).filter((e) => e.method.startsWith('network.'));
    const brsC = netC.filter(
      (e) => e.method === 'network.beforeRequestSent' && e.params.redirectCount === 0
    );
    eq(brsC.length, 4, 'after-remove-four-before-request-sent', `got ${brsC.length}`);
    eq(
      brsC.filter((e) => e.params.isBlocked === true).length,
      0,
      'after-remove-zero-blocked'
    );

    ws.close();
    server.kill();
  } catch (err) {
    server.kill();
    fail(err.stack || String(err));
  } finally {
    fixture.close();
  }

  if (failures > 0) {
    console.error(`[raw-network-intercept-bidi] ${failures} FAILURE(S)`);
    process.exit(1);
  }
  console.log('[raw-network-intercept-bidi] ALL STEPS OK');
}

main().catch((err) => fail(err.stack || String(err)));
