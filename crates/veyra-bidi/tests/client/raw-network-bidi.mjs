// Gate 2 (M59): raw BiDi — network events, no Puppeteer.
// Subscribes `network`, navigates a fixture (document + CSS +
// script + PNG), a redirect, a 404, and a refused host, then
// asserts the four event types and the §2 shapes field-for-field
// (headers as ARRAYS, integer-ms timestamps, `navigation` = the
// loader id for the document request and null for subresources),
// plus `network.getData` round-trips (string + binary->base64)
// and the verbatim unknown-id error.
//
// The server is spawned here (debug `veyra bidi --port 0`; the
// port is parsed from its stdout) and killed in `finally`.
//
// Usage: node raw-network-bidi.mjs
// Exit 0 = all assertions passed; exit 1 = failure (message on stderr).

import { spawn } from 'node:child_process';
import http from 'node:http';

const BIN = '/home/hatch/workspace/veyra/target/debug/veyra';
const PNG_B64 =
  'iVBORw0KGgoAAAANSUhEUgAAAAEAAAABCAYAAAAfFcSJAAAADUlEQVR42mP8z8BQDwAEhQGAhKmMIQAAAABJRU5ErkJggg==';

let failures = 0;
function ok(cond, name, extra = '') {
  if (cond) console.log(`[raw-network-bidi] ${name} OK`);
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
      res.end(Buffer.from(PNG_B64, 'base64'));
      return;
    }
    if (req.url === '/redir') {
      res.writeHead(302, { location: '/final' });
      res.end();
      return;
    }
    if (req.url === '/final') {
      res.writeHead(200, { 'content-type': 'text/html' });
      res.end('<title>Final</title>');
      return;
    }
    if (req.url === '/not-found') {
      res.writeHead(404, { 'content-type': 'text/html' });
      res.end('<title>Missing</title>');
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
    // M245: getData needs a data collector (spec model).
    await send('network.addDataCollector', { dataTypes: ['request', 'response'], maxEncodedDataSize: 20000000 });
    const created = await send('browsingContext.create', { type: 'tab' });
    eq(created.type, 'success', 'context-create');
    const ctx = created.result.context;

    const net = (method) => events.filter((e) => e.method === method);

    // --- Phase 1: /page (document + css + js + png).
    const nav = await send('browsingContext.navigate', { context: ctx, url: `${origin}/page` });
    eq(nav.type, 'success', 'navigate-page');
    await sleep(800);
    const brs = net('network.beforeRequestSent');
    const rs = net('network.responseStarted');
    const rc = net('network.responseCompleted');
    eq(brs.length, 4, 'page-four-before-request-sent', `got ${brs.length}`);
    eq(rs.length, 4, 'page-four-response-started', `got ${rs.length}`);
    eq(rc.length, 4, 'page-four-response-completed', `got ${rc.length}`);
    eq(net('network.fetchError').length, 0, 'page-no-fetch-error');

    // Shape of every beforeRequestSent (§2, field-for-field).
    const isInt = (v) => typeof v === 'number' && Number.isInteger(v);
    for (const e of brs) {
      const p = e.params;
      eq(p.context, ctx, 'brs-context');
      ok(isInt(p.timestamp), 'brs-timestamp-integer', `got ${p.timestamp}`);
      ok(isInt(p.redirectCount) && p.redirectCount >= 0, 'brs-redirect-count');
      ok(typeof p.request.request === 'string' && p.request.request.length > 0, 'brs-request-id');
      ok(p.request.url.startsWith(origin), 'brs-request-url', p.request.url);
      eq(p.request.method, 'GET', 'brs-request-method');
      ok(Array.isArray(p.request.headers), 'brs-request-headers-array');
      eq(p.request.cookies.length, 0, 'brs-request-cookies-empty');
      ok(['document', 'style', 'script', 'image'].includes(p.request.destination), 'brs-destination', p.request.destination);
      ok(['other', 'parser'].includes(p.request.initiatorType), 'brs-initiator-type', p.request.initiatorType);
      eq(p.request.bodySize, 0, 'brs-body-size-zero');
      ok(isInt(p.request.timings.timeOrigin) && p.request.timings.timeOrigin > 0, 'brs-time-origin-integer');
      ok(p.initiator && typeof p.initiator.type === 'string', 'brs-initiator-object');
      eq(p.isBlocked, false, 'brs-not-blocked');
    }
    // navigation: the loader id for the document, null for subresources.
    const docBrs = brs.find((e) => e.params.request.destination === 'document');
    ok(!!docBrs, 'doc-before-request-sent-present');
    eq(docBrs.params.navigation, docBrs.params.request.request, 'doc-navigation-is-loader-id');
    eq(nav.result.navigation, docBrs.params.request.request, 'navigate-result-matches-navigation');
    for (const e of brs.filter((e) => e.params.request.destination !== 'document')) {
      eq(e.params.navigation, null, 'subresource-navigation-null', e.params.request.destination);
    }
    // Shape of every response event.
    for (const e of [...rs, ...rc]) {
      const p = e.params;
      eq(p.context, ctx, 'resp-context');
      ok(isInt(p.timestamp), 'resp-timestamp-integer', `got ${p.timestamp}`);
      ok(isInt(p.redirectCount), 'resp-redirect-count');
      const r = p.response;
      ok(typeof r.url === 'string' && r.url.startsWith(origin), 'resp-url', r.url);
      eq(r.status, 200, 'resp-status-200');
      ok(typeof r.statusText === 'string' && r.statusText.length > 0, 'resp-status-text', r.statusText);
      ok(typeof r.fromCache === 'boolean', 'resp-from-cache-boolean');
      ok(Array.isArray(r.headers), 'resp-headers-array');
      ok(r.headers.every((h) => typeof h.name === 'string' && typeof h.value === 'string'), 'resp-headers-shape');
      ok(typeof r.mimeType === 'string', 'resp-mime-type', r.mimeType);
      ok(isInt(r.bytesReceived) && r.bytesReceived > 0, 'resp-bytes-received', `${r.bytesReceived}`);
      ok(typeof r.protocol === 'string' && r.protocol.length > 0, 'resp-protocol', r.protocol);
    }
    // responseCompleted carries the same request id as its beforeRequestSent.
    const docRc = rc.find((e) => e.params.request.destination === 'document');
    eq(docRc.params.request.request, docBrs.params.request.request, 'completed-matches-before-request-sent');

    // --- Phase 2: getData round-trips on the ids from phase 1.
    const docData = await send('network.getData', { dataType: 'response', request: docBrs.params.request.request });
    eq(docData.type, 'success', 'getdata-doc-success');
    eq(docData.result.bytes.type, 'string', 'getdata-doc-string');
    ok(docData.result.bytes.value.includes('<title>Net</title>'), 'getdata-doc-body', docData.result.bytes.value.slice(0, 60));
    const imgBrs = brs.find((e) => e.params.request.destination === 'image');
    const imgData = await send('network.getData', { dataType: 'response', request: imgBrs.params.request.request });
    eq(imgData.type, 'success', 'getdata-img-success');
    eq(imgData.result.bytes.type, 'base64', 'getdata-img-base64');
    const imgBuf = Buffer.from(imgData.result.bytes.value, 'base64');
    ok(imgBuf[0] === 0x89 && imgBuf[1] === 0x50 && imgBuf[2] === 0x4e && imgBuf[3] === 0x47, 'getdata-img-png-magic');
    eq(imgBuf.length, Buffer.from(PNG_B64, 'base64').length, 'getdata-img-length');
    // Unknown id: the exact message Puppeteer maps.
    const unknown = await send('network.getData', { dataType: 'response', request: 'no-such-request' });
    eq(unknown.type, 'error', 'getdata-unknown-is-error');
    eq(unknown.error, 'no such network data', 'getdata-unknown-error-code');
    eq(unknown.message, 'no such network data', 'getdata-unknown-message-verbatim');
    // M65: dataType "request" is implemented now — a GET's body
    // is empty bytes, never an error (only an unknown id errors,
    // asserted above).
    const reqData = await send('network.getData', { dataType: 'request', request: docBrs.params.request.request });
    eq(reqData.type, 'success', 'getdata-request-type-success');
    eq(reqData.result.bytes.type, 'string', 'getdata-request-type-string');
    eq(reqData.result.bytes.value, '', 'getdata-request-type-empty');
    // Bad dataType.
    const bad = await send('network.getData', { dataType: 'bogus', request: docBrs.params.request.request });
    eq(bad.type, 'error', 'getdata-bad-datatype-is-error');
    eq(bad.error, 'invalid argument', 'getdata-bad-datatype-code');

    // --- Phase 3: redirect /redir -> /final, redirectCount 0 then 1, one id.
    const beforeRedir = events.length;
    const navRedir = await send('browsingContext.navigate', { context: ctx, url: `${origin}/redir` });
    eq(navRedir.type, 'success', 'navigate-redir');
    await sleep(800);
    const redirEvents = events.slice(beforeRedir).filter((e) => e.method.startsWith('network.'));
    const redirBrs = redirEvents.filter((e) => e.method === 'network.beforeRequestSent');
    eq(redirBrs.length, 2, 'redir-two-before-request-sent', `got ${redirBrs.length}`);
    eq(redirBrs[0].params.redirectCount, 0, 'redir-first-count-0');
    eq(redirBrs[1].params.redirectCount, 1, 'redir-second-count-1');
    eq(redirBrs[0].params.request.request, redirBrs[1].params.request.request, 'redir-one-request-id');
    const redirRs = redirEvents.filter((e) => e.method === 'network.responseStarted');
    eq(redirRs[0].params.response.status, 302, 'redir-hop-302');
    eq(redirRs[1].params.response.status, 200, 'redir-final-200');
    const redirRc = redirEvents.filter((e) => e.method === 'network.responseCompleted');
    eq(redirRc.length, 1, 'redir-one-response-completed', `got ${redirRc.length}`);
    eq(redirRc[0].params.response.status, 200, 'redir-completed-final-200');

    // --- Phase 4: 404 loads as a document, not a fetchError.
    const before404 = events.length;
    const nav404 = await send('browsingContext.navigate', { context: ctx, url: `${origin}/not-found` });
    eq(nav404.type, 'success', 'navigate-404');
    await sleep(800);
    const e404 = events.slice(before404).filter((e) => e.method.startsWith('network.'));
    const rc404 = e404.filter((e) => e.method === 'network.responseCompleted');
    eq(rc404.length, 1, 'notfound-one-response-completed', `got ${rc404.length}`);
    eq(rc404[0].params.response.status, 404, 'notfound-status-404');
    eq(e404.filter((e) => e.method === 'network.fetchError').length, 0, 'notfound-no-fetch-error');

    // --- Phase 5: refused host -> fetchError with the engine text.
    const beforeFail = events.length;
    const navFail = await send('browsingContext.navigate', { context: ctx, url: 'http://127.0.0.1:1/' });
    ok(navFail.type === 'error' || navFail.type === 'success', 'navigate-refused-replies', JSON.stringify(navFail).slice(0, 120));
    await sleep(800);
    const eFail = events.slice(beforeFail).filter((e) => e.method.startsWith('network.'));
    const fe = eFail.filter((e) => e.method === 'network.fetchError');
    eq(fe.length, 1, 'refused-one-fetch-error', `got ${fe.length}: ${JSON.stringify(eFail.map((e) => e.method))}`);
    ok(fe[0].params.errorText.includes('net::ERR_CONNECTION_REFUSED'), 'refused-error-text', fe[0].params.errorText);
    eq(fe[0].params.request.destination, 'document', 'refused-is-document');
    eq(fe[0].params.navigation, fe[0].params.request.request, 'refused-navigation-is-loader-id');
    ok(isInt(fe[0].params.timestamp), 'refused-timestamp-integer');

    ws.close();
    server.kill();
  } catch (err) {
    server.kill();
    fail(err.stack || String(err));
  } finally {
    fixture.close();
  }

  if (failures > 0) {
    console.error(`[raw-network-bidi] ${failures} FAILURE(S)`);
    process.exit(1);
  }
  console.log('[raw-network-bidi] ALL STEPS OK');
}

main().catch((err) => fail(err.stack || String(err)));
