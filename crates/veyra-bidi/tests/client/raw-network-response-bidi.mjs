// Gate 2 (M61): raw BiDi — response-phase interception, no Puppeteer.
//
// Subscribes `network`, adds a `responseStarted` intercept,
// navigates a fixture (document + CSS + script + PNG), and
// answers each blocked `responseStarted` from the event
// handler while the navigate is still pending (the navigate
// only resolves once every pause is decided — that is the
// pump's whole point, M60). Asserts: exactly ONE blocked
// `responseStarted` per request with `isBlocked: true` and
// `intercepts: [intercept]`, field-for-field (navigation =
// loader id for the document, null for subresources,
// redirectCount 0, original status/headers/protocol/
// fromCache/mimeType/bytesReceived); exactly ONE
// `beforeRequestSent` per request, all UNBLOCKED, preceding
// its `responseStarted`; `continueResponse` with a status
// override changes `responseCompleted` (404, 418) and a
// header override REPLACES the header list entirely (spec
// step 9); a `content-type: text/html` override on a
// `text/plain` HTML-body fixture makes the page load as a
// document (MIME gate sees the override); `provideResponse`
// at response phase serves the given body (read back via
// `network.getData`); `failRequest` at response phase
// produces exactly one `fetchError` with `ERR_ABORTED`;
// wrong-phase decisions (`continueRequest` on a response
// pause, `continueResponse` on a request pause) error
// `invalid argument` and do NOT consume the pause; unknown
// ids error `no such request` verbatim; `addIntercept`
// accepts `responseStarted` and BOTH phases; `removeIntercept`
// leaves the next navigation unblocked.
//
// The server is spawned here (debug `veyra bidi --port 0`; the
// port is parsed from its stdout) and killed in `finally`.
//
// Usage: node raw-network-response-bidi.mjs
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
const altCssBody = '#t{color:blue}';
const css404Body = '#t{color:green}';
const jsBody = 'window.__app = 1;';
const plainBody = '<h1>hi</h1>';

let failures = 0;
function ok(cond, name, extra = '') {
  if (cond) console.log(`[raw-network-response-bidi] ${name} OK`);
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
      res.end(pageHtml);
      return;
    }
    if (req.url === '/style.css') {
      res.writeHead(200, { 'content-type': 'text/css', 'x-fixture': 'yes' });
      res.end(cssBody);
      return;
    }
    if (req.url === '/style-404.css') {
      res.writeHead(404, { 'content-type': 'text/css' });
      res.end(css404Body);
      return;
    }
    if (req.url === '/app.js') {
      res.writeHead(200, { 'content-type': 'text/javascript' });
      res.end(jsBody);
      return;
    }
    if (req.url === '/img.png') {
      res.writeHead(200, { 'content-type': 'image/png' });
      res.end(pngA);
      return;
    }
    if (req.url === '/plain') {
      res.writeHead(200, { 'content-type': 'text/plain' });
      res.end(plainBody);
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
    // Per-phase decision functions: called with a blocked
    // event's params while a navigate is pending. Null = no
    // decisions (nothing is blocked).
    let decideRequest = null;
    let decideResponse = null;
    const wrongPhaseErrors = [];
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
          decideRequest
        ) {
          decideRequest(v.params).catch((e) => fail(`decideRequest failed: ${e.stack || e}`));
        }
        if (
          v.method === 'network.responseStarted' &&
          v.params.isBlocked === true &&
          decideResponse
        ) {
          decideResponse(v.params).catch((e) => fail(`decideResponse failed: ${e.stack || e}`));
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

    const netEvents = (from) =>
      events.slice(from).filter((e) => e.method.startsWith('network.'));
    const blockedRs = (list) =>
      list.filter(
        (e) => e.method === 'network.responseStarted' && e.params.isBlocked === true && e.params.redirectCount === 0
      );
    const blockedBrs = (list) =>
      list.filter(
        (e) => e.method === 'network.beforeRequestSent' && e.params.isBlocked === true && e.params.redirectCount === 0
      );
    const allBrs = (list) =>
      list.filter(
        (e) => e.method === 'network.beforeRequestSent' && e.params.redirectCount === 0
      );

    // --- Phase 0: response-only intercept.
    const added = await send('network.addIntercept', {
      phases: ['responseStarted'],
      contexts: [ctx],
    });
    eq(added.type, 'success', 'add-intercept-response-started-success');
    const intercept = added.result.intercept;
    ok(typeof intercept === 'string' && intercept.length > 0, 'add-intercept-id-string');

    // --- Phase A: navigate /page; the CSS gets a 404 override.
    decideResponse = async (p) => {
      const url = p.request.url;
      const req = p.request.request;
      if (url.endsWith('/style.css')) {
        const r = await send('network.continueResponse', { request: req, statusCode: 404 });
        eq(r.type, 'success', 'decide-continue-response-404');
      } else {
        const r = await send('network.continueResponse', { request: req });
        eq(r.type, 'success', 'decide-continue-response-plain');
      }
    };
    const beforeA = events.length;
    const navA = await send('browsingContext.navigate', { context: ctx, url: `${origin}/page` });
    eq(navA.type, 'success', 'navigate-page-A');
    await sleep(800);
    const netA = netEvents(beforeA);
    const rsA = blockedRs(netA);
    eq(rsA.length, 4, 'A-four-blocked-response-started', `got ${rsA.length}`);
    for (const e of rsA) {
      eq(e.params.isBlocked, true, 'A-blocked-is-blocked', e.params.request.url);
      eq(JSON.stringify(e.params.intercepts), JSON.stringify([intercept]), 'A-blocked-intercepts', e.params.request.url);
      eq(e.params.context, ctx, 'A-blocked-context', e.params.request.url);
      eq(e.params.redirectCount, 0, 'A-blocked-redirect-count', e.params.request.url);
      eq(e.params.request.method, 'GET', 'A-request-method-get', e.params.request.url);
      ok(Number.isInteger(e.params.timestamp) && e.params.timestamp > 0, 'A-timestamp-int', String(e.params.timestamp));
      ok(Number.isInteger(e.params.request.timings.timeOrigin) && e.params.request.timings.timeOrigin > 0, 'A-time-origin-int', e.params.request.url);
      eq(e.params.response.status, 200, 'A-response-status-200', e.params.request.url);
      eq(e.params.response.statusText, 'OK', 'A-response-status-text', e.params.request.url);
      eq(e.params.response.protocol, 'http/1.1', 'A-response-protocol', e.params.request.url);
      eq(e.params.response.fromCache, false, 'A-response-from-cache', e.params.request.url);
      if (e.params.request.destination === 'document') {
        eq(e.params.navigation, e.params.request.request, 'A-doc-navigation-is-loader-id');
        eq(e.params.response.mimeType, 'text/html', 'A-doc-mime-type');
        eq(e.params.response.bytesReceived, Buffer.byteLength(pageHtml), 'A-doc-bytes-received');
      } else {
        eq(e.params.navigation, null, 'A-sub-navigation-null', e.params.request.url);
      }
      if (e.params.request.url.endsWith('/style.css')) {
        eq(e.params.response.mimeType, 'text/css', 'A-css-mime-type');
        eq(e.params.response.bytesReceived, Buffer.byteLength(cssBody), 'A-css-bytes-received');
        // The fixture server adds its own headers (date,
        // connection, keep-alive, transfer-encoding), so
        // assert containment of the two the fixture sets.
        const hdrs = e.params.response.headers;
        ok(
          hdrs.some((h) => h.name === 'content-type' && h.value === 'text/css') &&
            hdrs.some((h) => h.name === 'x-fixture' && h.value === 'yes'),
          'A-css-response-headers',
          JSON.stringify(hdrs)
        );
      }
      if (e.params.request.url.endsWith('/app.js')) {
        eq(e.params.response.mimeType, 'text/javascript', 'A-js-mime-type');
        eq(e.params.response.bytesReceived, Buffer.byteLength(jsBody), 'A-js-bytes-received');
      }
      if (e.params.request.url.endsWith('/img.png')) {
        eq(e.params.response.mimeType, 'image/png', 'A-img-mime-type');
        eq(e.params.response.bytesReceived, pngA.length, 'A-img-bytes-received');
      }
    }
    // One blocked responseStarted per request id.
    const rsIdsA = rsA.map((e) => e.params.request.request);
    eq(new Set(rsIdsA).size, rsIdsA.length, 'A-one-blocked-per-request-id');
    // Exactly one beforeRequestSent per request, ALL unblocked,
    // and each precedes its responseStarted in the stream.
    const brsA = allBrs(netA);
    eq(brsA.length, 4, 'A-four-before-request-sent', `got ${brsA.length}`);
    eq(
      brsA.filter((e) => e.params.isBlocked === true).length,
      0,
      'A-zero-blocked-before-request-sent'
    );
    ok(
      brsA.every((e) => e.params.intercepts === undefined),
      'A-unblocked-has-no-intercepts-field'
    );
    const brsIdsA = brsA.map((e) => e.params.request.request);
    eq(
      JSON.stringify([...brsIdsA].sort()),
      JSON.stringify([...rsIdsA].sort()),
      'A-brs-and-rs-same-request-ids'
    );
    for (const id of rsIdsA) {
      const brsIdx = netA.findIndex(
        (e) => e.method === 'network.beforeRequestSent' && e.params.request.request === id
      );
      const rsIdx = netA.findIndex(
        (e) => e.method === 'network.responseStarted' && e.params.request.request === id
      );
      ok(brsIdx >= 0 && rsIdx > brsIdx, 'A-brs-before-rs-per-request', id);
    }
    // The 404 override shows in responseCompleted; the body
    // is unchanged (getData reads the original bytes).
    const rcA = netA.filter((e) => e.method === 'network.responseCompleted');
    eq(rcA.length, 4, 'A-four-response-completed', `got ${rcA.length}`);
    const cssRcA = rcA.find((e) => e.params.request.url.endsWith('/style.css'));
    ok(!!cssRcA, 'A-css-completed-present');
    eq(cssRcA.params.response.status, 404, 'A-css-completed-status-404');
    const cssDataA = await send('network.getData', {
      dataType: 'response',
      request: cssRcA.params.request.request,
    });
    eq(cssDataA.type, 'success', 'A-css-getdata-success');
    ok(cssDataA.result.bytes.value === cssBody, 'A-css-getdata-original-body', cssDataA.result.bytes.value);

    // --- Phase B: add the request-phase intercept too.
    // Wrong-phase decisions must error AND leave the pause open.
    const addedReq = await send('network.addIntercept', {
      phases: ['beforeRequestSent'],
      contexts: [ctx],
    });
    eq(addedReq.type, 'success', 'B-add-intercept-request-phase-success');
    const interceptReq = addedReq.result.intercept;
    decideRequest = async (p) => {
      const url = p.request.url;
      const req = p.request.request;
      if (url.endsWith('/app.js')) {
        // `continueResponse` on a REQUEST pause: invalid
        // argument — then the real decision still works.
        const wrong = await send('network.continueResponse', { request: req, statusCode: 200 });
        eq(wrong.type, 'error', 'B-wrong-continue-response-is-error');
        eq(wrong.error, 'invalid argument', 'B-wrong-continue-response-code');
        if (wrong.type === 'error') wrongPhaseErrors.push('continueResponse-at-request');
        const r = await send('network.continueRequest', { request: req });
        eq(r.type, 'success', 'B-continue-request-after-wrong-phase');
      } else {
        const r = await send('network.continueRequest', { request: req });
        eq(r.type, 'success', 'B-decide-continue-request');
      }
    };
    decideResponse = async (p) => {
      const url = p.request.url;
      const req = p.request.request;
      if (url.endsWith('/style.css')) {
        // `continueRequest` on a RESPONSE pause: invalid
        // argument — then the real decision still works.
        const wrong = await send('network.continueRequest', { request: req });
        eq(wrong.type, 'error', 'B-wrong-continue-request-is-error');
        eq(wrong.error, 'invalid argument', 'B-wrong-continue-request-code');
        if (wrong.type === 'error') wrongPhaseErrors.push('continueRequest-at-response');
        const r = await send('network.continueResponse', {
          request: req,
          statusCode: 418,
          headers: [{ name: 'x-override', value: { type: 'string', value: 'yes' } }],
        });
        eq(r.type, 'success', 'B-continue-response-418');
      } else {
        const r = await send('network.continueResponse', { request: req });
        eq(r.type, 'success', 'B-decide-continue-response');
      }
    };
    const beforeB = events.length;
    const navB = await send('browsingContext.navigate', { context: ctx, url: `${origin}/page` });
    eq(navB.type, 'success', 'navigate-page-B');
    await sleep(800);
    eq(wrongPhaseErrors.length, 2, 'B-both-wrong-phase-errors-seen', JSON.stringify(wrongPhaseErrors));
    const netB = netEvents(beforeB);
    const brsB = blockedBrs(netB);
    eq(brsB.length, 4, 'B-four-blocked-before-request-sent', `got ${brsB.length}`);
    for (const e of brsB) {
      eq(JSON.stringify(e.params.intercepts), JSON.stringify([interceptReq]), 'B-brs-intercepts', e.params.request.url);
    }
    const rsB = blockedRs(netB);
    eq(rsB.length, 4, 'B-four-blocked-response-started', `got ${rsB.length}`);
    for (const e of rsB) {
      eq(JSON.stringify(e.params.intercepts), JSON.stringify([intercept]), 'B-rs-intercepts', e.params.request.url);
    }
    const brsIdsB = brsB.map((e) => e.params.request.request);
    const rsIdsB = rsB.map((e) => e.params.request.request);
    eq(
      JSON.stringify([...brsIdsB].sort()),
      JSON.stringify([...rsIdsB].sort()),
      'B-brs-and-rs-same-request-ids'
    );
    for (const id of rsIdsB) {
      const brsIdx = netB.findIndex(
        (e) => e.method === 'network.beforeRequestSent' && e.params.request.request === id
      );
      const rsIdx = netB.findIndex(
        (e) => e.method === 'network.responseStarted' && e.params.request.request === id
      );
      ok(brsIdx >= 0 && rsIdx > brsIdx, 'B-brs-before-rs-per-request', id);
    }
    // The 418 override: status AND headers, fully replaced
    // (spec step 9 — the fixture's content-type and
    // x-fixture are gone, only x-override remains).
    const rcB = netB.filter((e) => e.method === 'network.responseCompleted');
    eq(rcB.length, 4, 'B-four-response-completed', `got ${rcB.length}`);
    const cssRcB = rcB.find((e) => e.params.request.url.endsWith('/style.css'));
    ok(!!cssRcB, 'B-css-completed-present');
    eq(cssRcB.params.response.status, 418, 'B-css-completed-status-418');
    eq(cssRcB.params.response.statusText, "I'm a teapot", 'B-css-completed-status-text');
    eq(
      JSON.stringify(cssRcB.params.response.headers),
      JSON.stringify([{ name: 'x-override', value: 'yes' }]),
      'B-css-completed-headers-replaced'
    );

    // --- Phase C: MIME gate — a content-type override on a
    // text/plain HTML body makes the page load as a document.
    decideRequest = async (p) => {
      const r = await send('network.continueRequest', { request: p.request.request });
      eq(r.type, 'success', 'C-decide-continue-request');
    };
    decideResponse = async (p) => {
      const r = await send('network.continueResponse', {
        request: p.request.request,
        headers: [{ name: 'content-type', value: { type: 'string', value: 'text/html' } }],
      });
      eq(r.type, 'success', 'C-decide-continue-response-mime-override');
    };
    const navC = await send('browsingContext.navigate', { context: ctx, url: `${origin}/plain` });
    eq(navC.type, 'success', 'C-mime-override-loads-as-document');
    ok(typeof navC.result.navigation === 'string', 'C-mime-override-navigation-id');
    await sleep(500);
    // Control: the same fixture WITHOUT the override is
    // rejected by the MIME gate.
    decideResponse = async (p) => {
      const r = await send('network.continueResponse', { request: p.request.request });
      eq(r.type, 'success', 'C-control-decide-continue-response');
    };
    const navC2 = await send('browsingContext.navigate', { context: ctx, url: `${origin}/plain` });
    eq(navC2.type, 'error', 'C-control-navigate-is-error');
    eq(navC2.message, 'unsupported content type: text/plain', 'C-control-navigate-message');

    // --- Phase D: provideResponse + failRequest at response phase.
    decideResponse = async (p) => {
      const url = p.request.url;
      const req = p.request.request;
      if (url.endsWith('/style.css')) {
        const r = await send('network.provideResponse', {
          request: req,
          statusCode: 200,
          headers: [{ name: 'content-type', value: { type: 'string', value: 'text/css' } }],
          body: { type: 'string', value: altCssBody },
        });
        eq(r.type, 'success', 'D-decide-provide-response');
      } else if (url.endsWith('/app.js')) {
        const r = await send('network.failRequest', { request: req });
        eq(r.type, 'success', 'D-decide-fail-request');
      } else {
        const r = await send('network.continueResponse', { request: req });
        eq(r.type, 'success', 'D-decide-continue-response');
      }
    };
    const beforeD = events.length;
    const navD = await send('browsingContext.navigate', { context: ctx, url: `${origin}/page` });
    eq(navD.type, 'success', 'navigate-page-D');
    await sleep(800);
    const netD = netEvents(beforeD);
    // M91: the Phase C control navigate's /plain responseCompleted is a
    // legitimate event (its fetch completed 200; only the navigation was
    // MIME-rejected) whose delivery races the beforeD snapshot now that
    // NODELAY removes the ~40 ms coalescing delay — with Nagle on it
    // always landed before beforeD, with NODELAY it usually lands just
    // after. Count only Phase D's own responses so the assertion tests
    // Phase D, not delivery timing (parent probe: 3/4 runs got 4, the
    // 4th event always /plain, first in the window).
    const rcD = netD.filter(
      (e) => e.method === 'network.responseCompleted' && !e.params.request.url.endsWith('/plain'),
    );
    eq(rcD.length, 3, 'D-three-response-completed', `got ${rcD.length}`);
    const cssRcD = rcD.find((e) => e.params.request.url.endsWith('/style.css'));
    ok(!!cssRcD, 'D-css-completed-present');
    eq(cssRcD.params.response.status, 200, 'D-css-completed-status-200');
    const cssDataD = await send('network.getData', {
      dataType: 'response',
      request: cssRcD.params.request.request,
    });
    eq(cssDataD.type, 'success', 'D-css-getdata-success');
    ok(cssDataD.result.bytes.value === altCssBody, 'D-css-getdata-replaced-body', cssDataD.result.bytes.value);
    const feD = netD.filter((e) => e.method === 'network.fetchError');
    eq(feD.length, 1, 'D-one-fetch-error', `got ${feD.length}`);
    ok(feD[0].params.errorText.includes('ERR_ABORTED'), 'D-fetch-error-aborted', feD[0].params.errorText);
    eq(feD[0].params.request.url, `${origin}/app.js`, 'D-fetch-error-is-script');

    // --- Phase E: ONE intercept with BOTH phases — both
    // pauses fire, in order, per request.
    decideRequest = null;
    decideResponse = null;
    const rmRespE = await send('network.removeIntercept', { intercept });
    eq(rmRespE.type, 'success', 'E-remove-response-intercept');
    const rmReqE = await send('network.removeIntercept', { intercept: interceptReq });
    eq(rmReqE.type, 'success', 'E-remove-request-intercept');
    const addedBoth = await send('network.addIntercept', {
      phases: ['beforeRequestSent', 'responseStarted'],
      contexts: [ctx],
    });
    eq(addedBoth.type, 'success', 'E-add-intercept-both-phases-success');
    const interceptBoth = addedBoth.result.intercept;
    decideRequest = async (p) => {
      const r = await send('network.continueRequest', { request: p.request.request });
      eq(r.type, 'success', 'E-decide-continue-request');
    };
    decideResponse = async (p) => {
      const r = await send('network.continueResponse', { request: p.request.request });
      eq(r.type, 'success', 'E-decide-continue-response');
    };
    const beforeE = events.length;
    const navE = await send('browsingContext.navigate', { context: ctx, url: `${origin}/page` });
    eq(navE.type, 'success', 'navigate-page-E');
    await sleep(800);
    const netE = netEvents(beforeE);
    const brsE = blockedBrs(netE);
    eq(brsE.length, 4, 'E-four-blocked-before-request-sent', `got ${brsE.length}`);
    const rsE = blockedRs(netE);
    eq(rsE.length, 4, 'E-four-blocked-response-started', `got ${rsE.length}`);
    for (const e of [...brsE, ...rsE]) {
      eq(JSON.stringify(e.params.intercepts), JSON.stringify([interceptBoth]), 'E-intercepts-are-both', e.params.request.url);
    }
    const rsIdsE = rsE.map((e) => e.params.request.request);
    for (const id of rsIdsE) {
      const brsIdx = netE.findIndex(
        (e) => e.method === 'network.beforeRequestSent' && e.params.request.request === id
      );
      const rsIdx = netE.findIndex(
        (e) => e.method === 'network.responseStarted' && e.params.request.request === id
      );
      ok(brsIdx >= 0 && rsIdx > brsIdx, 'E-brs-before-rs-per-request', id);
    }

    // --- Phase F: error cases (no navigation).
    const noReq = async (method, params, name) => {
      const r = await send(method, params);
      eq(r.type, 'error', `${name}-is-error`);
      eq(r.error, 'no such request', `${name}-code`);
      eq(r.message, 'No resource with given identifier found', `${name}-message-verbatim`);
    };
    await noReq('network.continueResponse', { request: 'no-such' }, 'continue-response-unknown');
    const badStatus = await send('network.continueResponse', { request: 'no-such', statusCode: 0 });
    eq(badStatus.type, 'error', 'continue-response-bad-status-is-error');
    eq(badStatus.error, 'invalid argument', 'continue-response-bad-status-code');
    const badCreds = await send('network.continueResponse', {
      request: 'no-such',
      credentials: { type: 'password', username: 'u', password: 'p' },
    });
    eq(badCreds.type, 'error', 'continue-response-credentials-is-error');
    eq(badCreds.error, 'invalid argument', 'continue-response-credentials-code');
    const badCookies = await send('network.continueResponse', {
      request: 'no-such',
      cookies: [{ name: 'c', value: { type: 'string', value: '1' } }],
    });
    eq(badCookies.type, 'error', 'continue-response-cookies-is-error');
    eq(badCookies.error, 'invalid argument', 'continue-response-cookies-code');
    // M64: `authRequired` is Tier 1 now — accepted, not a Tier
    // 2 phase anymore (contract update, same precedent as the
    // M61 `responseStarted` promotion in the M60 raw script: the
    // milestone promotes the phase, so the old rejection
    // assertion becomes a positive add+remove).
    const authPhase = await send('network.addIntercept', { phases: ['authRequired'] });
    eq(authPhase.type, 'success', 'add-intercept-auth-required-success');
    const rmAuth = await send('network.removeIntercept', {
      intercept: authPhase.result.intercept,
    });
    eq(rmAuth.type, 'success', 'remove-auth-required-intercept-success');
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

    // --- Phase G: remove the intercept — the next navigation
    // has zero blocked events.
    decideRequest = null;
    decideResponse = null;
    const removed = await send('network.removeIntercept', { intercept: interceptBoth });
    eq(removed.type, 'success', 'remove-both-intercept-success');
    const beforeG = events.length;
    const navG = await send('browsingContext.navigate', { context: ctx, url: `${origin}/page` });
    eq(navG.type, 'success', 'navigate-after-remove');
    await sleep(800);
    const netG = netEvents(beforeG);
    const brsG = allBrs(netG);
    eq(brsG.length, 4, 'G-four-before-request-sent', `got ${brsG.length}`);
    eq(
      brsG.filter((e) => e.params.isBlocked === true).length,
      0,
      'G-zero-blocked-before-request-sent'
    );
    const rsG = netG.filter((e) => e.method === 'network.responseStarted' && e.params.redirectCount === 0);
    eq(rsG.length, 4, 'G-four-response-started', `got ${rsG.length}`);
    eq(
      rsG.filter((e) => e.params.isBlocked === true).length,
      0,
      'G-zero-blocked-response-started'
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
    console.error(`[raw-network-response-bidi] ${failures} FAILURE(S)`);
    process.exit(1);
  }
  console.log('[raw-network-response-bidi] ALL STEPS OK');
}

main().catch((err) => fail(err.stack || String(err)));
